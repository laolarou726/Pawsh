//! Complete bilingual English (`en`) and Simplified Chinese (`zh-CN`) catalogs for `"pawsh.vnc"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"vnc"` namespace.
    pub catalog VncKey (namespace = "vnc") {
        // Connect modal
        DialogTitle => "dialog.title" {
            en: "VNC Connection",
            zh_cn: "VNC 连接",
        },
        DialogTitleEdit => "dialog.title_edit" {
            en: "Edit VNC Connection",
            zh_cn: "编辑 VNC 连接",
        },
        DialogSecEndpoint => "dialog.sec_endpoint" {
            en: "SERVER & SECURITY",
            zh_cn: "服务器与安全",
        },
        DialogSecPerformance => "dialog.sec_performance" {
            en: "ENCODING & DISPLAY",
            zh_cn: "编码与显示",
        },
        DialogSecSaved => "dialog.sec_saved" {
            en: "SAVED VNC HOSTS",
            zh_cn: "已保存的 VNC 主机",
        },
        DialogNoSaved => "dialog.no_saved" {
            en: "No saved VNC hosts yet.",
            zh_cn: "暂无已保存的 VNC 主机。",
        },
        DialogFieldName => "dialog.field_name" {
            en: "Profile Name",
            zh_cn: "配置名称",
        },
        DialogPlaceholderName => "dialog.placeholder_name" {
            en: "Ubuntu Workstation",
            zh_cn: "例如：Ubuntu 工作站",
        },
        DialogFieldHost => "dialog.field_host" {
            en: "Hostname / IP *",
            zh_cn: "主机名 / IP *",
        },
        DialogPlaceholderHost => "dialog.placeholder_host" {
            en: "192.168.1.10 or desktop.lan",
            zh_cn: "192.168.1.10 或 desktop.lan",
        },
        DialogFieldPort => "dialog.field_port" {
            en: "Port / :Display *",
            zh_cn: "端口 / :显示号 *",
        },
        DialogFieldUsername => "dialog.field_username" {
            en: "Username",
            zh_cn: "用户名",
        },
        DialogFieldPassword => "dialog.field_password" {
            en: "Password",
            zh_cn: "密码",
        },
        DialogPlaceholderPassword => "dialog.placeholder_password" {
            en: "Prompt on connect",
            zh_cn: "连接时输入",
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
            en: "SSH plugin is disabled — enable SSH in Preferences → Plugins to tunnel VNC via an SSH host.",
            zh_cn: "SSH 插件未启用 — 请在 设置 → 插件 中启用 SSH 以通过 SSH 主机隧道连接 VNC。",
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
            en: "SSH plugin is disabled; cannot open VNC tunnel via SSH host.",
            zh_cn: "SSH 插件未启用，无法通过 SSH 主机建立 VNC 隧道。",
        },
        NoticeTunnelTimedOut => "notice.tunnel_timed_out" (fn notice_tunnel_timed_out(secs)) {
            en: "SSH tunnel setup timed out after {secs}s.",
            zh_cn: "SSH 隧道建立超时（{secs} 秒）。",
        },
        NoticeTunnelFailed => "notice.tunnel_failed" (fn notice_tunnel_failed(detail)) {
            en: "SSH tunnel failed: {detail}",
            zh_cn: "SSH 隧道建立失败：{detail}",
        },
        DialogFieldSecurity => "dialog.field_security" {
            en: "Security Mode",
            zh_cn: "安全模式",
        },
        DialogFieldTlsPolicy => "dialog.field_tls_policy" {
            en: "TLS Certificate Policy",
            zh_cn: "TLS 证书策略",
        },
        DialogFieldAllowInsecureAuth => "dialog.field_allow_insecure_auth" {
            en: "Allow insecure auth",
            zh_cn: "允许不安全的身份验证",
        },
        DialogHintAllowInsecureAuth => "dialog.hint_allow_insecure_auth" {
            en: "Permit unencrypted VNC password authentication without prompting (not recommended outside trusted networks).",
            zh_cn: "允许在未加密连接上不经提示发送 VNC 密码（不建议在非受信任网络中启用）。",
        },
        DialogWarnAllowInsecureAuth => "dialog.warn_allow_insecure_auth" {
            en: "Password will be sent unencrypted if this server does not support TLS.",
            zh_cn: "如果此服务器不支持 TLS，密码将以明文方式发送。",
        },
        DialogFieldEncoding => "dialog.field_encoding" {
            en: "Encoding Preset",
            zh_cn: "编码预设",
        },
        DialogFieldDepth => "dialog.field_depth" {
            en: "Color Depth",
            zh_cn: "色彩深度",
        },
        DialogFieldShared => "dialog.field_shared" {
            en: "Shared Session",
            zh_cn: "共享会话",
        },
        DialogFieldViewOnly => "dialog.field_view_only" {
            en: "View-Only Mode",
            zh_cn: "仅查看模式",
        },
        DialogFieldDynamicResize => "dialog.field_dynamic_resize" {
            en: "Dynamic Remote Resize",
            zh_cn: "动态远程分辨率",
        },
        DialogFieldContinuous => "dialog.field_continuous" {
            en: "Continuous Updates",
            zh_cn: "连续帧推送",
        },
        DialogBtnSave => "dialog.btn_save" {
            en: "Save Host",
            zh_cn: "保存主机",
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
            en: "Tab next field · ↵ Connect · Passwords stay memory-only",
            zh_cn: "Tab 切换字段 · ↵ 连接 · 密码仅存于内存",
        },
        DialogErrHostRequired => "dialog.err_host_required" {
            en: "Hostname or IP address is required.",
            zh_cn: "请输入主机名或 IP 地址。",
        },
        DialogErrHostInvalid => "dialog.err_host_invalid" {
            en: "Hostname must not contain whitespace.",
            zh_cn: "主机名不能包含空白字符。",
        },
        DialogErrPortInvalid => "dialog.err_port_invalid" {
            en: "Port must be between 1 and 65535 (or display 0–99).",
            zh_cn: "端口必须在 1 至 65535 之间（或显示号 0–99）。",
        },

        // Interactive Auth & TLS TOFU modals
        AuthTitle => "auth.title" {
            en: "VNC Authentication",
            zh_cn: "VNC 身份验证",
        },
        AuthSubtitle => "auth.subtitle" (fn auth_subtitle(endpoint, scheme)) {
            en: "{endpoint} ({scheme})",
            zh_cn: "{endpoint}（{scheme}）",
        },
        AuthBtnSubmit => "auth.btn_submit" {
            en: "Authenticate",
            zh_cn: "验证并连接",
        },
        AuthSchemeAppleArd => "auth.scheme_apple_ard" {
            en: "Apple ARD (Diffie-Hellman)",
            zh_cn: "Apple ARD（Diffie-Hellman）",
        },
        AuthSchemeMsLogon2 => "auth.scheme_mslogon2" {
            en: "UltraVNC MS-Logon II",
            zh_cn: "UltraVNC MS-Logon II",
        },
        CertTitle => "cert.title" {
            en: "Verify VNC TLS Certificate",
            zh_cn: "验证 VNC TLS 证书",
        },
        CertMismatchTitle => "cert.mismatch_title" {
            en: "Certificate Changed",
            zh_cn: "证书已变更",
        },
        CertNewDesc => "cert.new_desc" (fn cert_new_desc(endpoint)) {
            en: "First TLS connection to {endpoint}. Verify the SHA-256 fingerprint:",
            zh_cn: "首次 TLS 连接 {endpoint}，请核对 SHA-256 指纹：",
        },
        CertMismatchDesc => "cert.mismatch_desc" (fn cert_mismatch_desc(endpoint)) {
            en: "Certificate from {endpoint} does not match the previously trusted fingerprint.",
            zh_cn: "{endpoint} 的证书与此前信任的指纹不匹配。",
        },
        CertExpectedLabel => "cert.expected_label" {
            en: "Previously Trusted",
            zh_cn: "此前信任的指纹",
        },
        CertReceivedLabel => "cert.received_label" {
            en: "Presented Fingerprint",
            zh_cn: "当前服务器指纹",
        },
        CertBtnTrustSave => "cert.btn_trust_save" {
            en: "Trust & Save",
            zh_cn: "信任并保存",
        },
        CertBtnAcceptOnce => "cert.btn_accept_once" {
            en: "Accept Once",
            zh_cn: "仅本次接受",
        },
        CertBtnReject => "cert.btn_reject" {
            en: "Disconnect",
            zh_cn: "拒绝并断开",
        },

        // Cleartext / Unencrypted Authentication Warning Modal
        InsecureAuthTitle => "insecure_auth.title" {
            en: "Password will be sent unencrypted",
            zh_cn: "密码将以明文方式发送",
        },
        InsecureAuthBanner => "insecure_auth.banner" (fn insecure_auth_banner(endpoint, scheme)) {
            en: "Server {endpoint} only offered unencrypted authentication ({scheme}). Your password and session data can be intercepted on the network.",
            zh_cn: "服务器 {endpoint} 仅提供了未加密的身份验证（{scheme}）。您的密码和会话数据可能在网络中被截获。",
        },
        InsecureAuthServerLabel => "insecure_auth.server_label" {
            en: "Server",
            zh_cn: "服务器",
        },
        InsecureAuthSchemeLabel => "insecure_auth.scheme_label" {
            en: "Authentication",
            zh_cn: "身份验证方式",
        },
        InsecureAuthAdvice => "insecure_auth.advice" {
            en: "Enable VeNCrypt TLS (X509Vnc/X509Plain) on the VNC server or tunnel VNC over SSH to protect credentials.",
            zh_cn: "建议在 VNC 服务器上启用 VeNCrypt TLS（X509Vnc/X509Plain）或通过 SSH 隧道连接以保护凭据。",
        },
        InsecureAuthKeyboardHint => "insecure_auth.keyboard_hint" {
            en: "Tab / ← → switch action · ↵ Confirm · Esc Cancel",
            zh_cn: "Tab / ← → 切换操作 · ↵ 确认 · Esc 取消",
        },
        InsecureAuthBtnOnce => "insecure_auth.btn_once" {
            en: "Connect once",
            zh_cn: "仅本次连接",
        },
        InsecureAuthBtnAllowProfile => "insecure_auth.btn_allow_profile" {
            en: "Connect & allow for this profile",
            zh_cn: "连接并为此配置允许",
        },
        InsecureAuthErrRejected => "insecure_auth.err_rejected" (fn insecure_auth_err_rejected(scheme)) {
            en: "Connection aborted: unencrypted authentication ({scheme}) was declined.",
            zh_cn: "连接已中止：已拒绝未加密的身份验证（{scheme}）。",
        },
        InsecureAuthErrTimeout => "insecure_auth.err_timeout" (fn insecure_auth_err_timeout(scheme, seconds)) {
            en: "Connection aborted: timed out after {seconds}s waiting to confirm unencrypted authentication ({scheme}).",
            zh_cn: "连接已中止：等待确认未加密身份验证（{scheme}）超时（{seconds} 秒）。",
        },

        // Live Session Controls (rendered inside DesktopPaneView live drawer)
        LiveSecProtocol => "live.sec_protocol" {
            en: "VNC PROTOCOL",
            zh_cn: "VNC 协议",
        },
        LiveEncoding => "live.encoding" {
            en: "Encoding Order",
            zh_cn: "编码优先序",
        },
        LiveColorDepth => "live.color_depth" {
            en: "Pixel Depth",
            zh_cn: "像素位深",
        },
        LiveTightJpeg => "live.tight_jpeg" {
            en: "Tight JPEG Compression",
            zh_cn: "Tight JPEG 压缩",
        },
        LiveContinuous => "live.continuous" {
            en: "Continuous Updates",
            zh_cn: "连续帧推送",
        },
        LiveKeyboardMode => "live.keyboard_mode" {
            en: "Keyboard Input",
            zh_cn: "键盘模式",
        },
        LiveKbAuto => "live.kb_auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        LiveKbKeysym => "live.kb_keysym" {
            en: "Keysym",
            zh_cn: "仅 Keysym",
        },

        // Quick-Connect & Sidebar
        SidebarSectionTitle => "sidebar.section_title" {
            en: "VNC Remote Desktop",
            zh_cn: "VNC 远程桌面",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "VNC",
            zh_cn: "VNC",
        },
        ScaleFit => "scale.fit" {
            en: "Fit",
            zh_cn: "适应",
        },
        ScaleFill => "scale.fill" {
            en: "Fill",
            zh_cn: "填充",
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
        MenuNewVnc => "menu.new_vnc" {
            en: "VNC",
            zh_cn: "VNC 远程桌面",
        },
        MenuNewVncDesc => "menu.new_vnc_desc" {
            en: "VNC remote desktop session",
            zh_cn: "VNC 远程桌面会话",
        },
        QcBadgeVnc => "qc.badge_vnc" {
            en: "VNC",
            zh_cn: "VNC",
        },
        QcBadgeVncs => "qc.badge_vncs" {
            en: "VNC+TLS",
            zh_cn: "VNC+TLS",
        },
        QcConnectVnc => "qc.connect_vnc" (fn qc_connect_vnc(endpoint)) {
            en: "VNC {endpoint}",
            zh_cn: "VNC {endpoint}",
        },

        // Global Preferences tab
        SettingsTabLabel => "settings.tab_label" {
            en: "VNC",
            zh_cn: "VNC",
        },
        SettingsSecSecurity => "settings.sec_security" {
            en: "SECURITY & CONNECTION",
            zh_cn: "安全与连接",
        },
        SettingsSecCodec => "settings.sec_codec" {
            en: "ENCODING & PERFORMANCE",
            zh_cn: "编码与性能",
        },
        SettingsSecDisplay => "settings.sec_display" {
            en: "DISPLAY & INPUT",
            zh_cn: "显示与输入",
        },
        SettingsSecCerts => "settings.sec_certs" {
            en: "TRUSTED CERTIFICATES",
            zh_cn: "受信任证书",
        },
        SettingsSecActions => "settings.sec_actions" {
            en: "QUICK ACTIONS",
            zh_cn: "快捷操作",
        },
        SettingsNoCerts => "settings.no_certs" {
            en: "No trusted certificates.",
            zh_cn: "暂无受信任证书。",
        },
        SettingsCompression => "settings.compression" {
            en: "Tight Compression Level",
            zh_cn: "Tight 压缩等级",
        },
        SettingsJpegQuality => "settings.jpeg_quality" {
            en: "Tight JPEG Quality",
            zh_cn: "Tight JPEG 质量",
        },
        SettingsTargetFps => "settings.target_fps" {
            en: "Target FPS",
            zh_cn: "目标帧率",
        },
        SettingsFpsUnlimited => "settings.fps_unlimited" {
            en: "Unlimited",
            zh_cn: "不限制",
        },
        SettingsScaling => "settings.scaling" {
            en: "Scaling Mode",
            zh_cn: "缩放模式",
        },
        SettingsClipboard => "settings.clipboard" {
            en: "Clipboard Sync",
            zh_cn: "剪贴板同步",
        },
        SettingsAutoReconnect => "settings.auto_reconnect" {
            en: "Auto Reconnect",
            zh_cn: "断开后自动重连",
        },
        SettingsTelemetryHud => "settings.telemetry_hud" {
            en: "Show Performance Overlay",
            zh_cn: "显示性能监控条",
        },
        SettingsOpenConnect => "settings.open_connect" {
            en: "New VNC Connection",
            zh_cn: "新建 VNC 连接",
        },
        SettingsClearCerts => "settings.clear_certs" {
            en: "Clear All Trusted Certs",
            zh_cn: "清除所有信任证书",
        },
        SettingsInsecureWarning => "settings.insecure_warning" {
            en: "Certificate validation is disabled. Connections are vulnerable to interception.",
            zh_cn: "已禁用证书校验，连接可能遭受中间人攻击。",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked Command Palette translation keys contributed by `"pawsh.vnc"`.
    pub catalog VncCmdKey (namespace = "cmd") {
        CategoryVnc => "category.vnc" {
            en: "VNC",
            zh_cn: "VNC",
        },
        ConnectTitle => "pawsh.vnc.open_connect.title" {
            en: "VNC: New Remote Desktop Connection",
            zh_cn: "VNC：新建远程桌面连接",
        },
        ConnectDesc => "pawsh.vnc.open_connect.desc" {
            en: "Open VNC connection and saved hosts",
            zh_cn: "打开 VNC 连接与已保存主机",
        },
        SettingsTitle => "pawsh.vnc.settings.title" {
            en: "VNC: Open Default Settings",
            zh_cn: "VNC：打开默认设置",
        },
        SettingsDesc => "pawsh.vnc.settings.desc" {
            en: "Configure VNC defaults and trusted certificates",
            zh_cn: "配置 VNC 默认选项与受信任证书",
        },
    }
}

pub const BUNDLES: &[TranslationBundle] = &[
    VncKey::BUNDLE_EN,
    VncKey::BUNDLE_ZH_CN,
    VncCmdKey::BUNDLE_EN,
    VncCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn vnc_catalogs_are_valid_bilingual() {
        pawsh_core::assert_catalog_valid!(VncKey);
        pawsh_core::assert_catalog_valid!(VncCmdKey);

        assert_eq!(
            VncKey::qc_connect_vnc("10.0.0.1:5900").format_static(Locale::En),
            "VNC 10.0.0.1:5900"
        );
        assert_eq!(
            VncKey::qc_connect_vnc("10.0.0.1:5900").format_static(Locale::ZhCn),
            "VNC 10.0.0.1:5900"
        );
        assert_eq!(
            VncKey::InsecureAuthTitle.resolve(Locale::En),
            "Password will be sent unencrypted"
        );
        assert_eq!(
            VncKey::InsecureAuthTitle.resolve(Locale::ZhCn),
            "密码将以明文方式发送"
        );
        assert!(
            VncKey::insecure_auth_banner("10.0.0.1:5900", "VNC Auth")
                .format_static(Locale::En)
                .contains("10.0.0.1:5900")
        );
        assert!(
            VncKey::insecure_auth_banner("10.0.0.1:5900", "VeNCrypt Plain")
                .format_static(Locale::ZhCn)
                .contains("VeNCrypt Plain")
        );
        assert!(
            VncKey::insecure_auth_err_rejected("VNC Auth")
                .format_static(Locale::En)
                .contains("VNC Auth")
        );
        assert!(
            VncKey::insecure_auth_err_timeout("VeNCrypt Plain", "60")
                .format_static(Locale::ZhCn)
                .contains("60")
        );
    }
}
