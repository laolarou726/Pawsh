//! Complete bilingual English (`en`) and Simplified Chinese (`zh-CN`) catalogs for `"pawsh.vnc"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"vnc"` namespace.
    pub catalog VncKey (namespace = "vnc", catalog = "vnc") {
        // Connect modal
        DialogTitle => "dialog.title",
        DialogTitleEdit => "dialog.title_edit",
        DialogSecEndpoint => "dialog.sec_endpoint",
        DialogSecPerformance => "dialog.sec_performance",
        DialogSecSaved => "dialog.sec_saved",
        DialogNoSaved => "dialog.no_saved",
        DialogFieldName => "dialog.field_name",
        DialogPlaceholderName => "dialog.placeholder_name",
        DialogFieldHost => "dialog.field_host",
        DialogPlaceholderHost => "dialog.placeholder_host",
        DialogFieldPort => "dialog.field_port",
        DialogFieldUsername => "dialog.field_username",
        DialogFieldPassword => "dialog.field_password",
        DialogPlaceholderPassword => "dialog.placeholder_password",
        DialogFieldViaSsh => "dialog.field_via_ssh",
        DialogViaSshDirect => "dialog.via_ssh_direct",
        DialogViaSshUnavailable => "dialog.via_ssh_unavailable",
        DialogViaSshNoHosts => "dialog.via_ssh_no_hosts",
        DialogViaSshMissingHost => "dialog.via_ssh_missing_host",
        DialogViaSshClear => "dialog.via_ssh_clear",
        DialogViaSshBadge => "dialog.via_ssh_badge",
        DialogViaSshHost => "dialog.via_ssh_host" (fn dialog_via_ssh_host(host)),
        NoticeTunnelUnavailable => "notice.tunnel_unavailable",
        NoticeTunnelTimedOut => "notice.tunnel_timed_out" (fn notice_tunnel_timed_out(secs)),
        NoticeTunnelFailed => "notice.tunnel_failed" (fn notice_tunnel_failed(detail)),
        DialogFieldSecurity => "dialog.field_security",
        DialogFieldTlsPolicy => "dialog.field_tls_policy",
        DialogFieldAllowInsecureAuth => "dialog.field_allow_insecure_auth",
        DialogHintAllowInsecureAuth => "dialog.hint_allow_insecure_auth",
        DialogWarnAllowInsecureAuth => "dialog.warn_allow_insecure_auth",
        DialogFieldEncoding => "dialog.field_encoding",
        DialogFieldDepth => "dialog.field_depth",
        DialogFieldShared => "dialog.field_shared",
        DialogFieldViewOnly => "dialog.field_view_only",
        DialogFieldDynamicResize => "dialog.field_dynamic_resize",
        DialogFieldContinuous => "dialog.field_continuous",
        DialogBtnSave => "dialog.btn_save",
        DialogBtnUpdate => "dialog.btn_update",
        DialogBtnNew => "dialog.btn_new",
        DialogBtnConnect => "dialog.btn_connect",
        DialogFooterHint => "dialog.footer_hint",
        DialogErrHostRequired => "dialog.err_host_required",
        DialogErrHostInvalid => "dialog.err_host_invalid",
        DialogErrPortInvalid => "dialog.err_port_invalid",

        // Interactive Auth & TLS TOFU modals
        AuthTitle => "auth.title",
        AuthSubtitle => "auth.subtitle" (fn auth_subtitle(endpoint, scheme)),
        AuthBtnSubmit => "auth.btn_submit",
        AuthSchemeAppleArd => "auth.scheme_apple_ard",
        AuthSchemeMsLogon2 => "auth.scheme_mslogon2",
        CertTitle => "cert.title",
        CertMismatchTitle => "cert.mismatch_title",
        CertNewDesc => "cert.new_desc" (fn cert_new_desc(endpoint)),
        CertMismatchDesc => "cert.mismatch_desc" (fn cert_mismatch_desc(endpoint)),
        CertExpectedLabel => "cert.expected_label",
        CertReceivedLabel => "cert.received_label",
        CertBtnTrustSave => "cert.btn_trust_save",
        CertBtnAcceptOnce => "cert.btn_accept_once",
        CertBtnReject => "cert.btn_reject",

        // Cleartext / Unencrypted Authentication Warning Modal
        InsecureAuthTitle => "insecure_auth.title",
        InsecureAuthBanner => "insecure_auth.banner" (fn insecure_auth_banner(endpoint, scheme)),
        InsecureAuthServerLabel => "insecure_auth.server_label",
        InsecureAuthSchemeLabel => "insecure_auth.scheme_label",
        InsecureAuthAdvice => "insecure_auth.advice",
        InsecureAuthKeyboardHint => "insecure_auth.keyboard_hint",
        InsecureAuthBtnOnce => "insecure_auth.btn_once",
        InsecureAuthBtnAllowProfile => "insecure_auth.btn_allow_profile",
        InsecureAuthErrRejected => "insecure_auth.err_rejected" (fn insecure_auth_err_rejected(scheme)),
        InsecureAuthErrTimeout => "insecure_auth.err_timeout" (fn insecure_auth_err_timeout(scheme, seconds)),

        // Live Session Controls (rendered inside DesktopPaneView live drawer)
        LiveSecProtocol => "live.sec_protocol",
        LiveEncoding => "live.encoding",
        LiveColorDepth => "live.color_depth",
        LiveTightJpeg => "live.tight_jpeg",
        LiveContinuous => "live.continuous",
        LiveKeyboardMode => "live.keyboard_mode",
        LiveKbAuto => "live.kb_auto",
        LiveKbKeysym => "live.kb_keysym",
        LiveCapContinuous => "live.cap_continuous",
        LiveCapResize => "live.cap_resize",
        LiveCapExtKeys => "live.cap_ext_keys",
        CertPolicyTofu => "cert_policy.tofu",
        CertPolicyStrict => "cert_policy.strict",
        CertPolicyAcceptInvalid => "cert_policy.accept_invalid",

        // Quick-Connect & Sidebar
        SidebarSectionTitle => "sidebar.section_title",
        SidebarShortName => "sidebar.short_name",
        ScaleFit => "scale.fit",
        ScaleFill => "scale.fill",
        ClipBoth => "clip.both",
        ClipSend => "clip.send",
        ClipRecv => "clip.recv",
        ClipOff => "clip.off",
        MenuNewVnc => "menu.new_vnc",
        MenuNewVncDesc => "menu.new_vnc_desc",
        QcBadgeVnc => "qc.badge_vnc",
        QcBadgeVncs => "qc.badge_vncs",
        QcConnectVnc => "qc.connect_vnc" (fn qc_connect_vnc(endpoint)),

        // Global Preferences tab
        SettingsTabLabel => "settings.tab_label",
        SettingsSecSecurity => "settings.sec_security",
        SettingsSecCodec => "settings.sec_codec",
        SettingsSecDisplay => "settings.sec_display",
        SettingsSecCerts => "settings.sec_certs",
        SettingsSecActions => "settings.sec_actions",
        SettingsNoCerts => "settings.no_certs",
        SettingsCompression => "settings.compression",
        SettingsJpegQuality => "settings.jpeg_quality",
        SettingsTargetFps => "settings.target_fps",
        SettingsFpsUnlimited => "settings.fps_unlimited",
        SettingsScaling => "settings.scaling",
        SettingsClipboard => "settings.clipboard",
        SettingsAutoReconnect => "settings.auto_reconnect",
        SettingsTelemetryHud => "settings.telemetry_hud",
        SettingsOpenConnect => "settings.open_connect",
        SettingsClearCerts => "settings.clear_certs",
        SettingsInsecureWarning => "settings.insecure_warning",
        SettingsTabDesc => "settings.tab_desc",
        SubHostsDesc => "sub.hosts_desc",
        SubSecurityDesc => "sub.security_desc",
        SubDisplayDesc => "sub.display_desc",
        SettingsSavedCount => "settings.saved_count" (fn settings_saved_count(count)),
        SettingsCertsCount => "settings.certs_count" (fn settings_certs_count(count)),
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked Command Palette translation keys contributed by `"pawsh.vnc"`.
    pub catalog VncCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryVnc => "category.vnc",
        ConnectTitle => "pawsh.vnc.open_connect.title",
        ConnectDesc => "pawsh.vnc.open_connect.desc",
        SettingsTitle => "pawsh.vnc.settings.title",
        SettingsDesc => "pawsh.vnc.settings.desc",
    }
}

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(VncKey::BUNDLES, VncCmdKey::BUNDLES);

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
