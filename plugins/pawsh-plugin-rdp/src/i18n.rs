//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `"pawsh.rdp"`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"rdp"` namespace.
    pub catalog RdpKey (namespace = "rdp", catalog = "rdp") {
        // --- Sidebar & Quick Connect ---
        SidebarSectionTitle => "sidebar.section_title",
        SidebarShortName => "sidebar.short_name",
        MenuNewRdp => "menu.new_rdp",
        MenuNewRdpDesc => "menu.new_rdp_desc",
        QcBadgeRdp => "qc.badge_rdp",
        QcConnectRdp => "qc.connect_rdp" (fn qc_connect_rdp(endpoint)),

        // --- Connect / Profile Modal ---
        DialogTitle => "dialog.title",
        DialogTitleEdit => "dialog.title_edit",
        DialogSecTarget => "dialog.sec_target",
        DialogSecSecurity => "dialog.sec_security",
        DialogSecDisplay => "dialog.sec_display",
        DialogSecPerf => "dialog.sec_perf",
        DialogSecInput => "dialog.sec_input",
        DialogSecDrive => "dialog.sec_drive",
        DialogSecGateway => "dialog.sec_gateway",
        DialogSecSaved => "dialog.sec_saved",
        DialogNoSaved => "dialog.no_saved",
        DialogFieldName => "dialog.field_name",
        DialogPlaceholderName => "dialog.placeholder_name",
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
        NoticeDriveRedirectSkipped => "notice.drive_redirect_skipped" (fn notice_drive_redirect_skipped(detail)),
        NoticeGatewayKeychainLoadFailed => "notice.gateway_keychain_load_failed" (fn notice_gateway_keychain_load_failed(detail)),
        NoticeGatewayKeychainSaveFailed => "notice.gateway_keychain_save_failed" (fn notice_gateway_keychain_save_failed(detail)),
        DialogFieldHost => "dialog.field_host",
        DialogPlaceholderHost => "dialog.placeholder_host",
        DialogFieldPort => "dialog.field_port",
        DialogFieldUsername => "dialog.field_username",
        DialogPlaceholderUsername => "dialog.placeholder_username",
        DialogFieldDomain => "dialog.field_domain",
        DialogPlaceholderDomain => "dialog.placeholder_domain",
        DialogFieldPassword => "dialog.field_password",
        DialogPlaceholderPassword => "dialog.placeholder_password",
        DialogFieldSecurity => "dialog.field_security",
        DialogFieldCertPolicy => "dialog.field_cert_policy",
        DialogWarnAcceptInvalid => "dialog.warn_accept_invalid",
        DialogWarnStandardRdp => "dialog.warn_standard_rdp",
        DialogFieldResolution => "dialog.field_resolution",
        DialogFieldMonitorLayout => "dialog.field_monitor_layout",
        DialogFieldWidth => "dialog.field_width",
        DialogFieldHeight => "dialog.field_height",
        DialogFieldDpiScale => "dialog.field_dpi_scale",
        DialogFieldColorDepth => "dialog.field_color_depth",
        DialogFieldNetworkPreset => "dialog.field_network_preset",
        DialogFieldGraphics => "dialog.field_graphics",
        DialogFieldCompression => "dialog.field_compression",
        DialogFieldTargetFps => "dialog.field_target_fps",
        DialogFieldClipboard => "dialog.field_clipboard",
        DialogFieldAudio => "dialog.field_audio",
        DialogFieldKeyboard => "dialog.field_keyboard",
        DialogToggleViewOnly => "dialog.toggle_view_only",
        DialogToggleDriveEnabled => "dialog.toggle_drive_enabled",
        DialogFieldDrivePath => "dialog.field_drive_path",
        DialogPlaceholderDrivePath => "dialog.placeholder_drive_path",
        DialogFieldDriveShareName => "dialog.field_drive_share_name",
        DialogToggleDriveReadOnly => "dialog.toggle_drive_read_only",
        DialogDriveSandboxNote => "dialog.drive_sandbox_note",
        DialogToggleGatewayEnabled => "dialog.toggle_gateway_enabled",
        DialogFieldGatewayHost => "dialog.field_gateway_host",
        DialogPlaceholderGatewayHost => "dialog.placeholder_gateway_host",
        DialogFieldGatewayPort => "dialog.field_gateway_port",
        DialogFieldGatewayUsername => "dialog.field_gateway_username",
        DialogFieldGatewayDomain => "dialog.field_gateway_domain",
        DialogFieldGatewayPassword => "dialog.field_gateway_password",
        DialogPlaceholderGatewayPassword => "dialog.placeholder_gateway_password",
        DialogToggleGatewaySameCreds => "dialog.toggle_gateway_same_creds",
        DialogToggleGatewayBypassLocal => "dialog.toggle_gateway_bypass_local",
        DialogGatewayKeychainHint => "dialog.gateway_keychain_hint",
        DialogGatewayBadge => "dialog.gateway_badge",
        DialogToggleBitmapCache => "dialog.toggle_bitmap_cache",
        DialogToggleFontSmoothing => "dialog.toggle_font_smoothing",
        DialogToggleWallpaper => "dialog.toggle_wallpaper",
        DialogToggleFullWindowDrag => "dialog.toggle_full_window_drag",
        DialogToggleMenuAnim => "dialog.toggle_menu_anim",
        DialogToggleThemes => "dialog.toggle_themes",
        DialogToggleComposition => "dialog.toggle_composition",
        DialogBtnSave => "dialog.btn_save",
        DialogBtnUpdate => "dialog.btn_update",
        DialogBtnNew => "dialog.btn_new",
        DialogBtnConnect => "dialog.btn_connect",
        DialogFooterHint => "dialog.footer_hint",

        // --- Validation Errors ---
        ErrHostRequired => "err.host_required",
        ErrHostInvalid => "err.host_invalid",
        ErrPortInvalid => "err.port_invalid",
        ErrDimensionsInvalid => "err.dimensions_invalid",
        ErrDrivePathRequired => "err.drive_path_required",
        ErrGatewayHostRequired => "err.gateway_host_required",
        ErrGatewayPortInvalid => "err.gateway_port_invalid",
        ErrMonitorLayoutInvalid => "err.monitor_layout_invalid",

        // --- Enum Labels ---
        SecAuto => "sec.auto",
        SecNla => "sec.nla",
        SecTls => "sec.tls",
        SecStandard => "sec.standard",
        ClipBoth => "clip.both",
        ClipSend => "clip.send",
        ClipRecv => "clip.recv",
        ClipOff => "clip.off",
        CertTofu => "cert.tofu",
        CertStrict => "cert.strict",
        CertAcceptInvalid => "cert.accept_invalid",
        ResDynamic => "res.dynamic",
        ResCustom => "res.custom",
        PresetAuto => "preset.auto",
        PresetLan => "preset.lan",
        PresetBroadband => "preset.broadband",
        PresetLowBandwidth => "preset.low_bandwidth",
        PresetCustom => "preset.custom",
        GfxAutoEgfx => "gfx.auto_egfx",
        GfxFastPathRfx => "gfx.fastpath_rfx",
        GfxFastPathLegacy => "gfx.fastpath_legacy",
        AudioDisabled => "audio.disabled",
        AudioPlayLocal => "audio.play_local",
        AudioPlayOnServer => "audio.play_on_server",
        MonitorSingle => "monitor.single",
        MonitorDualHorizontal => "monitor.dual_horizontal",
        MonitorDualVertical => "monitor.dual_vertical",
        MonitorCustom => "monitor.custom",
        KbAuto => "kb.auto",
        KbScancode => "kb.scancode",
        KbUnicode => "kb.unicode",
        ReconnectAuto => "reconnect.auto",
        ReconnectManual => "reconnect.manual",
        ReconnectOff => "reconnect.off",

        // --- Interactive Prompts (Credentials & TLS TOFU) ---
        PromptCredTitle => "prompt.cred_title",
        PromptCredSubtitle => "prompt.cred_subtitle" (fn prompt_cred_subtitle(endpoint)),
        PromptTlsTitle => "prompt.tls_title",
        PromptTlsMismatchTitle => "prompt.tls_mismatch_title",
        PromptTlsFirstSeen => "prompt.tls_first_seen" (fn prompt_tls_first_seen(endpoint)),
        PromptTlsMismatchWarning => "prompt.tls_mismatch_warning" (fn prompt_tls_mismatch_warning(endpoint)),
        PromptTlsFingerprint => "prompt.tls_fingerprint",
        PromptTlsExpectedFingerprint => "prompt.tls_expected_fingerprint",
        PromptTlsReason => "prompt.tls_reason",
        PromptBtnTrustOnce => "prompt.btn_trust_once",
        PromptBtnTrustSave => "prompt.btn_trust_save",
        PromptBtnReject => "prompt.btn_reject",
        PromptTlsTimedOut => "prompt.tls_timed_out" (fn prompt_tls_timed_out(secs)),
        PromptCredTimedOut => "prompt.cred_timed_out" (fn prompt_cred_timed_out(secs)),

        // --- Live Session Controls (Drawer) ---
        LiveSecRdp => "live.sec_rdp",
        LiveBadge => "live.badge_live",
        ReconnectBadge => "live.badge_reconnect",
        LiveDpiScale => "live.dpi_scale",
        LiveDpiUnavailable => "live.dpi_unavailable",
        LiveSuperPassthrough => "live.super_passthrough",
        LiveServerCursor => "live.server_cursor",
        LiveSuppressHidden => "live.suppress_hidden",
        LiveAudioMuted => "live.audio_muted",
        LiveReconnectPolicy => "live.reconnect_policy",
        LiveQuickActions => "live.quick_actions",
        LiveReconnectNotice => "live.reconnect_notice",
        LiveSessionDiag => "live.session_diag",
        LiveDispReady => "live.disp_ready",
        LiveClipReady => "live.clip_ready",
        LiveEgfxActive => "live.egfx_active",
        LiveAudioReady => "live.audio_ready",
        LiveAudioMutedBadge => "live.audio_muted_badge",
        LiveDriveReady => "live.drive_ready",

        // --- Global Settings Tab ---
        SettingsTabLabel => "settings.tab_label",
        SettingsSecDefaults => "settings.sec_defaults",
        SettingsSecExperience => "settings.sec_experience",
        SettingsSecTrustedCerts => "settings.sec_trusted_certs",
        SettingsNoTrustedCerts => "settings.no_trusted_certs",
        SettingsSavedCount => "settings.saved_count" (fn settings_saved_count(count)),
        SettingsOpenConnect => "settings.open_connect",
        SettingsClearCerts => "settings.clear_certs",
        SettingsRevokeCert => "settings.revoke_cert",
        SettingsTabDesc => "settings.tab_desc",
        SubProfilesDesc => "sub.profiles_desc",
        SubSecurityTitle => "sub.security_title",
        SubSecurityDesc => "sub.security_desc",
        SubDisplayTitle => "sub.display_title",
        SubDisplayDesc => "sub.display_desc",
        SettingsCertsCount => "settings.certs_count" (fn settings_certs_count(count)),
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `"pawsh.rdp"`.
    pub catalog RdpCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryRdp => "category.rdp",
        OpenConnectTitle => "pawsh.rdp.open_connect.title",
        OpenConnectDesc => "pawsh.rdp.open_connect.desc",
        SettingsTitle => "pawsh.rdp.settings.title",
        SettingsDesc => "pawsh.rdp.settings.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = RdpKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = RdpKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = RdpCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = RdpCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(RdpKey::BUNDLES, RdpCmdKey::BUNDLES);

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
