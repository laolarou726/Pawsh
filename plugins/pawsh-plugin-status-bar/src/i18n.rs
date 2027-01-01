//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.status_bar`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI translation keys for `pawsh.status_bar` (`status_bar.*`).
    pub catalog StatusBarKey (namespace = "status_bar", catalog = "status_bar") {
        NoSession => "no_session",
        SettingsTooltip => "settings_tooltip",
        ResetZoomTooltip => "reset_zoom_tooltip",
        ProgressBusyLabel => "progress.busy_label",
        ProgressErrorLabel => "progress.error_label",
        ProgressPausedLabel => "progress.paused_label",
        ProgressTooltipNormal => "progress.tooltip.normal" (fn progress_tooltip_normal(pct)),
        ProgressTooltipNormalUnknown => "progress.tooltip.normal_unknown",
        ProgressTooltipError => "progress.tooltip.error" (fn progress_tooltip_error(pct)),
        ProgressTooltipErrorUnknown => "progress.tooltip.error_unknown",
        ProgressTooltipIndeterminate => "progress.tooltip.indeterminate",
        ProgressTooltipPaused => "progress.tooltip.paused" (fn progress_tooltip_paused(pct)),
        ProgressTooltipPausedUnknown => "progress.tooltip.paused_unknown",
        ActionReconnect => "action.reconnect",
        ActionReconnectNow => "action.reconnect_now",
        ActionRestart => "action.restart",

        // Settings tab
        SettingsTabLabel => "settings.tab_label",
        SettingsTabDesc => "settings.tab_desc",
        SettingsSecGeneral => "settings.sec_general",
        SettingsVisibleTitle => "settings.visible_title",
        SettingsVisibleDesc => "settings.visible_desc",
        SettingsSecConnInfo => "settings.sec_conn_info",
        SettingsConnEnabledTitle => "settings.conn_enabled_title",
        SettingsConnEnabledDesc => "settings.conn_enabled_desc",
        SettingsConnKexTitle => "settings.conn_kex_title",
        SettingsConnCipherTitle => "settings.conn_cipher_title",
        SettingsConnMacTitle => "settings.conn_mac_title",
        SettingsConnHostKeyTitle => "settings.conn_host_key_title",
        SettingsConnCompactTitle => "settings.conn_compact_title",
        SettingsConnCompactDesc => "settings.conn_compact_desc",
        SettingsConnLocalTitle => "settings.conn_local_title",
        SettingsConnLocalDesc => "settings.conn_local_desc",

        // Connection technical info pill & popover
        ConnInfoPopoverTitle => "conn_info.popover_title",
        ConnInfoTooltip => "conn_info.tooltip" (fn conn_info_tooltip(protocol, level, summary)),
        ConnInfoClose => "conn_info.close",
        ConnInfoCopyDetails => "conn_info.copy_details",
        ConnInfoCopied => "conn_info.copied",
        ConnInfoOpenSettings => "conn_info.open_settings",

        ConnInfoLevelPq => "conn_info.level.pq",
        ConnInfoLevelModern => "conn_info.level.modern",
        ConnInfoLevelLegacy => "conn_info.level.legacy",
        ConnInfoLevelInsecure => "conn_info.level.insecure",
        ConnInfoLevelLocal => "conn_info.level.local",
        ConnInfoLevelPqShort => "conn_info.level.pq_short",
        ConnInfoLevelModernShort => "conn_info.level.modern_short",
        ConnInfoLevelLegacyShort => "conn_info.level.legacy_short",
        ConnInfoLevelInsecureShort => "conn_info.level.insecure_short",
        ConnInfoLevelLocalShort => "conn_info.level.local_short",

        ConnInfoWarnWeakKex => "conn_info.warn.weak_kex",
        ConnInfoWarnWeakCipher => "conn_info.warn.weak_cipher",
        ConnInfoWarnWeakMac => "conn_info.warn.weak_mac",
        ConnInfoWarnWeakHostKey => "conn_info.warn.weak_host_key",
        ConnInfoWarnPlaintext => "conn_info.warn.plaintext",
        ConnInfoWarnNoKex => "conn_info.warn.no_kex",
        ConnInfoWarnNoMac => "conn_info.warn.no_mac",
        ConnInfoWarnLegacyProtocol => "conn_info.warn.legacy_protocol",

        ConnInfoRowProtocol => "conn_info.row.protocol",
        ConnInfoRowEndpoint => "conn_info.row.endpoint",
        ConnInfoRowTransport => "conn_info.row.transport",
        ConnInfoRowServer => "conn_info.row.server",
        ConnInfoRowKex => "conn_info.row.kex",
        ConnInfoRowCipher => "conn_info.row.cipher",
        ConnInfoRowMac => "conn_info.row.mac",
        ConnInfoRowHostKey => "conn_info.row.host_key",
        ConnInfoRowCompression => "conn_info.row.compression",
        ConnInfoRowStrictKex => "conn_info.row.strict_kex",
        ConnInfoRowRekeys => "conn_info.row.rekeys",
        ConnInfoRowTlsVersion => "conn_info.row.tls_version",
        ConnInfoRowTlsCipher => "conn_info.row.tls_cipher",
        ConnInfoRowAuthScheme => "conn_info.row.auth_scheme",
        ConnInfoRowCodec => "conn_info.row.codec",
        ConnInfoRowResolution => "conn_info.row.resolution",
        ConnInfoRowTunnel => "conn_info.row.tunnel",
        ConnInfoRowGateway => "conn_info.row.gateway",
        ConnInfoRowPort => "conn_info.row.port",
        ConnInfoRowBaudRate => "conn_info.row.baud_rate",
        ConnInfoRowFraming => "conn_info.row.framing",
        ConnInfoRowFlowControl => "conn_info.row.flow_control",
        ConnInfoRowUdpPort => "conn_info.row.udp_port",
        ConnInfoRowPrediction => "conn_info.row.prediction",
        ConnInfoRowOptions => "conn_info.row.options",
        ConnInfoRowLineEnding => "conn_info.row.line_ending",
        ConnInfoRowLocalEcho => "conn_info.row.local_echo",
        ConnInfoRowRuntime => "conn_info.row.runtime",
        ConnInfoRowTarget => "conn_info.row.target",
        ConnInfoRowNamespace => "conn_info.row.namespace",
        ConnInfoRowShell => "conn_info.row.shell",
        ConnInfoRowTerm => "conn_info.row.term",
        ConnInfoRowEncoding => "conn_info.row.encoding",
        ConnInfoRowSessionName => "conn_info.row.session_name",
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.status_bar` (`cmd.*`).
    pub catalog StatusBarCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "status_bar.toggle.title",
        ToggleDesc => "status_bar.toggle.desc",
        ConnInfoToggleTitle => "status_bar.toggle_connection_info.title",
        ConnInfoToggleDesc => "status_bar.toggle_connection_info.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = StatusBarKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = StatusBarKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = StatusBarCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = StatusBarCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(StatusBarKey::BUNDLES, StatusBarCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_bar_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(StatusBarKey);
        pawsh_core::assert_catalog_valid!(StatusBarCmdKey);
    }
}
