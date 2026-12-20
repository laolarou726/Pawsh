//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.ssh`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "ssh",
    Locale::En,
    &[
        // Settings tab
        ("settings.tab_label", "SSH"),
        ("settings.sec_vault", "SYSTEM CREDENTIAL MANAGER"),
        ("settings.sec_policy", "CREDENTIAL STORAGE POLICY"),
        ("settings.sec_agents", "SSH AGENTS & HARDWARE KEYS"),
        ("settings.sec_reconnect", "SEAMLESS RECONNECT"),
        ("settings.badge_unavailable", "Unavailable"),
        ("settings.badge_active", "Active"),
        ("settings.badge_dpapi_only", "DPAPI Only"),
        ("settings.badge_available", "Available"),
        (
            "settings.use_system_store_title",
            "Use System Credential Manager",
        ),
        (
            "settings.use_system_store_desc",
            "Encrypt and store SSH passwords, passphrases, and proxy credentials in your OS vault.",
        ),
        (
            "settings.save_by_default_title",
            "Save Credentials by Default",
        ),
        (
            "settings.save_by_default_desc",
            "Pre-check \"Save in OS vault\" on interactive SSH password and key passphrase prompts.",
        ),
        ("settings.verify_windows_title", "Require Windows Hello"),
        (
            "settings.verify_windows_desc",
            "Prompt for Windows Hello biometrics or PIN before unlocking saved SSH credentials. Falls back to DPAPI if not configured.",
        ),
        ("settings.verify_other_title", "System Verification"),
        (
            "settings.verify_other_desc",
            "Honor OS keychain or Secret Service unlock prompts before releasing saved SSH credentials.",
        ),
        (
            "settings.security_note",
            "Only non-secret host metadata (hostname, port, username, proxy host, environment tags) is written to config.toml. Passwords, key passphrases, and proxy passwords are encrypted exclusively by your OS credential manager and zeroized in memory after use.",
        ),
        ("settings.agents_heading", "Discovered SSH Agents"),
        (
            "settings.agents_empty",
            "No system or 1Password SSH agents detected on this machine.",
        ),
        (
            "settings.agents_hint",
            "Supports OpenSSH Agent, 1Password SSH Agent, PuTTY Pageant, and FIDO2/YubiKey hardware keys (sk-ssh-ed25519 / sk-ecdsa-sha2-nistp256).",
        ),
        (
            "settings.reconnect_enable_title",
            "Enable Seamless Reconnect",
        ),
        (
            "settings.reconnect_enable_desc",
            "Silently reconnect dropped SSH sessions in-place while preserving terminal scrollback and session ID.",
        ),
        ("settings.reconnect_wake_title", "Reconnect on System Wake"),
        (
            "settings.reconnect_wake_desc",
            "Fast-probe active SSH links after sleep or hibernation and restore dead connections automatically.",
        ),
        (
            "settings.reconnect_net_title",
            "Reconnect on Network Change",
        ),
        (
            "settings.reconnect_net_desc",
            "Probe and restore SSH connections automatically when Wi-Fi, VPN, or network interfaces change.",
        ),
        (
            "settings.reconnect_attempts_title",
            "Max Reconnect Attempts",
        ),
        (
            "settings.reconnect_attempts_desc",
            "Number of automatic retry attempts before stopping (Unlimited keeps retrying until cancelled).",
        ),
        ("settings.reconnect_unlimited", "Unlimited"),
        ("settings.sec_sync", "OPENSSH HOSTS TWO-WAY SYNC"),
        ("settings.sync_enable_title", "Enable Two-Way Sync"),
        (
            "settings.sync_enable_desc",
            "Write Pawsh edits and deletions back to ~/.ssh/config (and Include files), and pull external edits automatically.",
        ),
        ("settings.sync_watch_title", "Watch for External Changes"),
        (
            "settings.sync_watch_desc",
            "Poll ~/.ssh/config and Include directories for edits, new hosts, or deletions made outside Pawsh.",
        ),
        (
            "settings.sync_new_hosts_title",
            "Sync New Hosts Automatically",
        ),
        (
            "settings.sync_new_hosts_desc",
            "Pre-enable the \"Sync with ~/.ssh/config\" toggle when adding a new SSH host.",
        ),
        ("settings.sync_now", "Sync Now"),
        ("settings.sync_push_all", "Push All Saved"),
        ("settings.sync_status_disabled", "Read-Only"),
        ("settings.sync_status_error", "Sync Error"),
        (
            "settings.sync_counts",
            "{files} file(s) watched · {synced} synced host(s) · {imported} imported",
        ),
        // Sidebar
        ("sidebar.filter_placeholder", "Filter hosts…"),
        ("sidebar.active_sessions", "Active Sessions"),
        ("sidebar.saved_hosts", "Saved Hosts"),
        ("sidebar.ssh_config", "~/.ssh/config"),
        ("sidebar.sync_badge", "2-way"),
        ("sidebar.synced_chip", ".ssh"),
        ("sidebar.sync_error_prefix", "SSH config sync: {error}"),
        ("sidebar.empty_title", "No SSH hosts yet"),
        (
            "sidebar.empty_subtitle",
            "~/.ssh/config hosts appear automatically.",
        ),
        ("sidebar.add_host", "Add SSH Host"),
        ("sidebar.no_matches", "No matches for \"{query}\""),
        ("sidebar.connect_to", "Connect to {target}"),
        ("sidebar.quick_sftp", "SFTP"),
        ("sidebar.quick_tunnels", "Tunnels"),
        // Host Editor modal
        ("editor.title_new", "New SSH Host"),
        ("editor.title_edit", "Edit SSH Host"),
        ("editor.field_name", "Profile Name"),
        (
            "editor.placeholder_name",
            "e.g. prod-api-01 (defaults to user@host)",
        ),
        ("editor.field_hostname", "Hostname / IP *"),
        (
            "editor.placeholder_hostname",
            "10.0.1.42 or host.example.com",
        ),
        ("editor.field_port", "Port"),
        ("editor.field_username", "Username *"),
        ("editor.field_group", "Group"),
        ("editor.placeholder_group", "Production"),
        ("editor.section_auth", "Authentication"),
        ("editor.auth_private_key", "Private Key"),
        ("editor.auth_agent", "SSH Agent"),
        ("editor.auth_password", "Password"),
        ("editor.auth_hardware_key", "FIDO2 Key"),
        ("editor.field_identity_file", "Identity File"),
        ("editor.field_key_passphrase", "Key Passphrase (optional)"),
        (
            "editor.placeholder_replace_passphrase",
            "Enter new passphrase to replace…",
        ),
        (
            "editor.placeholder_passphrase",
            "Leave blank if unencrypted or prompt on connect",
        ),
        (
            "editor.hint_passphrase",
            "Encrypted by {vault}. Leave blank for unencrypted keys or prompt on connect.",
        ),
        (
            "editor.clear_passphrase_banner",
            "Saved passphrase will be removed on Save",
        ),
        (
            "editor.agent_info",
            "Uses your configured SSH agent (OpenSSH Agent / 1Password / Pageant / SSH_AUTH_SOCK).",
        ),
        ("editor.field_password", "Password (optional)"),
        (
            "editor.placeholder_replace_password",
            "Enter new password to replace…",
        ),
        (
            "editor.placeholder_password",
            "Enter password to encrypt in OS vault…",
        ),
        (
            "editor.hint_password",
            "Encrypted by {vault}. Never written to config.toml.",
        ),
        (
            "editor.clear_password_banner",
            "Saved password will be removed on Save",
        ),
        ("editor.field_sk_path", "FIDO2 Key Handle File (optional)"),
        (
            "editor.placeholder_sk_path",
            "~/.ssh/id_ed25519_sk (leave blank for resident/agent key)",
        ),
        (
            "editor.sk_resident_toggle",
            "Resident Key (discoverable on YubiKey/FIDO2)",
        ),
        (
            "editor.sk_info",
            "Supports sk-ssh-ed25519 and sk-ecdsa-sha2-nistp256 via SSH Agent or native FIDO2 (Windows WebAuthn / ssh-sk-helper).",
        ),
        ("editor.section_agent", "SSH Agent Preference"),
        ("editor.agent_auto", "Auto"),
        ("editor.agent_system", "System"),
        ("editor.agent_1password", "1Password"),
        ("editor.agent_custom", "Custom"),
        ("editor.agent_disabled", "Disabled"),
        (
            "editor.field_custom_agent",
            "Custom Agent Path (IdentityAgent)",
        ),
        (
            "editor.placeholder_custom_agent",
            "~/.1password/agent.sock or \\\\.\\pipe\\openssh-ssh-agent",
        ),
        ("editor.section_routing", "Jump Host & Proxy Routing"),
        (
            "editor.field_jump_host",
            "ProxyJump (multi-hop comma-separated)",
        ),
        (
            "editor.placeholder_jump_host",
            "bastion1,user@bastion2:2222",
        ),
        ("editor.field_startup_cmd", "Startup Command (optional)"),
        ("editor.placeholder_startup_cmd", "tmux attach || tmux"),
        ("editor.proxy_none", "Direct"),
        ("editor.proxy_http", "HTTP CONNECT"),
        ("editor.proxy_socks5", "SOCKS5"),
        ("editor.field_proxy_host", "Proxy Host"),
        ("editor.placeholder_proxy_host", "proxy.corp.internal"),
        ("editor.field_proxy_port", "Proxy Port"),
        ("editor.field_proxy_user", "Proxy User (optional)"),
        ("editor.field_proxy_password", "Proxy Password (optional)"),
        (
            "editor.placeholder_replace_proxy_pw",
            "Enter new proxy password to replace…",
        ),
        (
            "editor.placeholder_proxy_pw",
            "Stored encrypted in OS vault",
        ),
        (
            "editor.clear_proxy_pw_banner",
            "Saved proxy password will be removed on Save",
        ),
        ("editor.section_environment", "Environment Isolation Tag"),
        ("editor.env_none", "None"),
        ("editor.env_prod", "Prod"),
        ("editor.env_staging", "Staging"),
        ("editor.env_dev", "Dev"),
        ("editor.env_testing", "Test"),
        ("editor.env_sandbox", "Sandbox"),
        ("editor.env_custom", "Custom"),
        ("editor.field_env_label", "Custom Env Label"),
        ("editor.placeholder_env_label", "e.g. DR-SITE"),
        ("editor.field_env_color", "Top Bar / Border Color (#HEX)"),
        ("editor.placeholder_env_color", "#E5484D"),
        ("editor.field_env_watermark", "Watermark Text (optional)"),
        ("editor.placeholder_env_watermark", "PRODUCTION"),
        ("editor.label_tag", "Tag"),
        ("editor.favorite", "Favorite"),
        ("editor.sync_ssh_config_title", "Sync with ~/.ssh/config"),
        (
            "editor.sync_ssh_config_desc",
            "Write Host '{alias}' to {file} and reconcile external edits automatically.",
        ),
        ("editor.saved_in_vault", "Saved in {vault}"),
        ("editor.clear", "Clear"),
        ("editor.undo", "Undo"),
        ("editor.delete", "Delete"),
        ("editor.footer_hint", "Tab next field · ↵ Save"),
        ("editor.cancel", "Cancel"),
        ("editor.save_host", "Save Host"),
        ("editor.save_changes", "Save Changes"),
        // Auth & Host Key & Hardware Key Touch modals
        ("hostkey.title_mismatch", "Host Key Has Changed"),
        ("hostkey.title_unknown", "Verify Unknown SSH Host"),
        (
            "hostkey.desc_mismatch",
            "The server key presented by '{host}' does not match known_hosts.",
        ),
        (
            "hostkey.desc_unknown",
            "The authenticity of host '{host}' cannot be established.",
        ),
        (
            "hostkey.mitm_title",
            "Possible Man-in-the-Middle Attack or Server Reprovisioning",
        ),
        (
            "hostkey.mitm_desc",
            "Verify the fingerprint out-of-band before trusting a changed host key.",
        ),
        ("hostkey.label_host", "Host"),
        ("hostkey.expected_fp", "Expected (known_hosts)"),
        ("hostkey.received_fp", "Received SHA-256 Fingerprint"),
        ("hostkey.fp", "SHA-256 Fingerprint"),
        ("hostkey.copy", "Copy"),
        ("hostkey.reject_disconnect", "Reject & Disconnect"),
        ("hostkey.reject", "Reject"),
        ("hostkey.accept_once", "Accept Once"),
        ("hostkey.trust_save", "Trust & Save"),
        ("auth.title_password", "SSH Password"),
        ("auth.subtitle_password", "Enter password for {target}"),
        ("auth.placeholder_password", "Enter password…"),
        ("auth.title_passphrase", "Unlock Private Key"),
        ("auth.subtitle_passphrase", "Passphrase for {path}"),
        ("auth.placeholder_passphrase", "Enter key passphrase…"),
        ("auth.title_kbi", "SSH Verification"),
        ("auth.subtitle_kbi", "Challenge from {target}"),
        ("auth.placeholder_kbi", "Enter response…"),
        ("auth.save_in_vault", "Save in {vault}"),
        ("auth.authenticate", "Authenticate"),
        ("fido2.title", "Touch Security Key"),
        (
            "fido2.subtitle",
            "Confirm physical presence on your YubiKey / FIDO2 key to authenticate with {host}",
        ),
        ("fido2.waiting", "Waiting for touch or PIN confirmation…"),
        ("fido2.key_type", "Key Type"),
        ("fido2.application", "Application"),
        ("fido2.fingerprint", "Fingerprint"),
        // Status bar & reconnect notices
        ("status.reconnect", "Reconnect"),
        ("status.reconnect_now", "Now"),
        ("status.cancel", "Cancel"),
        ("status.reconnecting_attempt", "Reconnecting ({attempt})…"),
        ("status.reconnected", "Reconnected"),
        ("status.reconnect_cancelled", "Reconnect cancelled"),
        ("status.reconnect_failed", "Reconnect failed"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "ssh",
    Locale::ZhCn,
    &[
        // Settings tab
        ("settings.tab_label", "SSH"),
        ("settings.sec_vault", "系统凭据管理器"),
        ("settings.sec_policy", "凭据存储策略"),
        ("settings.sec_agents", "SSH 代理与硬件安全密钥"),
        ("settings.sec_reconnect", "无感自动重连"),
        ("settings.badge_unavailable", "不可用"),
        ("settings.badge_active", "已启用"),
        ("settings.badge_dpapi_only", "仅 DPAPI"),
        ("settings.badge_available", "可用"),
        ("settings.use_system_store_title", "使用系统凭据管理器"),
        (
            "settings.use_system_store_desc",
            "通过操作系统安全凭据库加密存储 SSH 密码、私钥口令和代理凭据。",
        ),
        ("settings.save_by_default_title", "默认勾选保存凭据"),
        (
            "settings.save_by_default_desc",
            "在交互式 SSH 密码和私钥口令弹窗中默认勾选“保存到系统凭据库”。",
        ),
        ("settings.verify_windows_title", "需要 Windows Hello 验证"),
        (
            "settings.verify_windows_desc",
            "解锁已保存的 SSH 凭据前提示 Windows Hello 生物识别或 PIN；若未配置则自动回退至 DPAPI。",
        ),
        ("settings.verify_other_title", "系统身份验证"),
        (
            "settings.verify_other_desc",
            "释放已保存的 SSH 凭据前遵循系统钥匙串或 Secret Service 解锁提示。",
        ),
        (
            "settings.security_note",
            "仅非敏感主机元数据（主机名、端口、用户名、代理地址、环境标签）写入 config.toml。所有密码、私钥口令和代理密码仅由操作系统凭据库加密存储，并在使用后立即从内存清零。",
        ),
        ("settings.agents_heading", "已发现的 SSH 代理"),
        (
            "settings.agents_empty",
            "当前系统未检测到系统 SSH 代理或 1Password SSH 代理。",
        ),
        (
            "settings.agents_hint",
            "支持 OpenSSH Agent、1Password SSH Agent、PuTTY Pageant 及 FIDO2/YubiKey 硬件密钥 (sk-ssh-ed25519 / sk-ecdsa-sha2-nistp256)。",
        ),
        ("settings.reconnect_enable_title", "启用无感自动重连"),
        (
            "settings.reconnect_enable_desc",
            "SSH 连接意外断开后在原地静默重连，保留终端历史输出和会话上下文。",
        ),
        ("settings.reconnect_wake_title", "系统唤醒后自动重连"),
        (
            "settings.reconnect_wake_desc",
            "电脑休眠或睡眠唤醒后立即探测 SSH 链路活性并自动恢复断开的会话。",
        ),
        ("settings.reconnect_net_title", "网络切换后自动重连"),
        (
            "settings.reconnect_net_desc",
            "Wi-Fi、VPN 或网络接口变更时自动探测并恢复 SSH 连接。",
        ),
        ("settings.reconnect_attempts_title", "最大重连次数"),
        (
            "settings.reconnect_attempts_desc",
            "自动重试的最大次数（“无限”表示持续重试直到手动取消）。",
        ),
        ("settings.reconnect_unlimited", "无限"),
        ("settings.sec_sync", "OPENSSH 主机文件双向同步"),
        ("settings.sync_enable_title", "启用双向同步"),
        (
            "settings.sync_enable_desc",
            "将 Pawsh 中的新增、编辑和删除写回 ~/.ssh/config（及 Include 文件），并自动拉取外部修改。",
        ),
        ("settings.sync_watch_title", "监控外部文件变更"),
        (
            "settings.sync_watch_desc",
            "定时检测 ~/.ssh/config 及 Include 目录中的编辑、新增和删除操作。",
        ),
        ("settings.sync_new_hosts_title", "新建主机默认同步"),
        (
            "settings.sync_new_hosts_desc",
            "新建 SSH 主机时默认开启“同步到 ~/.ssh/config”选项。",
        ),
        ("settings.sync_now", "立即同步"),
        ("settings.sync_push_all", "推送全部已保存"),
        ("settings.sync_status_disabled", "仅只读"),
        ("settings.sync_status_error", "同步错误"),
        (
            "settings.sync_counts",
            "已监控 {files} 个文件 · {synced} 个已同步主机 · {imported} 个仅导入",
        ),
        // Sidebar
        ("sidebar.filter_placeholder", "筛选主机…"),
        ("sidebar.active_sessions", "活动会话"),
        ("sidebar.saved_hosts", "已保存主机"),
        ("sidebar.ssh_config", "~/.ssh/config"),
        ("sidebar.sync_badge", "双向"),
        ("sidebar.synced_chip", ".ssh"),
        ("sidebar.sync_error_prefix", "SSH 配置同步：{error}"),
        ("sidebar.empty_title", "暂无 SSH 主机"),
        (
            "sidebar.empty_subtitle",
            "~/.ssh/config 中的主机将自动导入显示。",
        ),
        ("sidebar.add_host", "添加 SSH 主机"),
        ("sidebar.no_matches", "未找到与 \"{query}\" 匹配的主机"),
        ("sidebar.connect_to", "连接到 {target}"),
        ("sidebar.quick_sftp", "SFTP"),
        ("sidebar.quick_tunnels", "隧道"),
        // Host Editor modal
        ("editor.title_new", "新建 SSH 主机"),
        ("editor.title_edit", "编辑 SSH 主机"),
        ("editor.field_name", "配置名称"),
        (
            "editor.placeholder_name",
            "例如 prod-api-01（留空则默认 user@host）",
        ),
        ("editor.field_hostname", "主机名 / IP *"),
        (
            "editor.placeholder_hostname",
            "10.0.1.42 或 host.example.com",
        ),
        ("editor.field_port", "端口"),
        ("editor.field_username", "用户名 *"),
        ("editor.field_group", "分组"),
        ("editor.placeholder_group", "生产环境"),
        ("editor.section_auth", "身份认证"),
        ("editor.auth_private_key", "私钥"),
        ("editor.auth_agent", "SSH 代理"),
        ("editor.auth_password", "密码"),
        ("editor.auth_hardware_key", "FIDO2 密钥"),
        ("editor.field_identity_file", "私钥文件路径"),
        ("editor.field_key_passphrase", "私钥口令（可选）"),
        ("editor.placeholder_replace_passphrase", "输入新口令以替换…"),
        (
            "editor.placeholder_passphrase",
            "无加密私钥或连接时再输入可留空",
        ),
        (
            "editor.hint_passphrase",
            "由 {vault} 加密保护。无密码私钥或连接时输入可留空。",
        ),
        (
            "editor.clear_passphrase_banner",
            "保存后将移除已保存的私钥口令",
        ),
        (
            "editor.agent_info",
            "使用已配置的 SSH 代理（OpenSSH Agent / 1Password / Pageant / SSH_AUTH_SOCK）。",
        ),
        ("editor.field_password", "密码（可选）"),
        ("editor.placeholder_replace_password", "输入新密码以替换…"),
        (
            "editor.placeholder_password",
            "输入密码以加密存入系统凭据库…",
        ),
        (
            "editor.hint_password",
            "由 {vault} 加密保护，绝不写入 config.toml。",
        ),
        ("editor.clear_password_banner", "保存后将移除已保存的密码"),
        ("editor.field_sk_path", "FIDO2 密钥句柄文件（可选）"),
        (
            "editor.placeholder_sk_path",
            "~/.ssh/id_ed25519_sk（常驻/代理密钥可留空）",
        ),
        (
            "editor.sk_resident_toggle",
            "常驻密钥（YubiKey/FIDO2 可发现凭据）",
        ),
        (
            "editor.sk_info",
            "支持通过 SSH 代理或原生 FIDO2（Windows WebAuthn / ssh-sk-helper）使用 sk-ssh-ed25519 与 sk-ecdsa-sha2-nistp256。",
        ),
        ("editor.section_agent", "SSH 代理偏好"),
        ("editor.agent_auto", "自动"),
        ("editor.agent_system", "系统"),
        ("editor.agent_1password", "1Password"),
        ("editor.agent_custom", "自定义"),
        ("editor.agent_disabled", "禁用"),
        (
            "editor.field_custom_agent",
            "自定义代理路径 (IdentityAgent)",
        ),
        (
            "editor.placeholder_custom_agent",
            "~/.1password/agent.sock 或 \\\\.\\pipe\\openssh-ssh-agent",
        ),
        ("editor.section_routing", "跳板机与代理路由"),
        (
            "editor.field_jump_host",
            "跳板机链路 ProxyJump（多跳逗号分隔）",
        ),
        (
            "editor.placeholder_jump_host",
            "bastion1,user@bastion2:2222",
        ),
        ("editor.field_startup_cmd", "启动命令（可选）"),
        ("editor.placeholder_startup_cmd", "tmux attach || tmux"),
        ("editor.proxy_none", "直连"),
        ("editor.proxy_http", "HTTP CONNECT"),
        ("editor.proxy_socks5", "SOCKS5"),
        ("editor.field_proxy_host", "代理主机"),
        ("editor.placeholder_proxy_host", "proxy.corp.internal"),
        ("editor.field_proxy_port", "代理端口"),
        ("editor.field_proxy_user", "代理用户名（可选）"),
        ("editor.field_proxy_password", "代理密码（可选）"),
        (
            "editor.placeholder_replace_proxy_pw",
            "输入新代理密码以替换…",
        ),
        ("editor.placeholder_proxy_pw", "加密存储在系统凭据库中"),
        (
            "editor.clear_proxy_pw_banner",
            "保存后将移除已保存的代理密码",
        ),
        ("editor.section_environment", "环境视觉隔离标签"),
        ("editor.env_none", "无"),
        ("editor.env_prod", "生产"),
        ("editor.env_staging", "预发布"),
        ("editor.env_dev", "开发"),
        ("editor.env_testing", "测试"),
        ("editor.env_sandbox", "沙箱"),
        ("editor.env_custom", "自定义"),
        ("editor.field_env_label", "自定义环境标签"),
        ("editor.placeholder_env_label", "例如 DR-SITE"),
        ("editor.field_env_color", "顶栏 / 边框颜色 (#HEX)"),
        ("editor.placeholder_env_color", "#E5484D"),
        ("editor.field_env_watermark", "水印文本（可选）"),
        ("editor.placeholder_env_watermark", "PRODUCTION"),
        ("editor.label_tag", "颜色标签"),
        ("editor.favorite", "收藏"),
        ("editor.sync_ssh_config_title", "同步到 ~/.ssh/config"),
        (
            "editor.sync_ssh_config_desc",
            "将 Host '{alias}' 写入 {file} 并自动同步外部变更。",
        ),
        ("editor.saved_in_vault", "已保存于 {vault}"),
        ("editor.clear", "清除"),
        ("editor.undo", "撤销"),
        ("editor.delete", "删除"),
        ("editor.footer_hint", "Tab 切换字段 · ↵ 保存"),
        ("editor.cancel", "取消"),
        ("editor.save_host", "保存主机"),
        ("editor.save_changes", "保存修改"),
        // Auth & Host Key & Hardware Key Touch modals
        ("hostkey.title_mismatch", "主机密钥已变更"),
        ("hostkey.title_unknown", "验证未知 SSH 主机"),
        (
            "hostkey.desc_mismatch",
            "主机 '{host}' 提供的服务器密钥与 known_hosts 中记录的不一致。",
        ),
        ("hostkey.desc_unknown", "无法验证主机 '{host}' 的真实性。"),
        ("hostkey.mitm_title", "可能存在中间人攻击或服务器已重装"),
        (
            "hostkey.mitm_desc",
            "在信任变更后的主机密钥前，请通过可信渠道核对指纹。",
        ),
        ("hostkey.label_host", "主机"),
        ("hostkey.expected_fp", "期望指纹 (known_hosts)"),
        ("hostkey.received_fp", "收到的 SHA-256 指纹"),
        ("hostkey.fp", "SHA-256 指纹"),
        ("hostkey.copy", "复制"),
        ("hostkey.reject_disconnect", "拒绝并断开"),
        ("hostkey.reject", "拒绝"),
        ("hostkey.accept_once", "仅信任一次"),
        ("hostkey.trust_save", "信任并保存"),
        ("auth.title_password", "SSH 密码认证"),
        ("auth.subtitle_password", "请输入 {target} 的登录密码"),
        ("auth.placeholder_password", "输入密码…"),
        ("auth.title_passphrase", "解锁私钥"),
        ("auth.subtitle_passphrase", "输入 {path} 的私钥口令"),
        ("auth.placeholder_passphrase", "输入私钥口令…"),
        ("auth.title_kbi", "SSH 交互式验证"),
        ("auth.subtitle_kbi", "来自 {target} 的身份验证挑战"),
        ("auth.placeholder_kbi", "输入验证响应…"),
        ("auth.save_in_vault", "保存到 {vault}"),
        ("auth.authenticate", "验证登录"),
        ("fido2.title", "请轻触安全密钥"),
        (
            "fido2.subtitle",
            "请在 YubiKey / FIDO2 硬件安全密钥上确认操作以登录 {host}",
        ),
        ("fido2.waiting", "正在等待物理轻触或 PIN 确认…"),
        ("fido2.key_type", "密钥类型"),
        ("fido2.application", "应用标识"),
        ("fido2.fingerprint", "指纹"),
        // Status bar & reconnect notices
        ("status.reconnect", "重连"),
        ("status.reconnect_now", "立即重连"),
        ("status.cancel", "取消"),
        ("status.reconnecting_attempt", "正在重连 ({attempt})…"),
        ("status.reconnected", "已无感重连"),
        ("status.reconnect_cancelled", "已取消重连"),
        ("status.reconnect_failed", "重连失败"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.ssh", "SSH"),
        ("ssh.toggle_sidebar.title", "Toggle SSH Sidebar"),
        (
            "ssh.toggle_sidebar.desc",
            "Show or hide the SSH & Sessions sidebar",
        ),
        ("ssh.new_host.title", "Add New SSH Host"),
        ("ssh.new_host.desc", "Create a new saved SSH host profile"),
        ("ssh.reconnect.title", "Reconnect SSH Session"),
        (
            "ssh.reconnect.desc",
            "Reconnect the active disconnected or failed SSH session",
        ),
        ("ssh.sync_config.title", "Sync ~/.ssh/config"),
        (
            "ssh.sync_config.desc",
            "Reconcile saved SSH hosts and ~/.ssh/config now",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.ssh", "SSH"),
        ("ssh.toggle_sidebar.title", "切换 SSH 侧边栏"),
        ("ssh.toggle_sidebar.desc", "显示或隐藏 SSH 与会话侧边栏"),
        ("ssh.new_host.title", "新建 SSH 主机"),
        ("ssh.new_host.desc", "创建新的 SSH 主机配置"),
        ("ssh.reconnect.title", "重连 SSH 会话"),
        ("ssh.reconnect.desc", "重新连接当前已断开或失败的 SSH 会话"),
        ("ssh.sync_config.title", "同步 ~/.ssh/config"),
        (
            "ssh.sync_config.desc",
            "立即双向同步已保存的 SSH 主机与 ~/.ssh/config",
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
        assert_eq!(en_keys, zh_keys, "ssh EN/ZH bundle keys must match 1:1");
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "cmd EN/ZH bundle keys must match 1:1");
    }
}
