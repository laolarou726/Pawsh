//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `"pawsh.rdp"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"rdp"` namespace.
    pub catalog RdpKey (namespace = "rdp") {
        // --- Sidebar & Quick Connect ---
        SidebarSectionTitle => "sidebar.section_title" {
            en: "RDP",
            zh_cn: "RDP 远程桌面",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "RDP",
            zh_cn: "RDP",
        },
        MenuNewRdp => "menu.new_rdp" {
            en: "RDP",
            zh_cn: "RDP 远程桌面",
        },
        MenuNewRdpDesc => "menu.new_rdp_desc" {
            en: "Windows remote desktop session",
            zh_cn: "Windows 远程桌面会话",
        },
        QcBadgeRdp => "qc.badge_rdp" {
            en: "RDP",
            zh_cn: "RDP",
        },
        QcConnectRdp => "qc.connect_rdp" (fn qc_connect_rdp(endpoint)) {
            en: "RDP {endpoint}",
            zh_cn: "RDP {endpoint}",
        },

        // --- Connect / Profile Modal ---
        DialogTitle => "dialog.title" {
            en: "RDP Connection",
            zh_cn: "RDP 连接",
        },
        DialogTitleEdit => "dialog.title_edit" {
            en: "Edit RDP Connection",
            zh_cn: "编辑 RDP 连接",
        },
        DialogSecTarget => "dialog.sec_target" {
            en: "TARGET & CREDENTIALS",
            zh_cn: "目标主机与凭据",
        },
        DialogSecSecurity => "dialog.sec_security" {
            en: "SECURITY",
            zh_cn: "安全",
        },
        DialogSecDisplay => "dialog.sec_display" {
            en: "DISPLAY & SCALING",
            zh_cn: "显示与缩放",
        },
        DialogSecPerf => "dialog.sec_perf" {
            en: "PERFORMANCE",
            zh_cn: "性能",
        },
        DialogSecInput => "dialog.sec_input" {
            en: "INPUT & REDIRECTION",
            zh_cn: "输入与重定向",
        },
        DialogSecDrive => "dialog.sec_drive" {
            en: "DRIVE REDIRECTION",
            zh_cn: "本地文件夹映射",
        },
        DialogSecGateway => "dialog.sec_gateway" {
            en: "RD GATEWAY",
            zh_cn: "RD 网关",
        },
        DialogSecSaved => "dialog.sec_saved" {
            en: "SAVED RDP PROFILES",
            zh_cn: "已保存的 RDP 主机",
        },
        DialogNoSaved => "dialog.no_saved" {
            en: "No saved RDP profiles yet.",
            zh_cn: "暂无已保存的 RDP 主机配置。",
        },
        DialogFieldName => "dialog.field_name" {
            en: "Profile Name",
            zh_cn: "配置名称",
        },
        DialogPlaceholderName => "dialog.placeholder_name" {
            en: "Prod Windows Server",
            zh_cn: "例如：Windows 生产服务器",
        },
        DialogFieldViaSsh => "dialog.field_via_ssh" {
            en: "Via SSH Host",
            zh_cn: "通过 SSH 主机连接",
        },
        DialogViaSshDirect => "dialog.via_ssh_direct" {
            en: "Direct (None)",
            zh_cn: "直连（无隧道）",
        },
        DialogViaSshUnavailable => "dialog.via_ssh_unavailable" {
            en: "SSH plugin is disabled — enable SSH in Preferences → Plugins to tunnel RDP via an SSH host.",
            zh_cn: "SSH 插件未启用 — 请在 设置 → 插件 中启用 SSH 以通过 SSH 主机隧道连接 RDP。",
        },
        DialogViaSshNoHosts => "dialog.via_ssh_no_hosts" {
            en: "No saved SSH hosts yet — add one in the SSH sidebar.",
            zh_cn: "暂无已保存的 SSH 主机 — 请在 SSH 侧边栏中添加。",
        },
        DialogViaSshMissingHost => "dialog.via_ssh_missing_host" {
            en: "Selected SSH host is no longer saved.",
            zh_cn: "所选 SSH 主机已不存在。",
        },
        DialogViaSshClear => "dialog.via_ssh_clear" {
            en: "Switch to Direct",
            zh_cn: "切换为直连",
        },
        DialogViaSshBadge => "dialog.via_ssh_badge" {
            en: "via SSH",
            zh_cn: "经 SSH",
        },
        NoticeTunnelUnavailable => "notice.tunnel_unavailable" {
            en: "SSH plugin is disabled; cannot open RDP tunnel via SSH host.",
            zh_cn: "SSH 插件未启用，无法通过 SSH 主机建立 RDP 隧道。",
        },
        NoticeTunnelTimedOut => "notice.tunnel_timed_out" (fn notice_tunnel_timed_out(secs)) {
            en: "SSH tunnel setup timed out after {secs}s.",
            zh_cn: "SSH 隧道建立超时（{secs} 秒）。",
        },
        NoticeTunnelFailed => "notice.tunnel_failed" (fn notice_tunnel_failed(detail)) {
            en: "SSH tunnel failed: {detail}",
            zh_cn: "SSH 隧道建立失败：{detail}",
        },
        NoticeDriveRedirectSkipped => "notice.drive_redirect_skipped" (fn notice_drive_redirect_skipped(detail)) {
            en: "RDP drive redirection skipped: {detail}",
            zh_cn: "已跳过 RDP 文件夹映射：{detail}",
        },
        NoticeGatewayKeychainLoadFailed => "notice.gateway_keychain_load_failed" (fn notice_gateway_keychain_load_failed(detail)) {
            en: "Failed to load RD Gateway password from OS Keychain: {detail}",
            zh_cn: "无法从系统钥匙串读取 RD 网关密码：{detail}",
        },
        NoticeGatewayKeychainSaveFailed => "notice.gateway_keychain_save_failed" (fn notice_gateway_keychain_save_failed(detail)) {
            en: "Failed to save RD Gateway password to OS Keychain: {detail}",
            zh_cn: "无法将 RD 网关密码保存到系统钥匙串：{detail}",
        },
        DialogFieldHost => "dialog.field_host" {
            en: "Hostname / IP *",
            zh_cn: "主机名 / IP *",
        },
        DialogPlaceholderHost => "dialog.placeholder_host" {
            en: "10.0.0.10 or win-srv.corp.local",
            zh_cn: "10.0.0.10 或 win-srv.corp.local",
        },
        DialogFieldPort => "dialog.field_port" {
            en: "Port *",
            zh_cn: "端口 *",
        },
        DialogFieldUsername => "dialog.field_username" {
            en: "Username",
            zh_cn: "用户名",
        },
        DialogPlaceholderUsername => "dialog.placeholder_username" {
            en: "Administrator",
            zh_cn: "Administrator",
        },
        DialogFieldDomain => "dialog.field_domain" {
            en: "Domain",
            zh_cn: "域",
        },
        DialogPlaceholderDomain => "dialog.placeholder_domain" {
            en: "CORP",
            zh_cn: "CORP",
        },
        DialogFieldPassword => "dialog.field_password" {
            en: "Password",
            zh_cn: "密码",
        },
        DialogPlaceholderPassword => "dialog.placeholder_password" {
            en: "Prompt on connect",
            zh_cn: "连接时输入",
        },
        DialogFieldSecurity => "dialog.field_security" {
            en: "Security Protocol",
            zh_cn: "安全协议",
        },
        DialogFieldCertPolicy => "dialog.field_cert_policy" {
            en: "TLS Certificate Policy",
            zh_cn: "TLS 证书校验策略",
        },
        DialogWarnAcceptInvalid => "dialog.warn_accept_invalid" {
            en: "Certificate validation is disabled. Connections are vulnerable to interception.",
            zh_cn: "已禁用证书校验，连接可能遭受中间人攻击。",
        },
        DialogWarnStandardRdp => "dialog.warn_standard_rdp" {
            en: "Legacy RDP (RC4) lacks TLS and NLA encryption.",
            zh_cn: "传统 RDP (RC4) 缺少 TLS 与 NLA 加密保护。",
        },
        DialogFieldResolution => "dialog.field_resolution" {
            en: "Resolution Mode",
            zh_cn: "分辨率模式",
        },
        DialogFieldMonitorLayout => "dialog.field_monitor_layout" {
            en: "Monitor Layout",
            zh_cn: "多显示器布局",
        },
        DialogFieldWidth => "dialog.field_width" {
            en: "Width (px)",
            zh_cn: "宽度 (px)",
        },
        DialogFieldHeight => "dialog.field_height" {
            en: "Height (px)",
            zh_cn: "高度 (px)",
        },
        DialogFieldDpiScale => "dialog.field_dpi_scale" {
            en: "DPI Scale",
            zh_cn: "DPI 缩放",
        },
        DialogFieldColorDepth => "dialog.field_color_depth" {
            en: "Color Depth",
            zh_cn: "色彩深度",
        },
        DialogFieldNetworkPreset => "dialog.field_network_preset" {
            en: "Network Preset",
            zh_cn: "网络预设",
        },
        DialogFieldGraphics => "dialog.field_graphics" {
            en: "Graphics",
            zh_cn: "图形管线",
        },
        DialogFieldCompression => "dialog.field_compression" {
            en: "Compression",
            zh_cn: "数据压缩",
        },
        DialogFieldTargetFps => "dialog.field_target_fps" {
            en: "Target FPS",
            zh_cn: "目标帧率",
        },
        DialogFieldClipboard => "dialog.field_clipboard" {
            en: "Clipboard Sync",
            zh_cn: "剪贴板同步",
        },
        DialogFieldAudio => "dialog.field_audio" {
            en: "Audio Mode",
            zh_cn: "音频模式",
        },
        DialogFieldKeyboard => "dialog.field_keyboard" {
            en: "Keyboard Input",
            zh_cn: "键盘输入模式",
        },
        DialogToggleViewOnly => "dialog.toggle_view_only" {
            en: "View-Only Mode",
            zh_cn: "只读观察模式",
        },
        DialogToggleDriveEnabled => "dialog.toggle_drive_enabled" {
            en: "Share Local Folder",
            zh_cn: "共享本地文件夹",
        },
        DialogFieldDrivePath => "dialog.field_drive_path" {
            en: "Local Folder Path",
            zh_cn: "本地文件夹路径",
        },
        DialogPlaceholderDrivePath => "dialog.placeholder_drive_path" {
            en: "/Users/you/Shared or C:\\Shared",
            zh_cn: "/Users/you/Shared 或 C:\\Shared",
        },
        DialogFieldDriveShareName => "dialog.field_drive_share_name" {
            en: "Share Name",
            zh_cn: "共享名称",
        },
        DialogToggleDriveReadOnly => "dialog.toggle_drive_read_only" {
            en: "Read-Only (Block Remote Writes)",
            zh_cn: "只读模式（阻止远程写入）",
        },
        DialogDriveSandboxNote => "dialog.drive_sandbox_note" {
            en: "Sandboxed to this folder only; symlinks escaping outside are always blocked.",
            zh_cn: "严格沙箱隔离于此目录，指向目录外的符号链接始终被拦截。",
        },
        DialogToggleGatewayEnabled => "dialog.toggle_gateway_enabled" {
            en: "Connect via RD Gateway",
            zh_cn: "通过 RD 网关连接",
        },
        DialogFieldGatewayHost => "dialog.field_gateway_host" {
            en: "Gateway Host *",
            zh_cn: "网关主机 *",
        },
        DialogPlaceholderGatewayHost => "dialog.placeholder_gateway_host" {
            en: "rdg.corp.example.com",
            zh_cn: "rdg.corp.example.com",
        },
        DialogFieldGatewayPort => "dialog.field_gateway_port" {
            en: "Gateway Port",
            zh_cn: "网关端口",
        },
        DialogFieldGatewayUsername => "dialog.field_gateway_username" {
            en: "Gateway Username",
            zh_cn: "网关用户名",
        },
        DialogFieldGatewayDomain => "dialog.field_gateway_domain" {
            en: "Gateway Domain",
            zh_cn: "网关域",
        },
        DialogFieldGatewayPassword => "dialog.field_gateway_password" {
            en: "Gateway Password (OS Keychain)",
            zh_cn: "网关密码（系统钥匙串）",
        },
        DialogPlaceholderGatewayPassword => "dialog.placeholder_gateway_password" {
            en: "Stored securely in OS Keychain",
            zh_cn: "安全存储于系统钥匙串",
        },
        DialogToggleGatewaySameCreds => "dialog.toggle_gateway_same_creds" {
            en: "Reuse RDP Credentials for Gateway",
            zh_cn: "复用 RDP 凭据登录网关",
        },
        DialogToggleGatewayBypassLocal => "dialog.toggle_gateway_bypass_local" {
            en: "Bypass Gateway for Local Addresses",
            zh_cn: "本地地址绕过网关",
        },
        DialogGatewayKeychainHint => "dialog.gateway_keychain_hint" {
            en: "Gateway password is stored strictly in your OS Keychain, never in config.toml.",
            zh_cn: "网关密码仅保存在系统钥匙串中，绝不写入 config.toml。",
        },
        DialogGatewayBadge => "dialog.gateway_badge" {
            en: "RDG",
            zh_cn: "网关",
        },
        DialogToggleBitmapCache => "dialog.toggle_bitmap_cache" {
            en: "Bitmap Caching",
            zh_cn: "位图缓存",
        },
        DialogToggleFontSmoothing => "dialog.toggle_font_smoothing" {
            en: "Font Smoothing",
            zh_cn: "字体平滑",
        },
        DialogToggleWallpaper => "dialog.toggle_wallpaper" {
            en: "Desktop Wallpaper",
            zh_cn: "桌面壁纸",
        },
        DialogToggleFullWindowDrag => "dialog.toggle_full_window_drag" {
            en: "Full-Window Drag",
            zh_cn: "拖动时显示窗口内容",
        },
        DialogToggleMenuAnim => "dialog.toggle_menu_anim" {
            en: "Menu & Window Animations",
            zh_cn: "菜单与窗口动画",
        },
        DialogToggleThemes => "dialog.toggle_themes" {
            en: "Visual Themes",
            zh_cn: "视觉主题",
        },
        DialogToggleComposition => "dialog.toggle_composition" {
            en: "Desktop Composition",
            zh_cn: "桌面组合效果",
        },
        DialogBtnSave => "dialog.btn_save" {
            en: "Save Profile",
            zh_cn: "保存配置",
        },
        DialogBtnUpdate => "dialog.btn_update" {
            en: "Save Changes",
            zh_cn: "保存修改",
        },
        DialogBtnNew => "dialog.btn_new" {
            en: "New",
            zh_cn: "新建",
        },
        DialogBtnConnect => "dialog.btn_connect" {
            en: "Connect",
            zh_cn: "连接",
        },
        DialogFooterHint => "dialog.footer_hint" {
            en: "Tab next field · ↵ Connect · Esc Close",
            zh_cn: "Tab 切换字段 · ↵ 连接 · Esc 关闭",
        },

        // --- Validation Errors ---
        ErrHostRequired => "err.host_required" {
            en: "Hostname or IP address is required.",
            zh_cn: "请输入主机名或 IP 地址。",
        },
        ErrHostInvalid => "err.host_invalid" {
            en: "Hostname must not contain whitespace or control characters.",
            zh_cn: "主机名不能包含空白或控制字符。",
        },
        ErrPortInvalid => "err.port_invalid" {
            en: "Port must be between 1 and 65535.",
            zh_cn: "端口必须在 1 至 65535 之间。",
        },
        ErrDimensionsInvalid => "err.dimensions_invalid" {
            en: "Custom resolution must be between 200×200 and 8192×4320.",
            zh_cn: "自定义分辨率必须在 200×200 至 8192×4320 之间。",
        },
        ErrDrivePathRequired => "err.drive_path_required" {
            en: "Shared folder path is required when drive redirection is enabled.",
            zh_cn: "启用文件夹映射时必须指定本地文件夹路径。",
        },
        ErrGatewayHostRequired => "err.gateway_host_required" {
            en: "RD Gateway hostname is required when gateway is enabled.",
            zh_cn: "启用 RD 网关时必须填写网关主机名。",
        },
        ErrGatewayPortInvalid => "err.gateway_port_invalid" {
            en: "RD Gateway port must be between 1 and 65535.",
            zh_cn: "RD 网关端口必须在 1 至 65535 之间。",
        },
        ErrMonitorLayoutInvalid => "err.monitor_layout_invalid" {
            en: "Invalid multi-monitor layout configuration.",
            zh_cn: "多显示器布局配置无效。",
        },

        // --- Enum Labels ---
        SecAuto => "sec.auto" {
            en: "Auto (NLA / TLS)",
            zh_cn: "自动 (NLA / TLS)",
        },
        SecNla => "sec.nla" {
            en: "NLA (CredSSP)",
            zh_cn: "NLA (CredSSP)",
        },
        SecTls => "sec.tls" {
            en: "TLS",
            zh_cn: "TLS",
        },
        SecStandard => "sec.standard" {
            en: "Legacy RDP",
            zh_cn: "传统 RDP",
        },
        ClipBoth => "clip.both" {
            en: "Both",
            zh_cn: "双向",
        },
        ClipSend => "clip.send" {
            en: "Send",
            zh_cn: "仅发送",
        },
        ClipRecv => "clip.recv" {
            en: "Receive",
            zh_cn: "仅接收",
        },
        ClipOff => "clip.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        CertTofu => "cert.tofu" {
            en: "TOFU",
            zh_cn: "首次信任",
        },
        CertStrict => "cert.strict" {
            en: "Strict CA",
            zh_cn: "严格校验",
        },
        CertAcceptInvalid => "cert.accept_invalid" {
            en: "Accept Invalid",
            zh_cn: "忽略校验",
        },
        ResDynamic => "res.dynamic" {
            en: "Auto Resize",
            zh_cn: "自适应窗口",
        },
        ResCustom => "res.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        PresetAuto => "preset.auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        PresetLan => "preset.lan" {
            en: "LAN",
            zh_cn: "局域网",
        },
        PresetBroadband => "preset.broadband" {
            en: "Broadband",
            zh_cn: "宽带",
        },
        PresetLowBandwidth => "preset.low_bandwidth" {
            en: "Low Bandwidth",
            zh_cn: "低带宽",
        },
        PresetCustom => "preset.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        GfxAutoEgfx => "gfx.auto_egfx" {
            en: "Auto (EGFX)",
            zh_cn: "自动 (EGFX)",
        },
        GfxFastPathRfx => "gfx.fastpath_rfx" {
            en: "FastPath RemoteFX",
            zh_cn: "FastPath RemoteFX",
        },
        GfxFastPathLegacy => "gfx.fastpath_legacy" {
            en: "FastPath RLE / Bitmap",
            zh_cn: "FastPath RLE / 位图",
        },
        AudioDisabled => "audio.disabled" {
            en: "Disabled",
            zh_cn: "禁用音频",
        },
        AudioPlayLocal => "audio.play_local" {
            en: "Play Locally",
            zh_cn: "本地播放",
        },
        AudioPlayOnServer => "audio.play_on_server" {
            en: "Play on Server",
            zh_cn: "在远程主机播放",
        },
        MonitorSingle => "monitor.single" {
            en: "Single",
            zh_cn: "单屏",
        },
        MonitorDualHorizontal => "monitor.dual_horizontal" {
            en: "Dual Side-by-Side",
            zh_cn: "双屏横向",
        },
        MonitorDualVertical => "monitor.dual_vertical" {
            en: "Dual Stacked",
            zh_cn: "双屏纵向",
        },
        MonitorCustom => "monitor.custom" {
            en: "Custom",
            zh_cn: "自定义",
        },
        KbAuto => "kb.auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        KbScancode => "kb.scancode" {
            en: "Scancode",
            zh_cn: "硬件扫描码",
        },
        KbUnicode => "kb.unicode" {
            en: "Unicode",
            zh_cn: "Unicode 字符",
        },
        ReconnectAuto => "reconnect.auto" {
            en: "Auto",
            zh_cn: "自动重连",
        },
        ReconnectManual => "reconnect.manual" {
            en: "Manual",
            zh_cn: "手动重连",
        },
        ReconnectOff => "reconnect.off" {
            en: "Off",
            zh_cn: "关闭",
        },

        // --- Interactive Prompts (Credentials & TLS TOFU) ---
        PromptCredTitle => "prompt.cred_title" {
            en: "RDP Authentication",
            zh_cn: "RDP 身份验证",
        },
        PromptCredSubtitle => "prompt.cred_subtitle" (fn prompt_cred_subtitle(endpoint)) {
            en: "Sign in to {endpoint}",
            zh_cn: "登录 {endpoint}",
        },
        PromptTlsTitle => "prompt.tls_title" {
            en: "Verify RDP Server Certificate",
            zh_cn: "验证 RDP 服务器证书",
        },
        PromptTlsMismatchTitle => "prompt.tls_mismatch_title" {
            en: "Server Certificate Changed",
            zh_cn: "服务器证书已变更",
        },
        PromptTlsFirstSeen => "prompt.tls_first_seen" (fn prompt_tls_first_seen(endpoint)) {
            en: "First connection to {endpoint}. Certificate is not signed by a trusted CA.",
            zh_cn: "首次连接 {endpoint}，证书未经受信任 CA 签发。",
        },
        PromptTlsMismatchWarning => "prompt.tls_mismatch_warning" (fn prompt_tls_mismatch_warning(endpoint)) {
            en: "Certificate from {endpoint} does not match the previously trusted fingerprint.",
            zh_cn: "{endpoint} 的证书与此前信任的指纹不匹配。",
        },
        PromptTlsFingerprint => "prompt.tls_fingerprint" {
            en: "SHA-256 Fingerprint",
            zh_cn: "SHA-256 指纹",
        },
        PromptTlsExpectedFingerprint => "prompt.tls_expected_fingerprint" {
            en: "Previously Trusted",
            zh_cn: "此前信任的指纹",
        },
        PromptTlsReason => "prompt.tls_reason" {
            en: "Validation Detail",
            zh_cn: "校验详情",
        },
        PromptBtnTrustOnce => "prompt.btn_trust_once" {
            en: "Trust Once",
            zh_cn: "仅本次信任",
        },
        PromptBtnTrustSave => "prompt.btn_trust_save" {
            en: "Trust & Save",
            zh_cn: "信任并保存",
        },
        PromptBtnReject => "prompt.btn_reject" {
            en: "Reject",
            zh_cn: "拒绝连接",
        },
        PromptTlsTimedOut => "prompt.tls_timed_out" (fn prompt_tls_timed_out(secs)) {
            en: "RDP certificate verification prompt timed out after {secs}s",
            zh_cn: "RDP 服务器证书验证在 {secs} 秒后超时",
        },
        PromptCredTimedOut => "prompt.cred_timed_out" (fn prompt_cred_timed_out(secs)) {
            en: "RDP authentication prompt timed out after {secs}s",
            zh_cn: "RDP 身份验证提示在 {secs} 秒后超时",
        },

        // --- Live Session Controls (Drawer) ---
        LiveSecRdp => "live.sec_rdp" {
            en: "RDP PROTOCOL CONTROLS",
            zh_cn: "RDP 实时控制",
        },
        LiveBadge => "live.badge_live" {
            en: "LIVE",
            zh_cn: "实时生效",
        },
        ReconnectBadge => "live.badge_reconnect" {
            en: "RECONNECT",
            zh_cn: "重连生效",
        },
        LiveDpiScale => "live.dpi_scale" {
            en: "Remote DPI Scale",
            zh_cn: "远程 DPI 缩放",
        },
        LiveDpiUnavailable => "live.dpi_unavailable" {
            en: "Applies on reconnect",
            zh_cn: "重连后生效",
        },
        LiveSuperPassthrough => "live.super_passthrough" {
            en: "Super / Windows Key Passthrough",
            zh_cn: "透传 Super / Windows 键",
        },
        LiveServerCursor => "live.server_cursor" {
            en: "Server Pointer Shapes",
            zh_cn: "使用远程指针形状",
        },
        LiveSuppressHidden => "live.suppress_hidden" {
            en: "Pause When Tab Hidden",
            zh_cn: "后台标签暂停更新",
        },
        LiveAudioMuted => "live.audio_muted" {
            en: "Mute Remote Audio",
            zh_cn: "静音远程音频",
        },
        LiveReconnectPolicy => "live.reconnect_policy" {
            en: "Auto-Reconnect Policy",
            zh_cn: "断线重连策略",
        },
        LiveQuickActions => "live.quick_actions" {
            en: "RDP QUICK KEYS",
            zh_cn: "RDP 快捷组合键",
        },
        LiveReconnectNotice => "live.reconnect_notice" {
            en: "Security protocol, color depth, codecs, and experience flags require reconnecting.",
            zh_cn: "安全协议、色深、图形编解码与桌面体验标志需重新连接后生效。",
        },
        LiveSessionDiag => "live.session_diag" {
            en: "SESSION DIAGNOSTICS",
            zh_cn: "会话诊断信息",
        },
        LiveDispReady => "live.disp_ready" {
            en: "DISP Ready",
            zh_cn: "DISP 就绪",
        },
        LiveClipReady => "live.clip_ready" {
            en: "Clipboard Ready",
            zh_cn: "剪贴板就绪",
        },
        LiveEgfxActive => "live.egfx_active" {
            en: "EGFX Active",
            zh_cn: "EGFX 已启用",
        },
        LiveAudioReady => "live.audio_ready" {
            en: "Audio Ready",
            zh_cn: "音频就绪",
        },
        LiveAudioMutedBadge => "live.audio_muted_badge" {
            en: "Muted",
            zh_cn: "已静音",
        },
        LiveDriveReady => "live.drive_ready" {
            en: "Drive Ready",
            zh_cn: "共享目录就绪",
        },

        // --- Global Settings Tab ---
        SettingsTabLabel => "settings.tab_label" {
            en: "RDP",
            zh_cn: "RDP 远程桌面",
        },
        SettingsSecDefaults => "settings.sec_defaults" {
            en: "DEFAULTS",
            zh_cn: "默认设置",
        },
        SettingsSecExperience => "settings.sec_experience" {
            en: "VISUAL EXPERIENCE",
            zh_cn: "视觉体验",
        },
        SettingsSecTrustedCerts => "settings.sec_trusted_certs" {
            en: "TRUSTED CERTIFICATES",
            zh_cn: "受信任证书",
        },
        SettingsNoTrustedCerts => "settings.no_trusted_certs" {
            en: "No trusted certificates.",
            zh_cn: "暂无受信任证书。",
        },
        SettingsSavedCount => "settings.saved_count" (fn settings_saved_count(count)) {
            en: "{count, plural, one {# saved RDP profile} other {# saved RDP profiles}}",
            zh_cn: "已保存 {count} 个 RDP 主机配置",
        },
        SettingsOpenConnect => "settings.open_connect" {
            en: "New RDP Connection",
            zh_cn: "新建 RDP 连接",
        },
        SettingsClearCerts => "settings.clear_certs" {
            en: "Clear All",
            zh_cn: "全部清除",
        },
        SettingsRevokeCert => "settings.revoke_cert" {
            en: "Revoke",
            zh_cn: "撤销信任",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `"pawsh.rdp"`.
    pub catalog RdpCmdKey (namespace = "cmd") {
        CategoryRdp => "category.rdp" {
            en: "RDP",
            zh_cn: "RDP 远程桌面",
        },
        OpenConnectTitle => "pawsh.rdp.open_connect.title" {
            en: "RDP: New Connection / Profiles",
            zh_cn: "RDP：新建连接与主机管理",
        },
        OpenConnectDesc => "pawsh.rdp.open_connect.desc" {
            en: "Open RDP connection and saved profiles",
            zh_cn: "打开 RDP 连接与已保存主机",
        },
        SettingsTitle => "pawsh.rdp.settings.title" {
            en: "RDP: Preferences & Trusted Certificates",
            zh_cn: "RDP：默认设置与受信任证书",
        },
        SettingsDesc => "pawsh.rdp.settings.desc" {
            en: "Configure RDP defaults and trusted certificates",
            zh_cn: "配置 RDP 默认选项与受信任证书",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = RdpKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = RdpKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = RdpCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = RdpCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    RdpKey::BUNDLE_EN,
    RdpKey::BUNDLE_ZH_CN,
    RdpCmdKey::BUNDLE_EN,
    RdpCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn rdp_catalogs_are_valid_and_support_cldr_plurals() {
        pawsh_core::assert_catalog_valid!(RdpKey);
        pawsh_core::assert_catalog_valid!(RdpCmdKey);

        assert_eq!(
            RdpKey::settings_saved_count(1usize).format_static(Locale::En),
            "1 saved RDP profile"
        );
        assert_eq!(
            RdpKey::settings_saved_count(4usize).format_static(Locale::En),
            "4 saved RDP profiles"
        );
        assert_eq!(
            RdpKey::settings_saved_count(4usize).format_static(Locale::ZhCn),
            "已保存 4 个 RDP 主机配置"
        );
        assert_eq!(
            RdpKey::notice_drive_redirect_skipped("missing folder").format_static(Locale::En),
            "RDP drive redirection skipped: missing folder"
        );
        assert_eq!(
            RdpKey::notice_drive_redirect_skipped("missing folder").format_static(Locale::ZhCn),
            "已跳过 RDP 文件夹映射：missing folder"
        );
    }
}
