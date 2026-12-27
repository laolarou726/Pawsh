//! English (`en`) and Simplified Chinese (`zh-CN`) compile-time typed translation catalogs
//! for `pawsh.ssh`.

use pawsh_core::{FormattedMessage, TranslationBundle, define_catalog};

define_catalog! {
    /// Typed translation keys for `"pawsh.ssh"` (`ssh.*`).
    pub catalog SshKey (namespace = "ssh") {
        // Settings tab
        SettingsTabLabel => "settings.tab_label" {
            en: "SSH",
            zh_cn: "SSH",
        },
        SettingsSecVault => "settings.sec_vault" {
            en: "SYSTEM CREDENTIAL MANAGER",
            zh_cn: "系统凭据管理器",
        },
        SettingsSecPolicy => "settings.sec_policy" {
            en: "CREDENTIAL STORAGE POLICY",
            zh_cn: "凭据存储策略",
        },
        SettingsSecAgents => "settings.sec_agents" {
            en: "SSH AGENTS & HARDWARE KEYS",
            zh_cn: "SSH 代理与硬件安全密钥",
        },
        SettingsSecReconnect => "settings.sec_reconnect" {
            en: "AUTO-RECONNECT",
            zh_cn: "自动重连",
        },
        SettingsBadgeUnavailable => "settings.badge_unavailable" {
            en: "Unavailable",
            zh_cn: "不可用",
        },
        SettingsBadgeActive => "settings.badge_active" {
            en: "Active",
            zh_cn: "已启用",
        },
        SettingsBadgeDpapiOnly => "settings.badge_dpapi_only" {
            en: "Standard",
            zh_cn: "标准保护",
        },
        SettingsBadgeAvailable => "settings.badge_available" {
            en: "Available",
            zh_cn: "可用",
        },
        SettingsUseSystemStoreTitle => "settings.use_system_store_title" {
            en: "Use System Credential Manager",
            zh_cn: "使用系统凭据管理器",
        },
        SettingsSaveByDefaultTitle => "settings.save_by_default_title" {
            en: "Save Credentials by Default",
            zh_cn: "默认保存凭据",
        },
        SettingsVerifyWindowsTitle => "settings.verify_windows_title" {
            en: "Require Windows Hello",
            zh_cn: "需要 Windows Hello 验证",
        },
        SettingsVerifyWindowsDesc => "settings.verify_windows_desc" {
            en: "Falls back to DPAPI if not configured.",
            zh_cn: "未配置时回退至 DPAPI。",
        },
        SettingsVerifyOtherTitle => "settings.verify_other_title" {
            en: "System Verification",
            zh_cn: "系统身份验证",
        },
        SettingsVerifyOtherDesc => "settings.verify_other_desc" {
            en: "Uses OS keychain unlock prompt.",
            zh_cn: "使用系统钥匙串解锁提示。",
        },
        SettingsAgentsHeading => "settings.agents_heading" {
            en: "Discovered SSH Agents",
            zh_cn: "已发现的 SSH 代理",
        },
        SettingsAgentsEmpty => "settings.agents_empty" {
            en: "No SSH agents detected",
            zh_cn: "未检测到 SSH 代理",
        },
        SettingsReconnectEnableTitle => "settings.reconnect_enable_title" {
            en: "Auto-Reconnect",
            zh_cn: "启用自动重连",
        },
        SettingsReconnectWakeTitle => "settings.reconnect_wake_title" {
            en: "Reconnect on System Wake",
            zh_cn: "系统唤醒后自动重连",
        },
        SettingsReconnectNetTitle => "settings.reconnect_net_title" {
            en: "Reconnect on Network Change",
            zh_cn: "网络切换后自动重连",
        },
        SettingsReconnectAttemptsTitle => "settings.reconnect_attempts_title" {
            en: "Max Reconnect Attempts",
            zh_cn: "最大重连次数",
        },
        SettingsReconnectUnlimited => "settings.reconnect_unlimited" {
            en: "Unlimited",
            zh_cn: "无限",
        },
        SettingsSecLatency => "settings.sec_latency" {
            en: "LIVE LATENCY",
            zh_cn: "实时延迟",
        },
        SettingsLatencyEnableTitle => "settings.latency_enable_title" {
            en: "Show Live Latency Badge",
            zh_cn: "显示实时延迟徽章",
        },
        SettingsLatencyIntervalTitle => "settings.latency_interval_title" {
            en: "Ping Interval",
            zh_cn: "测速间隔",
        },
        LatencyBadgeTimeout => "latency.badge_timeout" {
            en: "timeout",
            zh_cn: "超时",
        },
        LatencyTooltipStats => "latency.tooltip_stats" (fn latency_tooltip_stats(last, avg, min, max)) {
            en: "SSH RTT: {last} ms (avg {avg} ms · min {min} ms · max {max} ms) — click to ping",
            zh_cn: "SSH 延迟：{last} ms（平均 {avg} ms · 最小 {min} ms · 最大 {max} ms）— 点击立即测速",
        },
        LatencyTooltipTimeout => "latency.tooltip_timeout" {
            en: "SSH ping timed out — click to retry",
            zh_cn: "SSH 测速超时 — 点击重试",
        },
        TooltipMoveToFolder => "tooltip.move_to_folder" {
            en: "Move to folder…",
            zh_cn: "移动到文件夹…",
        },
        MoveFolderTitle => "folders.move_title" {
            en: "Move Host to Folder",
            zh_cn: "将主机移动到文件夹",
        },
        MoveFolderSubtitle => "folders.move_subtitle" (fn move_folder_subtitle(host)) {
            en: "Choose a folder or enter a nested path for {host}",
            zh_cn: "为 {host} 选择文件夹或输入嵌套路径",
        },
        MoveFolderPlaceholder => "folders.move_placeholder" {
            en: "e.g. Prod/EU/DB (blank for root)",
            zh_cn: "例如：Prod/EU/DB（留空移至根目录）",
        },
        MoveFolderDestinationLabel => "folders.move_destination" {
            en: "Destination:",
            zh_cn: "目标路径：",
        },
        MoveFolderRootOption => "folders.move_root_option" {
            en: "No folder (Root)",
            zh_cn: "无文件夹（根目录）",
        },
        MoveFolderConfirm => "folders.move_confirm" {
            en: "Move",
            zh_cn: "移动",
        },
        MoveFolderKeyboardHint => "folders.move_keyboard_hint" {
            en: "↑↓ choose · ↵ Move · Esc Cancel",
            zh_cn: "↑↓ 选择 · ↵ 移动 · Esc 取消",
        },
        SettingsSecSync => "settings.sec_sync" {
            en: "SSH CONFIG SYNC",
            zh_cn: "SSH 配置同步",
        },
        SettingsSyncEnableTitle => "settings.sync_enable_title" {
            en: "Enable Two-Way Sync",
            zh_cn: "启用双向同步",
        },
        SettingsSyncEnableDesc => "settings.sync_enable_desc" {
            en: "Sync edits with ~/.ssh/config and Include files.",
            zh_cn: "与 ~/.ssh/config 及 Include 文件同步。",
        },
        SettingsSyncWatchTitle => "settings.sync_watch_title" {
            en: "Watch for External Changes",
            zh_cn: "监控外部文件变更",
        },
        SettingsSyncNewHostsTitle => "settings.sync_new_hosts_title" {
            en: "Sync New Hosts Automatically",
            zh_cn: "新建主机默认同步",
        },
        SettingsSyncNow => "settings.sync_now" {
            en: "Sync Now",
            zh_cn: "立即同步",
        },
        SettingsSyncPushAll => "settings.sync_push_all" {
            en: "Push All Hosts",
            zh_cn: "推送全部主机",
        },
        SettingsSyncStatusDisabled => "settings.sync_status_disabled" {
            en: "Read-Only",
            zh_cn: "只读",
        },
        SettingsSyncStatusError => "settings.sync_status_error" {
            en: "Sync Error",
            zh_cn: "同步错误",
        },
        SettingsSyncCounts => "settings.sync_counts" (fn sync_counts(files, synced, imported)) {
            en: "{files, plural, one {# file watched} other {# files watched}} · {synced, plural, one {# synced host} other {# synced hosts}} · {imported} imported",
            zh_cn: "已监控 {files} 个文件 · {synced} 个已同步主机 · {imported} 个仅导入",
        },

        // Sidebar & tooltips
        SidebarFilterPlaceholder => "sidebar.filter_placeholder" {
            en: "Filter hosts…",
            zh_cn: "筛选主机…",
        },
        SidebarActiveSessions => "sidebar.active_sessions" {
            en: "Active Sessions",
            zh_cn: "活动会话",
        },
        SidebarSavedHosts => "sidebar.saved_hosts" {
            en: "Saved Hosts",
            zh_cn: "已保存主机",
        },
        SidebarSshConfig => "sidebar.ssh_config" {
            en: "~/.ssh/config",
            zh_cn: "~/.ssh/config",
        },
        SidebarSyncBadge => "sidebar.sync_badge" {
            en: "2-way",
            zh_cn: "双向",
        },
        TooltipToggleSidebar => "tooltip.toggle_sidebar" {
            en: "Toggle SSH Sidebar",
            zh_cn: "切换 SSH 侧边栏",
        },
        TitlebarSidebarLabel => "titlebar.sidebar_label" {
            en: "SSH Sidebar",
            zh_cn: "SSH 侧边栏",
        },
        TooltipAddHost => "tooltip.add_host" {
            en: "New SSH Host",
            zh_cn: "新建 SSH 主机",
        },
        TooltipKeyManager => "tooltip.key_manager" {
            en: "SSH Key Manager",
            zh_cn: "SSH 密钥管理器",
        },
        TooltipImportHosts => "tooltip.import_hosts" {
            en: "Import SSH Hosts",
            zh_cn: "导入 SSH 主机",
        },
        TooltipReloadConfig => "tooltip.reload_config" {
            en: "Reload ~/.ssh/config",
            zh_cn: "重新加载 ~/.ssh/config",
        },
        TooltipSyncConfig => "tooltip.sync_config" {
            en: "Sync ~/.ssh/config",
            zh_cn: "同步 ~/.ssh/config",
        },
        TooltipOpenSftp => "tooltip.open_sftp" {
            en: "Open SFTP Browser",
            zh_cn: "打开 SFTP 文件浏览器",
        },
        TooltipOpenTunnels => "tooltip.open_tunnels" {
            en: "Open SSH Tunnels",
            zh_cn: "打开 SSH 隧道",
        },
        TooltipCloseSession => "tooltip.close_session" {
            en: "Close Session",
            zh_cn: "关闭会话",
        },
        TooltipNewLocalTab => "tooltip.new_local_tab" {
            en: "New Local Tab",
            zh_cn: "新建本地标签页",
        },
        TooltipConnectSplit => "tooltip.connect_split" {
            en: "Connect in Split Pane",
            zh_cn: "在分屏中连接",
        },
        TooltipEditHost => "tooltip.edit_host" {
            en: "Edit Host",
            zh_cn: "编辑主机",
        },
        TooltipCloneHost => "tooltip.clone_host" {
            en: "Clone to Saved Hosts",
            zh_cn: "克隆为已保存主机",
        },
        TooltipDeleteHost => "tooltip.delete_host" {
            en: "Delete Host",
            zh_cn: "删除主机",
        },
        TooltipFavoriteAdd => "tooltip.favorite_add" {
            en: "Add to Favorites",
            zh_cn: "添加到收藏",
        },
        TooltipFavoriteRemove => "tooltip.favorite_remove" {
            en: "Remove from Favorites",
            zh_cn: "取消收藏",
        },
        TooltipRefreshVault => "tooltip.refresh_vault" {
            en: "Refresh Vault Status",
            zh_cn: "刷新凭据库状态",
        },
        TooltipRefreshAgents => "tooltip.refresh_agents" {
            en: "Refresh SSH Agents",
            zh_cn: "刷新 SSH 代理",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        TooltipClear => "tooltip.clear" {
            en: "Clear",
            zh_cn: "清除",
        },
        TooltipShowSecret => "tooltip.show_secret" {
            en: "Show",
            zh_cn: "显示",
        },
        TooltipHideSecret => "tooltip.hide_secret" {
            en: "Hide",
            zh_cn: "隐藏",
        },
        SidebarSyncedChip => "sidebar.synced_chip" {
            en: ".ssh",
            zh_cn: ".ssh",
        },
        SidebarSyncErrorPrefix => "sidebar.sync_error_prefix" (fn sync_error_prefix(error)) {
            en: "SSH config sync: {error}",
            zh_cn: "SSH 配置同步：{error}",
        },
        SidebarEmptyTitle => "sidebar.empty_title" {
            en: "No SSH hosts yet",
            zh_cn: "暂无 SSH 主机",
        },
        SidebarEmptySubtitle => "sidebar.empty_subtitle" {
            en: "Hosts from ~/.ssh/config appear automatically.",
            zh_cn: "~/.ssh/config 中的主机将自动显示。",
        },
        SidebarAddHost => "sidebar.add_host" {
            en: "Add SSH Host",
            zh_cn: "添加 SSH 主机",
        },
        SidebarImportHosts => "sidebar.import_hosts" {
            en: "Import Hosts",
            zh_cn: "导入主机",
        },
        SidebarKeyManager => "sidebar.key_manager" {
            en: "Key Manager",
            zh_cn: "密钥管理",
        },
        SidebarNoMatches => "sidebar.no_matches" (fn no_matches(query)) {
            en: "No matches for \"{query}\"",
            zh_cn: "未找到与 \"{query}\" 匹配的主机",
        },
        SidebarConnectTo => "sidebar.connect_to" (fn connect_to(target)) {
            en: "Connect to {target}",
            zh_cn: "连接到 {target}",
        },
        SidebarQuickSftp => "sidebar.quick_sftp" {
            en: "SFTP",
            zh_cn: "SFTP",
        },
        SidebarQuickTunnels => "sidebar.quick_tunnels" {
            en: "Tunnels",
            zh_cn: "隧道",
        },
        SidebarFilterConnectionsPlaceholder => "sidebar.filter_connections_placeholder" {
            en: "Filter connections…",
            zh_cn: "筛选连接…",
        },
        TooltipNewConnection => "tooltip.new_connection" {
            en: "New Connection…",
            zh_cn: "新建连接…",
        },
        MenuNewConnectionTitle => "menu.new_connection_title" {
            en: "New Connection",
            zh_cn: "新建连接",
        },
        MenuNewSsh => "menu.new_ssh" {
            en: "SSH Host",
            zh_cn: "SSH 主机",
        },
        MenuNewSshDesc => "menu.new_ssh_desc" {
            en: "New SSH host profile",
            zh_cn: "新建 SSH 主机配置",
        },
        SidebarFilterAll => "sidebar.filter_all" {
            en: "All",
            zh_cn: "全部",
        },
        SidebarFilterAllConnections => "sidebar.filter_all_connections" {
            en: "All Connections",
            zh_cn: "全部连接",
        },
        SidebarFilterClear => "sidebar.filter_clear" {
            en: "Clear filter",
            zh_cn: "清除筛选",
        },
        TooltipFilterConnections => "tooltip.filter_connections" {
            en: "Filter by type…",
            zh_cn: "按类型筛选…",
        },
        TooltipFilterActive => "tooltip.filter_active" (fn tooltip_filter_active(name)) {
            en: "Filtered: {name}",
            zh_cn: "当前筛选：{name}",
        },
        MenuFilterConnectionsTitle => "menu.filter_connections_title" {
            en: "Filter by Type",
            zh_cn: "按类型筛选",
        },
        SidebarTypeSsh => "sidebar.type_ssh" {
            en: "SSH",
            zh_cn: "SSH",
        },
        SidebarSshSectionTitle => "sidebar.ssh_section_title" {
            en: "SSH",
            zh_cn: "SSH",
        },
        TooltipRefreshConnections => "tooltip.refresh_connections" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        TooltipNewOfType => "tooltip.new_of_type" (fn tooltip_new_of_type(name)) {
            en: "New {name}",
            zh_cn: "新建 {name}",
        },
        TooltipManageConnections => "tooltip.manage_connections" {
            en: "Configure / Manage",
            zh_cn: "配置 / 管理",
        },
        SidebarProviderEmptyTitle => "sidebar.provider_empty_title" (fn provider_empty_title(name)) {
            en: "No {name} connections yet",
            zh_cn: "暂无 {name} 连接",
        },
        SidebarProviderEmptyAction => "sidebar.provider_empty_action" (fn provider_empty_action(name)) {
            en: "New {name}",
            zh_cn: "新建 {name}",
        },
        SidebarConnectionsEmptyTitle => "sidebar.connections_empty_title" {
            en: "No connections yet",
            zh_cn: "暂无连接",
        },
        SidebarConnectionsEmptySubtitle => "sidebar.connections_empty_subtitle" {
            en: "Add an SSH, Telnet, Serial, or other connection from + above.",
            zh_cn: "点击上方 + 菜单新建 SSH、Telnet、串口或其他类型连接。",
        },
        SidebarNewConnectionBtn => "sidebar.new_connection_btn" {
            en: "New Connection…",
            zh_cn: "新建连接…",
        },

        // Host Editor modal
        EditorTitleNew => "editor.title_new" {
            en: "New SSH Host",
            zh_cn: "新建 SSH 主机",
        },
        EditorTitleEdit => "editor.title_edit" {
            en: "Edit SSH Host",
            zh_cn: "编辑 SSH 主机",
        },
        EditorFieldName => "editor.field_name" {
            en: "Profile Name",
            zh_cn: "配置名称",
        },
        EditorPlaceholderName => "editor.placeholder_name" {
            en: "prod-api-01",
            zh_cn: "prod-api-01",
        },
        EditorFieldHostname => "editor.field_hostname" {
            en: "Hostname / IP *",
            zh_cn: "主机名 / IP *",
        },
        EditorPlaceholderHostname => "editor.placeholder_hostname" {
            en: "10.0.1.42 or host.example.com",
            zh_cn: "10.0.1.42 或 host.example.com",
        },
        EditorFieldPort => "editor.field_port" {
            en: "Port",
            zh_cn: "端口",
        },
        EditorFieldUsername => "editor.field_username" {
            en: "Username *",
            zh_cn: "用户名 *",
        },
        EditorFieldGroup => "editor.field_group" {
            en: "Group",
            zh_cn: "分组",
        },
        EditorPlaceholderGroup => "editor.placeholder_group" {
            en: "Production",
            zh_cn: "生产环境",
        },
        EditorSectionAuth => "editor.section_auth" {
            en: "Authentication",
            zh_cn: "身份认证",
        },
        EditorAuthPrivateKey => "editor.auth_private_key" {
            en: "Private Key",
            zh_cn: "私钥",
        },
        EditorAuthAgent => "editor.auth_agent" {
            en: "SSH Agent",
            zh_cn: "SSH 代理",
        },
        EditorAuthPassword => "editor.auth_password" {
            en: "Password",
            zh_cn: "密码",
        },
        EditorAuthHardwareKey => "editor.auth_hardware_key" {
            en: "FIDO2 Key",
            zh_cn: "FIDO2 密钥",
        },
        EditorFieldIdentityFile => "editor.field_identity_file" {
            en: "Identity File",
            zh_cn: "私钥文件路径",
        },
        EditorFieldKeyPassphrase => "editor.field_key_passphrase" {
            en: "Key Passphrase",
            zh_cn: "私钥口令",
        },
        EditorPlaceholderReplacePassphrase => "editor.placeholder_replace_passphrase" {
            en: "Enter new passphrase to replace…",
            zh_cn: "输入新口令以替换…",
        },
        EditorPlaceholderPassphrase => "editor.placeholder_passphrase" {
            en: "Passphrase…",
            zh_cn: "输入私钥口令…",
        },
        EditorHintPassphrase => "editor.hint_passphrase" (fn hint_passphrase(vault)) {
            en: "Stored in {vault}.",
            zh_cn: "存储于 {vault}。",
        },
        EditorClearPassphraseBanner => "editor.clear_passphrase_banner" {
            en: "Passphrase will be removed on save",
            zh_cn: "保存时将清除已保存的私钥口令",
        },
        EditorFieldPassword => "editor.field_password" {
            en: "Password",
            zh_cn: "密码",
        },
        EditorPlaceholderReplacePassword => "editor.placeholder_replace_password" {
            en: "Enter new password to replace…",
            zh_cn: "输入新密码以替换…",
        },
        EditorPlaceholderPassword => "editor.placeholder_password" {
            en: "Password…",
            zh_cn: "输入密码…",
        },
        EditorHintPassword => "editor.hint_password" (fn hint_password(vault)) {
            en: "Stored in {vault}.",
            zh_cn: "存储于 {vault}。",
        },
        EditorClearPasswordBanner => "editor.clear_password_banner" {
            en: "Password will be removed on save",
            zh_cn: "保存时将清除已保存的密码",
        },
        EditorFieldSkPath => "editor.field_sk_path" {
            en: "Key Handle File",
            zh_cn: "密钥句柄文件",
        },
        EditorPlaceholderSkPath => "editor.placeholder_sk_path" {
            en: "~/.ssh/id_ed25519_sk",
            zh_cn: "~/.ssh/id_ed25519_sk",
        },
        EditorSkResidentToggle => "editor.sk_resident_toggle" {
            en: "Resident Key",
            zh_cn: "常驻密钥",
        },
        EditorSectionAgent => "editor.section_agent" {
            en: "SSH Agent Preference",
            zh_cn: "SSH 代理偏好",
        },
        EditorAgentAuto => "editor.agent_auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        EditorAgentSystem => "editor.agent_system" {
            en: "System",
            zh_cn: "系统",
        },
        EditorAgentOnePassword => "editor.agent_1password" {
            en: "1Password",
            zh_cn: "1Password",
        },
        EditorAgentCustom => "editor.agent_custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        EditorAgentDisabled => "editor.agent_disabled" {
            en: "Disabled",
            zh_cn: "禁用",
        },
        EditorFieldCustomAgent => "editor.field_custom_agent" {
            en: "Agent Path",
            zh_cn: "代理路径",
        },
        EditorPlaceholderCustomAgent => "editor.placeholder_custom_agent" {
            en: "~/.1password/agent.sock or \\\\.\\pipe\\openssh-ssh-agent",
            zh_cn: "~/.1password/agent.sock 或 \\\\.\\pipe\\openssh-ssh-agent",
        },
        EditorSectionRouting => "editor.section_routing" {
            en: "Jump Host & Proxy Routing",
            zh_cn: "跳板机与代理路由",
        },
        EditorFieldJumpHost => "editor.field_jump_host" {
            en: "ProxyJump",
            zh_cn: "跳板机 (ProxyJump)",
        },
        EditorPlaceholderJumpHost => "editor.placeholder_jump_host" {
            en: "bastion1,user@bastion2:2222",
            zh_cn: "bastion1,user@bastion2:2222",
        },
        EditorFieldProxyCommand => "editor.field_proxy_command" {
            en: "ProxyCommand",
            zh_cn: "代理命令 (ProxyCommand)",
        },
        EditorPlaceholderProxyCommand => "editor.placeholder_proxy_command" {
            en: "ssh -W %h:%p bastion",
            zh_cn: "例如：ssh -W %h:%p bastion",
        },
        EditorSectionOpenssh => "editor.section_openssh" {
            en: "Advanced OpenSSH",
            zh_cn: "OpenSSH 高级选项",
        },
        EditorFieldCertificateFiles => "editor.field_certificate_files" {
            en: "Certificate Files",
            zh_cn: "证书文件",
        },
        EditorPlaceholderCertificateFiles => "editor.placeholder_certificate_files" {
            en: "~/.ssh/id_ed25519-cert.pub",
            zh_cn: "~/.ssh/id_ed25519-cert.pub",
        },
        EditorForwardAgentToggle => "editor.forward_agent_toggle" {
            en: "Forward SSH Agent",
            zh_cn: "转发 SSH 代理",
        },
        EditorForwardX11Toggle => "editor.forward_x11_toggle" {
            en: "Forward X11",
            zh_cn: "X11 转发",
        },
        EditorForwardX11TrustedToggle => "editor.forward_x11_trusted_toggle" {
            en: "Trusted X11 Forwarding",
            zh_cn: "受信任的 X11 转发",
        },
        EditorGssapiAuthToggle => "editor.gssapi_auth_toggle" {
            en: "GSSAPI / Kerberos Auth",
            zh_cn: "GSSAPI / Kerberos 认证",
        },
        EditorGssapiDelegateToggle => "editor.gssapi_delegate_toggle" {
            en: "Delegate GSSAPI Credentials",
            zh_cn: "委派 GSSAPI 凭据",
        },
        EditorLegacyCompatToggle => "editor.legacy_compat_toggle" {
            en: "Legacy compatibility",
            zh_cn: "旧设备兼容模式",
        },
        EditorLegacyCompatDesc => "editor.legacy_compat_desc" {
            en: "Enables weak legacy SSH crypto (ssh-rsa/SHA-1, DH group1/14-sha1, AES-CBC, HMAC-SHA1) for older routers, switches, and embedded devices. Only enable for trusted legacy hosts.",
            zh_cn: "启用弱加密旧算法（ssh-rsa/SHA-1、DH group1/14-sha1、AES-CBC、HMAC-SHA1）以兼容老旧路由器、交换机和嵌入式设备。仅在受信任的旧主机上开启。",
        },
        BadgeLegacy => "badge.legacy" {
            en: "LEGACY",
            zh_cn: "弱加密兼容",
        },
        TooltipLegacyBadge => "tooltip.legacy_badge" {
            en: "Legacy weak crypto compatibility enabled for this host",
            zh_cn: "此主机已启用弱加密旧设备兼容模式",
        },
        BannerLegacyCrypto => "banner.legacy_crypto" (fn banner_legacy_crypto(host)) {
            en: "Legacy weak SSH crypto compatibility is enabled for {host} (SHA-1 / DH-group1 / AES-CBC). Use only for trusted legacy devices.",
            zh_cn: "已为 {host} 启用弱加密旧设备兼容模式（SHA-1 / DH-group1 / AES-CBC），请仅用于受信任的老旧设备。",
        },
        EditorSectionTotp => "editor.section_totp" {
            en: "TOTP (2FA Authenticator)",
            zh_cn: "TOTP 双因素动态验证",
        },
        EditorTotpEnableToggle => "editor.totp_enable_toggle" {
            en: "Enable TOTP Auto-Fill & Live Code",
            zh_cn: "启用 TOTP 自动填充与实时验证码",
        },
        EditorFieldTotpSecret => "editor.field_totp_secret" {
            en: "TOTP Secret or otpauth:// URI",
            zh_cn: "TOTP 密钥或 otpauth:// 链接",
        },
        EditorPlaceholderTotpSecret => "editor.placeholder_totp_secret" {
            en: "Paste Base32 secret or otpauth://totp/…",
            zh_cn: "粘贴 Base32 密钥或 otpauth://totp/…",
        },
        EditorPlaceholderReplaceTotpSecret => "editor.placeholder_replace_totp_secret" {
            en: "Enter new secret or otpauth:// URI to replace…",
            zh_cn: "输入新密钥或 otpauth:// 链接以替换…",
        },
        EditorClearTotpSecretBanner => "editor.clear_totp_secret_banner" {
            en: "TOTP secret will be removed from keychain on save",
            zh_cn: "保存时将从系统钥匙串移除 TOTP 密钥",
        },
        EditorTotpDigits => "editor.totp_digits" {
            en: "Digits",
            zh_cn: "位数",
        },
        EditorTotpAlgorithm => "editor.totp_algorithm" {
            en: "Algorithm",
            zh_cn: "算法",
        },
        EditorTotpPeriod => "editor.totp_period" {
            en: "Period (s)",
            zh_cn: "周期 (秒)",
        },
        EditorTotpPromptRegex => "editor.totp_prompt_regex" {
            en: "Auto-Fill Prompt Regex",
            zh_cn: "自动填充提示匹配正则",
        },
        EditorPlaceholderTotpRegex => "editor.placeholder_totp_regex" {
            en: "Leave empty for default MFA prompt matching",
            zh_cn: "留空以使用默认 MFA 提示匹配规则",
        },
        EditorTotpLivePreview => "editor.totp_live_preview" {
            en: "Live TOTP Preview",
            zh_cn: "实时 TOTP 预览",
        },
        EditorTotpKeychainNote => "editor.totp_keychain_note" (fn totp_keychain_note(vault)) {
            en: "Secret is stored exclusively in {vault}, never in config files.",
            zh_cn: "密钥仅安全存储于 {vault}，绝不写入配置文件。",
        },
        EditorErrTotpSecretInvalid => "editor.err_totp_secret_invalid" {
            en: "Invalid TOTP Base32 secret or otpauth:// URI.",
            zh_cn: "无效的 TOTP Base32 密钥或 otpauth:// 链接。",
        },
        EditorErrTotpPeriodRange => "editor.err_totp_period_range" {
            en: "TOTP period must be between 5 and 300 seconds.",
            zh_cn: "TOTP 周期必须在 5 到 300 秒之间。",
        },
        EditorErrTotpRegexInvalid => "editor.err_totp_regex_invalid" {
            en: "Invalid TOTP prompt regular expression.",
            zh_cn: "TOTP 提示匹配正则表达式无效。",
        },
        TotpModalTitle => "totp.modal_title" {
            en: "TOTP Authenticator Code",
            zh_cn: "TOTP 动态验证码",
        },
        TotpModalSubtitle => "totp.modal_subtitle" (fn totp_modal_subtitle(host)) {
            en: "One-time code for {host}",
            zh_cn: "{host} 的一次性动态验证码",
        },
        TotpRemainingSecs => "totp.remaining_secs" (fn totp_remaining_secs(secs)) {
            en: "{secs}s",
            zh_cn: "{secs} 秒",
        },
        TotpCopyCode => "totp.copy_code" {
            en: "Copy Code",
            zh_cn: "复制验证码",
        },
        TotpCopied => "totp.copied" {
            en: "Copied",
            zh_cn: "已复制",
        },
        TotpLoading => "totp.loading" {
            en: "Unlocking TOTP secret from keychain…",
            zh_cn: "正在从系统钥匙串读取 TOTP 密钥…",
        },
        TotpMissingSecret => "totp.missing_secret" {
            en: "No TOTP secret stored in keychain for this host. Edit the host to add one.",
            zh_cn: "系统钥匙串中未保存该主机的 TOTP 密钥，请编辑主机进行配置。",
        },
        TotpVaultCanceled => "totp.vault_canceled" {
            en: "OS credential verification was canceled.",
            zh_cn: "已取消系统凭据验证。",
        },
        TooltipOpenTotp => "tooltip.open_totp" {
            en: "Show TOTP Code",
            zh_cn: "查看 TOTP 动态验证码",
        },
        AuthTitleFido2Pin => "auth.title_fido2_pin" {
            en: "Security Key PIN",
            zh_cn: "安全密钥 PIN",
        },
        AuthSubtitleFido2Pin => "auth.subtitle_fido2_pin" (fn auth_subtitle_fido2_pin(target)) {
            en: "Enter FIDO2 PIN for {target}",
            zh_cn: "请输入用于 {target} 的 FIDO2 PIN",
        },
        AuthPlaceholderFido2Pin => "auth.placeholder_fido2_pin" {
            en: "Enter security key PIN…",
            zh_cn: "输入安全密钥 PIN…",
        },
        EditorFieldSetEnv => "editor.field_set_env" {
            en: "SetEnv",
            zh_cn: "SetEnv",
        },
        EditorPlaceholderSetEnv => "editor.placeholder_set_env" {
            en: "COLORTERM=truecolor, LANG=en_US.UTF-8",
            zh_cn: "COLORTERM=truecolor, LANG=en_US.UTF-8",
        },
        EditorFieldSendEnv => "editor.field_send_env" {
            en: "SendEnv",
            zh_cn: "SendEnv",
        },
        EditorPlaceholderSendEnv => "editor.placeholder_send_env" {
            en: "LANG LC_* -LC_ALL",
            zh_cn: "LANG LC_* -LC_ALL",
        },
        EditorOpensshActiveSummary => "editor.openssh_active_summary" (fn openssh_active_summary(summary)) {
            en: "Active OpenSSH options: {summary}",
            zh_cn: "已启用的 OpenSSH 选项：{summary}",
        },
        EditorSectionRemoteShell => "editor.section_remote_shell" {
            en: "REMOTE SHELL INTEGRATION",
            zh_cn: "远程 Shell 集成",
        },
        EditorRemoteShellOff => "editor.remote_shell.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        EditorRemoteShellInjectMemory => "editor.remote_shell.inject_memory" {
            en: "In-Memory",
            zh_cn: "内存注入",
        },
        EditorRemoteShellInstallRemote => "editor.remote_shell.install_remote" {
            en: "Install Remote",
            zh_cn: "安装到远端",
        },
        EditorRemoteShellDescOff => "editor.remote_shell.desc_off" {
            en: "Do not inject shell integration on this host (opt-in per host).",
            zh_cn: "不在该主机上注入 Shell 集成（按主机主动开启）。",
        },
        EditorRemoteShellDescInjectMemory => "editor.remote_shell.desc_inject_memory" {
            en: "Bootstrap OSC 133 / OSC 7 / OSC 1337 in memory at login for bash/zsh without writing any remote files.",
            zh_cn: "登录时在内存中为 bash/zsh 注入 OSC 133 / OSC 7 / OSC 1337，不写入任何远端文件。",
        },
        EditorRemoteShellDescInstallRemote => "editor.remote_shell.desc_install_remote" {
            en: "Install script to ~/.config/pawsh/shell-integration.sh on this host and source it for bash/zsh sessions.",
            zh_cn: "将脚本安装到远端主机的 ~/.config/pawsh/shell-integration.sh 并在 bash/zsh 会话中自动加载。",
        },
        EditorFieldStartupCmd => "editor.field_startup_cmd" {
            en: "Startup Command",
            zh_cn: "启动命令",
        },
        EditorPlaceholderStartupCmd => "editor.placeholder_startup_cmd" {
            en: "tmux attach || tmux",
            zh_cn: "tmux attach || tmux",
        },
        EditorProxyNone => "editor.proxy_none" {
            en: "Direct",
            zh_cn: "直连",
        },
        EditorProxyHttp => "editor.proxy_http" {
            en: "HTTP CONNECT",
            zh_cn: "HTTP CONNECT",
        },
        EditorProxySocks5 => "editor.proxy_socks5" {
            en: "SOCKS5",
            zh_cn: "SOCKS5",
        },
        EditorFieldProxyHost => "editor.field_proxy_host" {
            en: "Proxy Host",
            zh_cn: "代理主机",
        },
        EditorPlaceholderProxyHost => "editor.placeholder_proxy_host" {
            en: "proxy.corp.internal",
            zh_cn: "proxy.corp.internal",
        },
        EditorFieldProxyPort => "editor.field_proxy_port" {
            en: "Proxy Port",
            zh_cn: "代理端口",
        },
        EditorFieldProxyUser => "editor.field_proxy_user" {
            en: "Proxy User",
            zh_cn: "代理用户名",
        },
        EditorFieldProxyPassword => "editor.field_proxy_password" {
            en: "Proxy Password",
            zh_cn: "代理密码",
        },
        EditorPlaceholderReplaceProxyPw => "editor.placeholder_replace_proxy_pw" {
            en: "Enter new proxy password to replace…",
            zh_cn: "输入新代理密码以替换…",
        },
        EditorPlaceholderProxyPw => "editor.placeholder_proxy_pw" {
            en: "Proxy password…",
            zh_cn: "输入代理密码…",
        },
        EditorClearProxyPwBanner => "editor.clear_proxy_pw_banner" {
            en: "Proxy password will be removed on save",
            zh_cn: "保存时将清除已保存的代理密码",
        },
        EditorSectionEnvironment => "editor.section_environment" {
            en: "Environment",
            zh_cn: "环境标签",
        },
        EditorEnvNone => "editor.env_none" {
            en: "None",
            zh_cn: "无",
        },
        EditorEnvProd => "editor.env_prod" {
            en: "Prod",
            zh_cn: "生产",
        },
        EditorEnvStaging => "editor.env_staging" {
            en: "Staging",
            zh_cn: "预发布",
        },
        EditorEnvDev => "editor.env_dev" {
            en: "Dev",
            zh_cn: "开发",
        },
        EditorEnvTesting => "editor.env_testing" {
            en: "Test",
            zh_cn: "测试",
        },
        EditorEnvSandbox => "editor.env_sandbox" {
            en: "Sandbox",
            zh_cn: "沙箱",
        },
        EditorEnvCustom => "editor.env_custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        EditorFieldEnvLabel => "editor.field_env_label" {
            en: "Custom Env Label",
            zh_cn: "自定义环境标签",
        },
        EditorPlaceholderEnvLabel => "editor.placeholder_env_label" {
            en: "e.g. DR-SITE",
            zh_cn: "例如 DR-SITE",
        },
        EditorFieldEnvColor => "editor.field_env_color" {
            en: "Top Bar / Border Color (#HEX)",
            zh_cn: "顶栏 / 边框颜色 (#HEX)",
        },
        EditorPlaceholderEnvColor => "editor.placeholder_env_color" {
            en: "#E5484D",
            zh_cn: "#E5484D",
        },
        EditorFieldEnvWatermark => "editor.field_env_watermark" {
            en: "Watermark Text",
            zh_cn: "水印文本",
        },
        EditorPlaceholderEnvWatermark => "editor.placeholder_env_watermark" {
            en: "PRODUCTION",
            zh_cn: "PRODUCTION",
        },
        EditorLabelTag => "editor.label_tag" {
            en: "Tag",
            zh_cn: "颜色标签",
        },
        EditorFavorite => "editor.favorite" {
            en: "Favorite",
            zh_cn: "收藏",
        },
        EditorSyncSshConfigTitle => "editor.sync_ssh_config_title" {
            en: "Sync with ~/.ssh/config",
            zh_cn: "同步到 ~/.ssh/config",
        },
        EditorSyncSshConfigDesc => "editor.sync_ssh_config_desc" (fn sync_ssh_config_desc(alias, file)) {
            en: "Host '{alias}' in {file}",
            zh_cn: "写入 {file}（Host '{alias}'）",
        },
        EditorSavedInVault => "editor.saved_in_vault" (fn saved_in_vault(vault)) {
            en: "Saved in {vault}",
            zh_cn: "已保存于 {vault}",
        },
        EditorClear => "editor.clear" {
            en: "Clear",
            zh_cn: "清除",
        },
        EditorUndo => "editor.undo" {
            en: "Undo",
            zh_cn: "撤销",
        },
        EditorDelete => "editor.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        EditorFooterHint => "editor.footer_hint" {
            en: "Tab next field · ↵ Save",
            zh_cn: "Tab 切换字段 · ↵ 保存",
        },
        EditorCancel => "editor.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        EditorSaveHost => "editor.save_host" {
            en: "Save Host",
            zh_cn: "保存主机",
        },
        EditorSaveChanges => "editor.save_changes" {
            en: "Save Changes",
            zh_cn: "保存修改",
        },
        EditorErrHostnameRequired => "editor.err_hostname_required" {
            en: "Hostname or IP address is required.",
            zh_cn: "请输入主机名或 IP 地址。",
        },
        EditorErrHostnameWhitespace => "editor.err_hostname_whitespace" {
            en: "Hostname must not contain whitespace.",
            zh_cn: "主机名不能包含空格。",
        },
        EditorErrUsernameRequired => "editor.err_username_required" {
            en: "Username is required.",
            zh_cn: "请输入用户名。",
        },
        EditorErrPortRange => "editor.err_port_range" {
            en: "Port must be a number between 1 and 65535.",
            zh_cn: "端口必须是 1 到 65535 之间的数字。",
        },
        EditorErrIdentityRequired => "editor.err_identity_required" {
            en: "Identity file path is required.",
            zh_cn: "请输入私钥文件路径。",
        },
        EditorErrCustomAgentRequired => "editor.err_custom_agent_required" {
            en: "Custom agent path is required.",
            zh_cn: "请输入自定义代理路径。",
        },
        EditorErrProxyHostRequired => "editor.err_proxy_host_required" {
            en: "Proxy host is required.",
            zh_cn: "请输入代理主机。",
        },
        EditorErrProxyHostWhitespace => "editor.err_proxy_host_whitespace" {
            en: "Proxy host must not contain whitespace.",
            zh_cn: "代理主机不能包含空格。",
        },
        EditorErrProxyPortRange => "editor.err_proxy_port_range" {
            en: "Proxy port must be a number between 1 and 65535.",
            zh_cn: "代理端口必须是 1 到 65535 之间的数字。",
        },
        EditorErrEnvLabelRequired => "editor.err_env_label_required" {
            en: "Custom environment label is required.",
            zh_cn: "请输入自定义环境标签。",
        },
        EditorErrSetEnvInvalid => "editor.err_set_env_invalid" {
            en: "Use KEY=VALUE format (e.g. LANG=en_US.UTF-8).",
            zh_cn: "请使用有效的 KEY=VALUE 格式（例如 LANG=en_US.UTF-8）。",
        },
        EditorErrProxyCommandInvalid => "editor.err_proxy_command_invalid" {
            en: "ProxyCommand must be a single line.",
            zh_cn: "ProxyCommand 必须是单行命令。",
        },

        // SSH Key Manager modal
        KeymgrTitle => "keymgr.title" {
            en: "SSH Key Manager",
            zh_cn: "SSH 密钥管理器",
        },
        KeymgrTabKeys => "keymgr.tab_keys" {
            en: "Keys",
            zh_cn: "密钥列表",
        },
        KeymgrTabGenerate => "keymgr.tab_generate" {
            en: "Generate",
            zh_cn: "生成密钥",
        },
        KeymgrTabCopyId => "keymgr.tab_copy_id" {
            en: "Deploy Key",
            zh_cn: "部署公钥",
        },
        KeymgrDirLabel => "keymgr.dir_label" {
            en: "Directory",
            zh_cn: "密钥目录",
        },
        KeymgrRefresh => "keymgr.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        KeymgrShowMd5 => "keymgr.show_md5" {
            en: "MD5",
            zh_cn: "MD5",
        },
        KeymgrScanning => "keymgr.scanning" {
            en: "Scanning SSH keys…",
            zh_cn: "正在扫描 SSH 密钥…",
        },
        KeymgrEmptyTitle => "keymgr.empty_title" {
            en: "No SSH keys found",
            zh_cn: "未发现 SSH 密钥",
        },
        KeymgrEmptyCta => "keymgr.empty_cta" {
            en: "Generate Key Pair",
            zh_cn: "生成密钥对",
        },
        KeymgrBadgeEncrypted => "keymgr.badge_encrypted" {
            en: "Encrypted",
            zh_cn: "已加密",
        },
        KeymgrBadgeCert => "keymgr.badge_cert" {
            en: "Cert",
            zh_cn: "证书",
        },
        KeymgrBits => "keymgr.bits" (fn keymgr_bits(bits)) {
            en: "{bits}-bit",
            zh_cn: "{bits} 位",
        },
        KeymgrFpSha256 => "keymgr.fp_sha256" {
            en: "SHA-256",
            zh_cn: "SHA-256",
        },
        KeymgrFpMd5 => "keymgr.fp_md5" {
            en: "MD5",
            zh_cn: "MD5",
        },
        KeymgrCopyPublicKey => "keymgr.copy_public_key" {
            en: "Copy Public Key",
            zh_cn: "复制公钥",
        },
        KeymgrDeployKey => "keymgr.deploy_key" {
            en: "Deploy",
            zh_cn: "部署公钥",
        },
        KeymgrCopiedPublicKey => "keymgr.copied_public_key" {
            en: "Public key copied to clipboard.",
            zh_cn: "公钥已复制到剪贴板。",
        },
        KeymgrGenAlgorithm => "keymgr.gen_algorithm" {
            en: "Key Algorithm",
            zh_cn: "密钥算法",
        },
        KeymgrAlgEd25519 => "keymgr.alg_ed25519" {
            en: "Ed25519",
            zh_cn: "Ed25519",
        },
        KeymgrAlgEcdsaP256 => "keymgr.alg_ecdsa_p256" {
            en: "ECDSA P-256",
            zh_cn: "ECDSA P-256",
        },
        KeymgrAlgEcdsaP384 => "keymgr.alg_ecdsa_p384" {
            en: "ECDSA P-384",
            zh_cn: "ECDSA P-384",
        },
        KeymgrAlgRsa2048 => "keymgr.alg_rsa_2048" {
            en: "RSA 2048",
            zh_cn: "RSA 2048",
        },
        KeymgrAlgRsa4096 => "keymgr.alg_rsa_4096" {
            en: "RSA 4096",
            zh_cn: "RSA 4096",
        },
        KeymgrGenFilename => "keymgr.gen_filename" {
            en: "Key Filename",
            zh_cn: "密钥文件名",
        },
        KeymgrGenFilenamePlaceholder => "keymgr.gen_filename_placeholder" {
            en: "id_ed25519",
            zh_cn: "id_ed25519",
        },
        KeymgrGenTargetPath => "keymgr.gen_target_path" (fn gen_target_path(path)) {
            en: "{path} (+ .pub)",
            zh_cn: "{path}（及 .pub）",
        },
        KeymgrGenComment => "keymgr.gen_comment" {
            en: "Comment",
            zh_cn: "备注",
        },
        KeymgrGenCommentPlaceholder => "keymgr.gen_comment_placeholder" {
            en: "user@pawsh",
            zh_cn: "user@pawsh",
        },
        KeymgrGenPassphrase => "keymgr.gen_passphrase" {
            en: "Passphrase",
            zh_cn: "口令",
        },
        KeymgrGenPassphrasePlaceholder => "keymgr.gen_passphrase_placeholder" {
            en: "Optional passphrase…",
            zh_cn: "输入口令…",
        },
        KeymgrGenConfirmPassphrase => "keymgr.gen_confirm_passphrase" {
            en: "Confirm Passphrase",
            zh_cn: "确认私钥口令",
        },
        KeymgrGenConfirmPlaceholder => "keymgr.gen_confirm_placeholder" {
            en: "Confirm passphrase…",
            zh_cn: "确认口令…",
        },
        KeymgrGenSaveVault => "keymgr.gen_save_vault" (fn gen_save_vault(vault)) {
            en: "Save passphrase in {vault}",
            zh_cn: "将口令保存到 {vault}",
        },
        KeymgrGenOverwriteWarn => "keymgr.gen_overwrite_warn" (fn gen_overwrite_warn(path)) {
            en: "Key file already exists at {path}.",
            zh_cn: "{path} 已存在密钥文件。",
        },
        KeymgrGenOverwriteConfirm => "keymgr.gen_overwrite_confirm" {
            en: "Overwrite existing key files",
            zh_cn: "确认覆盖已有密钥文件",
        },
        KeymgrGenSubmit => "keymgr.gen_submit" {
            en: "Generate Key Pair",
            zh_cn: "生成密钥对",
        },
        KeymgrGenWorking => "keymgr.gen_working" {
            en: "Generating key pair…",
            zh_cn: "正在生成密钥对…",
        },
        KeymgrGenSuccess => "keymgr.gen_success" (fn gen_success(name, fp)) {
            en: "Generated {name} ({fp}).",
            zh_cn: "已生成密钥 {name}（{fp}）。",
        },
        KeymgrGenSuccessSavedVault => "keymgr.gen_success_saved_vault" (fn gen_success_saved_vault(name, fp)) {
            en: "Generated {name} ({fp}).",
            zh_cn: "已生成密钥 {name}（{fp}）。",
        },
        KeymgrErrFilenameRequired => "keymgr.err_filename_required" {
            en: "Key filename is required.",
            zh_cn: "请输入密钥文件名。",
        },
        KeymgrErrFilenameInvalid => "keymgr.err_filename_invalid" {
            en: "Invalid key filename.",
            zh_cn: "密钥文件名无效。",
        },
        KeymgrErrPassphraseMismatch => "keymgr.err_passphrase_mismatch" {
            en: "Passphrase and confirmation do not match.",
            zh_cn: "两次输入的私钥口令不一致。",
        },
        KeymgrErrOverwriteRequired => "keymgr.err_overwrite_required" {
            en: "Key file already exists. Confirm overwrite to replace it.",
            zh_cn: "密钥文件已存在，请确认覆盖。",
        },
        KeymgrCopyidSelectKey => "keymgr.copyid_select_key" {
            en: "Public Key",
            zh_cn: "选择公钥",
        },
        KeymgrCopyidSelectTarget => "keymgr.copyid_select_target" {
            en: "Target Host or Session",
            zh_cn: "目标主机或会话",
        },
        KeymgrCopyidLiveSessions => "keymgr.copyid_live_sessions" {
            en: "Active Sessions",
            zh_cn: "活动会话",
        },
        KeymgrCopyidSavedHosts => "keymgr.copyid_saved_hosts" {
            en: "Saved & ~/.ssh/config Hosts",
            zh_cn: "已保存及 ~/.ssh/config 主机",
        },
        KeymgrCopyidBadgeLive => "keymgr.copyid_badge_live" {
            en: "Live",
            zh_cn: "在线",
        },
        KeymgrCopyidBadgeSaved => "keymgr.copyid_badge_saved" {
            en: "Saved",
            zh_cn: "已保存",
        },
        KeymgrCopyidBadgeConfig => "keymgr.copyid_badge_config" {
            en: ".ssh",
            zh_cn: ".ssh",
        },
        KeymgrCopyidNoTargets => "keymgr.copyid_no_targets" {
            en: "No hosts or active sessions.",
            zh_cn: "暂无主机或活动会话。",
        },
        KeymgrCopyidSubmit => "keymgr.copyid_submit" {
            en: "Install Public Key",
            zh_cn: "安装公钥",
        },
        KeymgrCopyidWorking => "keymgr.copyid_working" {
            en: "Installing public key…",
            zh_cn: "正在安装公钥…",
        },
        KeymgrCopyidAdded => "keymgr.copyid_added" (fn copyid_added(target)) {
            en: "Public key installed on {target}.",
            zh_cn: "已安装公钥到 {target}。",
        },
        KeymgrCopyidAlreadyPresent => "keymgr.copyid_already_present" (fn copyid_already_present(target)) {
            en: "Public key is already authorized on {target}.",
            zh_cn: "公钥已存在于 {target} 的 authorized_keys 中。",
        },
        KeymgrCopyidErrNoKey => "keymgr.copyid_err_no_key" {
            en: "Select a key first.",
            zh_cn: "请先选择密钥。",
        },
        KeymgrCopyidErrNoTarget => "keymgr.copyid_err_no_target" {
            en: "Select a target host or session.",
            zh_cn: "请先选择目标主机或会话。",
        },
        KeymgrCopyidErrSessionGone => "keymgr.copyid_err_session_gone" {
            en: "The selected live SSH session is no longer connected.",
            zh_cn: "所选的活动 SSH 会话已断开连接。",
        },
        KeymgrCopyidErrProfileGone => "keymgr.copyid_err_profile_gone" {
            en: "The selected SSH host profile could not be found.",
            zh_cn: "未找到所选的 SSH 主机配置。",
        },

        // Competitor Host Importer modal
        ImportTitle => "import.title" {
            en: "Import SSH Hosts",
            zh_cn: "导入 SSH 主机",
        },
        ImportSectionFormat => "import.section_format" {
            en: "Source Format",
            zh_cn: "来源格式",
        },
        ImportFmtAuto => "import.fmt_auto" {
            en: "Auto-Detect",
            zh_cn: "自动识别",
        },
        ImportFmtTermiusJson => "import.fmt_termius_json" {
            en: "Termius JSON",
            zh_cn: "Termius JSON",
        },
        ImportFmtTermiusCsv => "import.fmt_termius_csv" {
            en: "Termius CSV",
            zh_cn: "Termius CSV",
        },
        ImportFmtTabby => "import.fmt_tabby" {
            en: "Tabby YAML",
            zh_cn: "Tabby YAML",
        },
        ImportFmtMobaXterm => "import.fmt_mobaxterm" {
            en: "MobaXterm",
            zh_cn: "MobaXterm",
        },
        ImportFmtXshell => "import.fmt_xshell" {
            en: "Xshell (.xsh)",
            zh_cn: "Xshell (.xsh)",
        },
        ImportFmtPuttyReg => "import.fmt_putty_reg" {
            en: "PuTTY (.reg)",
            zh_cn: "PuTTY (.reg)",
        },
        ImportFmtPuttyRegistry => "import.fmt_putty_registry" {
            en: "PuTTY Registry",
            zh_cn: "PuTTY 注册表",
        },
        ImportFmtFinalShell => "import.fmt_finalshell" {
            en: "FinalShell",
            zh_cn: "FinalShell",
        },
        ImportModePath => "import.mode_path" {
            en: "File / Folder Path",
            zh_cn: "文件 / 文件夹路径",
        },
        ImportModePaste => "import.mode_paste" {
            en: "Paste Content",
            zh_cn: "直接粘贴文本",
        },
        ImportFieldPath => "import.field_path" {
            en: "Export File or Directory Path",
            zh_cn: "导出文件或目录路径",
        },
        ImportPlaceholderPath => "import.placeholder_path" {
            en: "Path to export file or folder…",
            zh_cn: "输入导出文件或目录路径…",
        },
        ImportFieldPaste => "import.field_paste" {
            en: "Paste Exported Host Data",
            zh_cn: "粘贴导出的主机配置文本",
        },
        ImportPlaceholderPaste => "import.placeholder_paste" {
            en: "Paste exported host config here…",
            zh_cn: "在此粘贴导出的主机配置…",
        },
        ImportPasteClipboard => "import.paste_clipboard" {
            en: "Paste from Clipboard",
            zh_cn: "从剪贴板粘贴",
        },
        ImportReadWindowsRegistry => "import.read_windows_registry" {
            en: "Read Windows PuTTY Registry",
            zh_cn: "读取 Windows PuTTY 注册表",
        },
        ImportPreviewBtn => "import.preview_btn" {
            en: "Preview",
            zh_cn: "预览解析",
        },
        ImportDetectedFormat => "import.detected_format" (fn detected_format(format)) {
            en: "Detected: {format}",
            zh_cn: "已识别格式：{format}",
        },
        ImportPasteStats => "import.paste_stats" (fn paste_stats(lines, chars)) {
            en: "{lines, plural, one {# line} other {# lines}} · {chars, plural, one {# char} other {# chars}}",
            zh_cn: "{lines} 行 · {chars} 字符",
        },
        ImportSectionPreview => "import.section_preview" {
            en: "Discovered Hosts",
            zh_cn: "发现的主机",
        },
        ImportSummaryCounts => "import.summary_counts" (fn summary_counts(total, selected, duplicates, skipped)) {
            en: "{total, plural, one {# host} other {# hosts}} · {selected} selected · {duplicates, plural, one {# duplicate} other {# duplicates}} · {skipped} skipped",
            zh_cn: "共 {total} 台 · 已选 {selected} 台 · 重复 {duplicates} 台 · 跳过 {skipped} 条",
        },
        ImportSelectAll => "import.select_all" {
            en: "Select All",
            zh_cn: "全选",
        },
        ImportSelectNone => "import.select_none" {
            en: "Select None",
            zh_cn: "全不选",
        },
        ImportBadgeDuplicate => "import.badge_duplicate" {
            en: "Duplicate",
            zh_cn: "重复",
        },
        ImportAuthAuto => "import.auth_auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        ImportAuthAgent => "import.auth_agent" {
            en: "Agent",
            zh_cn: "代理",
        },
        ImportAuthPassword => "import.auth_password" {
            en: "Password",
            zh_cn: "密码",
        },
        ImportAuthPrivateKey => "import.auth_private_key" {
            en: "Private Key",
            zh_cn: "私钥",
        },
        ImportAuthKbi => "import.auth_kbi" {
            en: "KBI",
            zh_cn: "交互认证",
        },
        ImportWarningsHeading => "import.warnings_heading" (fn warnings_heading(count)) {
            en: "Import Warnings ({count})",
            zh_cn: "导入警告（{count}）",
        },
        ImportSectionDuplicates => "import.section_duplicates" {
            en: "Duplicate Handling",
            zh_cn: "重复主机处理策略",
        },
        ImportDupSkip => "import.dup_skip" {
            en: "Skip Existing",
            zh_cn: "跳过已存在",
        },
        ImportDupOverwrite => "import.dup_overwrite" {
            en: "Overwrite Matching",
            zh_cn: "覆盖匹配项",
        },
        ImportDupKeepBoth => "import.dup_keep_both" {
            en: "Keep Both",
            zh_cn: "两者都保留",
        },
        ImportMergeBtn => "import.merge_btn" (fn merge_btn(count)) {
            en: "Import {count, plural, one {# Host} other {# Hosts}}",
            zh_cn: "导入 {count} 台主机",
        },
        ImportMergeSummary => "import.merge_summary" (fn merge_summary(added, overwritten, skipped)) {
            en: "Import complete: {added} added · {overwritten} updated · {skipped} skipped.",
            zh_cn: "导入完成：新增 {added} 台 · 更新 {overwritten} 台 · 跳过重复 {skipped} 台。",
        },
        ImportEmptyPreview => "import.empty_preview" {
            en: "No SSH hosts discovered in this source.",
            zh_cn: "未在该来源中发现可用的 SSH 主机。",
        },
        ImportErrPathRequired => "import.err_path_required" {
            en: "Enter a file or directory path to preview.",
            zh_cn: "请先输入文件或目录路径再预览。",
        },
        ImportErrPasteRequired => "import.err_paste_required" {
            en: "Paste export text before previewing.",
            zh_cn: "请先粘贴导出文本再预览。",
        },
        ImportErrNothingSelected => "import.err_nothing_selected" {
            en: "Select at least one host to import.",
            zh_cn: "请至少选择一台主机进行导入。",
        },
        ImportErrRegistryWindowsOnly => "import.err_registry_windows_only" {
            en: "PuTTY registry import is Windows-only. Import a .reg file instead.",
            zh_cn: "读取 PuTTY 注册表仅支持 Windows，请改用 .reg 文件。",
        },

        // Auth & Host Key & Hardware Key Touch modals
        HostkeyTitleMismatch => "hostkey.title_mismatch" {
            en: "Host Key Has Changed",
            zh_cn: "主机密钥已变更",
        },
        HostkeyTitleUnknown => "hostkey.title_unknown" {
            en: "Verify Unknown SSH Host",
            zh_cn: "验证未知 SSH 主机",
        },
        HostkeyDescMismatch => "hostkey.desc_mismatch" (fn hostkey_desc_mismatch(host)) {
            en: "Host key for '{host}' does not match known_hosts.",
            zh_cn: "'{host}' 的主机密钥与 known_hosts 不一致。",
        },
        HostkeyDescUnknown => "hostkey.desc_unknown" (fn hostkey_desc_unknown(host)) {
            en: "Unknown host key for '{host}'.",
            zh_cn: "首次连接 '{host}'，主机密钥未知。",
        },
        HostkeyMitmTitle => "hostkey.mitm_title" {
            en: "Host Key Changed",
            zh_cn: "主机密钥已变更",
        },
        HostkeyMitmDesc => "hostkey.mitm_desc" {
            en: "Verify the fingerprint before trusting this host.",
            zh_cn: "信任前请核对服务器指纹。",
        },
        HostkeyLabelHost => "hostkey.label_host" {
            en: "Host",
            zh_cn: "主机",
        },
        HostkeyExpectedFp => "hostkey.expected_fp" {
            en: "Expected (known_hosts)",
            zh_cn: "期望指纹 (known_hosts)",
        },
        HostkeyReceivedFp => "hostkey.received_fp" {
            en: "Received SHA-256 Fingerprint",
            zh_cn: "收到的 SHA-256 指纹",
        },
        HostkeyFp => "hostkey.fp" {
            en: "SHA-256 Fingerprint",
            zh_cn: "SHA-256 指纹",
        },
        HostkeyCopy => "hostkey.copy" {
            en: "Copy",
            zh_cn: "复制",
        },
        HostkeyRejectDisconnect => "hostkey.reject_disconnect" {
            en: "Reject & Disconnect",
            zh_cn: "拒绝并断开",
        },
        HostkeyReject => "hostkey.reject" {
            en: "Reject",
            zh_cn: "拒绝",
        },
        HostkeyAcceptOnce => "hostkey.accept_once" {
            en: "Accept Once",
            zh_cn: "仅信任一次",
        },
        HostkeyTrustSave => "hostkey.trust_save" {
            en: "Trust & Save",
            zh_cn: "信任并保存",
        },
        AuthTitlePassword => "auth.title_password" {
            en: "SSH Password",
            zh_cn: "SSH 密码认证",
        },
        AuthSubtitlePassword => "auth.subtitle_password" (fn auth_subtitle_password(target)) {
            en: "Enter password for {target}",
            zh_cn: "请输入 {target} 的登录密码",
        },
        AuthPlaceholderPassword => "auth.placeholder_password" {
            en: "Enter password…",
            zh_cn: "输入密码…",
        },
        AuthTitlePassphrase => "auth.title_passphrase" {
            en: "Unlock Private Key",
            zh_cn: "解锁私钥",
        },
        AuthSubtitlePassphrase => "auth.subtitle_passphrase" (fn auth_subtitle_passphrase(path)) {
            en: "Passphrase for {path}",
            zh_cn: "输入 {path} 的私钥口令",
        },
        AuthPlaceholderPassphrase => "auth.placeholder_passphrase" {
            en: "Enter key passphrase…",
            zh_cn: "输入私钥口令…",
        },
        AuthTitleKbi => "auth.title_kbi" {
            en: "SSH Verification",
            zh_cn: "SSH 交互式验证",
        },
        AuthSubtitleKbi => "auth.subtitle_kbi" (fn auth_subtitle_kbi(target)) {
            en: "Challenge from {target}",
            zh_cn: "来自 {target} 的身份验证挑战",
        },
        AuthPlaceholderKbi => "auth.placeholder_kbi" {
            en: "Enter response…",
            zh_cn: "输入验证响应…",
        },
        AuthSaveInVault => "auth.save_in_vault" (fn auth_save_in_vault(vault)) {
            en: "Save in {vault}",
            zh_cn: "保存到 {vault}",
        },
        AuthAuthenticate => "auth.authenticate" {
            en: "Authenticate",
            zh_cn: "验证登录",
        },
        Fido2Title => "fido2.title" {
            en: "Touch Security Key",
            zh_cn: "请轻触安全密钥",
        },
        Fido2Subtitle => "fido2.subtitle" (fn fido2_subtitle(host)) {
            en: "Confirm on your security key for {host}",
            zh_cn: "请在安全密钥上确认以登录 {host}",
        },
        Fido2Waiting => "fido2.waiting" {
            en: "Waiting for touch or PIN…",
            zh_cn: "等待轻触或 PIN 确认…",
        },
        Fido2KeyType => "fido2.key_type" {
            en: "Key Type",
            zh_cn: "密钥类型",
        },
        Fido2Application => "fido2.application" {
            en: "Application",
            zh_cn: "应用标识",
        },
        Fido2Fingerprint => "fido2.fingerprint" {
            en: "Fingerprint",
            zh_cn: "指纹",
        },

        // Status bar & reconnect notices
        StatusReconnect => "status.reconnect" {
            en: "Reconnect",
            zh_cn: "重连",
        },
        StatusReconnectNow => "status.reconnect_now" {
            en: "Now",
            zh_cn: "立即重连",
        },
        StatusCancel => "status.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        StatusReconnectingAttempt => "status.reconnecting_attempt" (fn status_reconnecting_attempt(attempt)) {
            en: "Reconnecting ({attempt})…",
            zh_cn: "正在重连 ({attempt})…",
        },
        StatusReconnected => "status.reconnected" {
            en: "Reconnected",
            zh_cn: "已重连",
        },
        StatusReconnectCancelled => "status.reconnect_cancelled" {
            en: "Reconnect cancelled",
            zh_cn: "已取消重连",
        },
        StatusReconnectFailed => "status.reconnect_failed" {
            en: "Reconnect failed",
            zh_cn: "重连失败",
        },
        WarningAgentForwardDenied => "warning.agent_forward_denied" (fn warning_agent_forward_denied(host)) {
            en: "SSH server denied agent forwarding for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的代理转发请求",
        },
        WarningX11ForwardDenied => "warning.x11_forward_denied" (fn warning_x11_forward_denied(host)) {
            en: "SSH server denied X11 forwarding for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的 X11 转发请求",
        },
        WarningEnvRejected => "warning.env_rejected" (fn warning_env_rejected(host, vars)) {
            en: "SSH server rejected environment variables on {host}: {vars}",
            zh_cn: "SSH 服务器拒绝了 {host} 上的环境变量：{vars}",
        },
        WarningPtyDenied => "warning.pty_denied" (fn warning_pty_denied(host)) {
            en: "SSH server denied PTY allocation for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的 PTY 分配请求",
        },
        WarningCredSaveFailed => "warning.cred_save_failed" (fn warning_cred_save_failed(backend, detail)) {
            en: "Could not save SSH credential to {backend}: {detail}",
            zh_cn: "无法将 SSH 凭据保存到 {backend}：{detail}",
        },
        WarningRemoteShellIntegFailed => "warning.remote_shell_integ_failed" (fn warning_remote_shell_integ_failed(host, detail)) {
            en: "Remote shell integration install failed on {host}: {detail}",
            zh_cn: "在 {host} 上安装远程 Shell 集成失败：{detail}",
        },
    }
}

define_catalog! {
    /// Typed command-palette translation keys owned by `"pawsh.ssh"` (`cmd.*`).
    pub catalog SshCmdKey (namespace = "cmd") {
        CategorySsh => "category.ssh" {
            en: "SSH",
            zh_cn: "SSH",
        },
        ToggleSidebarTitle => "ssh.toggle_sidebar.title" {
            en: "Toggle SSH Sidebar",
            zh_cn: "切换 SSH 侧边栏",
        },
        ToggleSidebarDesc => "ssh.toggle_sidebar.desc" {
            en: "Show or hide the SSH & Sessions sidebar",
            zh_cn: "显示或隐藏 SSH 与会话侧边栏",
        },
        NewHostTitle => "ssh.new_host.title" {
            en: "Add New SSH Host",
            zh_cn: "新建 SSH 主机",
        },
        NewHostDesc => "ssh.new_host.desc" {
            en: "Create a new saved SSH host profile",
            zh_cn: "创建新的 SSH 主机配置",
        },
        ReconnectTitle => "ssh.reconnect.title" {
            en: "Reconnect SSH Session",
            zh_cn: "重连 SSH 会话",
        },
        ReconnectDesc => "ssh.reconnect.desc" {
            en: "Reconnect the active disconnected or failed SSH session",
            zh_cn: "重新连接当前已断开或失败的 SSH 会话",
        },
        SyncConfigTitle => "ssh.sync_config.title" {
            en: "Sync ~/.ssh/config",
            zh_cn: "同步 ~/.ssh/config",
        },
        SyncConfigDesc => "ssh.sync_config.desc" {
            en: "Sync saved SSH hosts with ~/.ssh/config",
            zh_cn: "双向同步已保存的 SSH 主机与 ~/.ssh/config",
        },
        KeyManagerTitle => "pawsh.ssh.key_manager.title" {
            en: "SSH Key Manager",
            zh_cn: "SSH 密钥管理器",
        },
        KeyManagerDesc => "pawsh.ssh.key_manager.desc" {
            en: "Browse, generate, and deploy SSH keys",
            zh_cn: "浏览、生成与部署 SSH 密钥",
        },
        ImportHostsTitle => "pawsh.ssh.import_hosts.title" {
            en: "Import SSH Hosts",
            zh_cn: "导入 SSH 主机",
        },
        ImportHostsDesc => "pawsh.ssh.import_hosts.desc" {
            en: "Import SSH hosts from other clients",
            zh_cn: "从其他 SSH 客户端导入主机配置",
        },
    }
}

/// Legacy alias for the English `ssh` translation bundle.
pub const BUNDLE_EN: TranslationBundle = SshKey::BUNDLE_EN;
/// Legacy alias for the Simplified Chinese `ssh` translation bundle.
pub const BUNDLE_ZH_CN: TranslationBundle = SshKey::BUNDLE_ZH_CN;
/// Legacy alias for the English `cmd` translation bundle.
pub const CMD_BUNDLE_EN: TranslationBundle = SshCmdKey::BUNDLE_EN;
/// Legacy alias for the Simplified Chinese `cmd` translation bundle.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SshCmdKey::BUNDLE_ZH_CN;

/// All translation bundles contributed by `"pawsh.ssh"`.
pub const BUNDLES: &[TranslationBundle] = &[
    SshKey::BUNDLE_EN,
    SshKey::BUNDLE_ZH_CN,
    SshCmdKey::BUNDLE_EN,
    SshCmdKey::BUNDLE_ZH_CN,
];

/// Resolves a typed [`SshKey`] outside of a GPUI render pass (e.g. validation errors, background
/// banners) using the active global locale with compile-time static fallback.
#[inline]
pub fn localize(key: SshKey) -> String {
    pawsh_core::global_i18n().snapshot().msg(key).into_owned()
}

/// Formats a typed [`SshKey`] message outside of a GPUI render pass with locale-aware CLDR
/// pluralization and compile-time static fallback.
#[inline]
pub fn localize_fmt<const N: usize>(msg: FormattedMessage<'_, SshKey, N>) -> String {
    pawsh_core::global_i18n().snapshot().fmt(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale, assert_catalog_valid};

    #[test]
    fn en_and_zh_cn_translation_bundles_have_exact_key_parity() {
        assert_catalog_valid!(SshKey);
        assert_catalog_valid!(SshCmdKey);
    }

    #[test]
    fn cldr_plurals_format_singular_and_plural_cleanly() {
        let reg = I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::from(crate::PLUGIN_ID), BUNDLES);

        let snap_en = reg.snapshot();
        assert_eq!(
            snap_en.fmt(SshKey::sync_counts(1usize, 1usize, 2usize)),
            "1 file watched · 1 synced host · 2 imported"
        );
        assert_eq!(
            snap_en.fmt(SshKey::sync_counts(3usize, 0usize, 5usize)),
            "3 files watched · 0 synced hosts · 5 imported"
        );
        assert_eq!(
            snap_en.fmt(SshKey::paste_stats(1usize, 1usize)),
            "1 line · 1 char"
        );
        assert_eq!(
            snap_en.fmt(SshKey::paste_stats(12usize, 340usize)),
            "12 lines · 340 chars"
        );
        assert_eq!(
            snap_en.fmt(SshKey::summary_counts(1usize, 1usize, 1usize, 0usize)),
            "1 host · 1 selected · 1 duplicate · 0 skipped"
        );
        assert_eq!(
            snap_en.fmt(SshKey::summary_counts(4usize, 3usize, 2usize, 1usize)),
            "4 hosts · 3 selected · 2 duplicates · 1 skipped"
        );
        assert_eq!(snap_en.fmt(SshKey::merge_btn(1usize)), "Import 1 Host");
        assert_eq!(snap_en.fmt(SshKey::merge_btn(5usize)), "Import 5 Hosts");

        reg.set_locale(Locale::ZhCn);
        let snap_zh = reg.snapshot();
        assert_eq!(
            snap_zh.fmt(SshKey::sync_counts(2usize, 3usize, 1usize)),
            "已监控 2 个文件 · 3 个已同步主机 · 1 个仅导入"
        );
        assert_eq!(snap_zh.fmt(SshKey::merge_btn(3usize)), "导入 3 台主机");
    }
}
