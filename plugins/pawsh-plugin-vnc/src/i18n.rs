//! Complete bilingual English (`en`) and Simplified Chinese (`zh-CN`) catalogs for `"pawsh.vnc"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"vnc"` namespace.
    pub catalog VncKey (namespace = "vnc") {
        // Connect modal
        DialogTitle => "dialog.title" {
            en: "VNC Remote Desktop Connection",
            zh_cn: "VNC 远程桌面连接",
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
            en: "Profile Name (optional)",
            zh_cn: "配置名称（可选）",
        },
        DialogPlaceholderName => "dialog.placeholder_name" {
            en: "e.g. Ubuntu Workstation or Proxmox VM",
            zh_cn: "例如 Ubuntu 工作站 或 Proxmox 虚拟机",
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
            en: "Username (X509Plain, optional)",
            zh_cn: "用户名（X509Plain，可选）",
        },
        DialogFieldPassword => "dialog.field_password" {
            en: "Session Password (never saved to disk)",
            zh_cn: "本次连接密码（不会写入磁盘）",
        },
        DialogPlaceholderPassword => "dialog.placeholder_password" {
            en: "Leave blank to prompt on connect",
            zh_cn: "留空则在连接时弹窗输入",
        },
        DialogFieldSecurity => "dialog.field_security" {
            en: "Security Mode",
            zh_cn: "安全模式",
        },
        DialogFieldTlsPolicy => "dialog.field_tls_policy" {
            en: "TLS Certificate Policy",
            zh_cn: "TLS 证书策略",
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
            en: "VNC Authentication Required",
            zh_cn: "需要 VNC 身份验证",
        },
        AuthSubtitle => "auth.subtitle" (fn auth_subtitle(endpoint, scheme)) {
            en: "Server {endpoint} requested {scheme} credentials.",
            zh_cn: "服务器 {endpoint} 要求提供 {scheme} 凭据。",
        },
        AuthBtnSubmit => "auth.btn_submit" {
            en: "Authenticate",
            zh_cn: "验证并连接",
        },
        CertTitle => "cert.title" {
            en: "Verify VNC TLS Certificate",
            zh_cn: "验证 VNC TLS 证书",
        },
        CertMismatchTitle => "cert.mismatch_title" {
            en: "WARNING: VNC TLS Certificate Changed!",
            zh_cn: "警告：VNC TLS 证书指纹已变化！",
        },
        CertNewDesc => "cert.new_desc" (fn cert_new_desc(endpoint)) {
            en: "First TLS connection to {endpoint}. Verify the SHA-256 fingerprint before trusting:",
            zh_cn: "首次通过 TLS 连接到 {endpoint}，信任前请核对 SHA-256 指纹：",
        },
        CertMismatchDesc => "cert.mismatch_desc" (fn cert_mismatch_desc(endpoint)) {
            en: "The certificate presented by {endpoint} differs from the previously trusted fingerprint!",
            zh_cn: "服务器 {endpoint} 提供的证书与之前信任的指纹不一致！",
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

        // Live Session Controls (rendered inside DesktopPaneView live drawer)
        LiveSecProtocol => "live.sec_protocol" {
            en: "VNC PROTOCOL & CODEC (LIVE)",
            zh_cn: "VNC 协议与编码（实时生效）",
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
            en: "Continuous Updates (-313)",
            zh_cn: "连续帧推送 (-313)",
        },
        LiveKeyboardMode => "live.keyboard_mode" {
            en: "Keyboard Input",
            zh_cn: "键盘模式",
        },
        LiveKbAuto => "live.kb_auto" {
            en: "Auto (QEMU)",
            zh_cn: "自动 (QEMU)",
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
        MenuNewVnc => "menu.new_vnc" {
            en: "VNC Remote Desktop",
            zh_cn: "VNC 远程桌面",
        },
        MenuNewVncDesc => "menu.new_vnc_desc" {
            en: "High-performance RFB 3.8 / VeNCrypt graphical session",
            zh_cn: "高性能 RFB 3.8 / VeNCrypt 图形远程桌面会话",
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
            en: "DEFAULT SECURITY & CONNECTION",
            zh_cn: "默认安全与连接",
        },
        SettingsSecCodec => "settings.sec_codec" {
            en: "DEFAULT ENCODING & PERFORMANCE",
            zh_cn: "默认编码与性能",
        },
        SettingsSecDisplay => "settings.sec_display" {
            en: "DEFAULT DISPLAY & INPUT",
            zh_cn: "默认显示与输入",
        },
        SettingsSecCerts => "settings.sec_certs" {
            en: "TRUSTED TLS CERTIFICATES (TOFU)",
            zh_cn: "已信任的 TLS 证书 (TOFU)",
        },
        SettingsSecActions => "settings.sec_actions" {
            en: "QUICK ACTIONS",
            zh_cn: "快捷操作",
        },
        SettingsNoCerts => "settings.no_certs" {
            en: "No trusted VNC TLS certificate fingerprints saved.",
            zh_cn: "暂无已保存的 VNC TLS 证书指纹。",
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
            en: "Target Frame Rate Cap",
            zh_cn: "目标帧率上限",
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
            en: "Show Telemetry HUD by Default",
            zh_cn: "默认显示性能监控条",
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
            en: "Warning: Accept Invalid skips certificate identity verification (lab use only).",
            zh_cn: "警告：「接受无效证书」将跳过服务器身份验证（仅限测试环境）。",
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
            en: "Open the VNC connection manager and saved hosts dialog",
            zh_cn: "打开 VNC 远程桌面连接与已保存主机管理弹窗",
        },
        SettingsTitle => "pawsh.vnc.settings.title" {
            en: "VNC: Open Default Settings",
            zh_cn: "VNC：打开默认设置",
        },
        SettingsDesc => "pawsh.vnc.settings.desc" {
            en: "Configure default VNC encoding, quality, TLS policy, and display preferences",
            zh_cn: "配置默认 VNC 编码、画质、TLS 证书策略与显示选项",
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
    }
}
