//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.telnet`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"telnet"` namespace.
    pub catalog TelnetKey (namespace = "telnet", catalog = "telnet") {
        DialogTitle => "dialog.title",
        DialogTitleEdit => "dialog.title_edit",
        DialogModeTelnet => "dialog.mode_telnet",
        DialogModeRawTcp => "dialog.mode_raw_tcp",
        DialogSecTarget => "dialog.sec_target",
        DialogFieldName => "dialog.field_name",
        DialogPlaceholderName => "dialog.placeholder_name",
        DialogFieldHost => "dialog.field_host",
        DialogPlaceholderHost => "dialog.placeholder_host",
        DialogFieldPort => "dialog.field_port",
        DialogFieldTermType => "dialog.field_term_type",
        DialogFieldTimeout => "dialog.field_timeout",
        DialogFieldKeepalive => "dialog.field_keepalive",
        DialogFieldLocalEcho => "dialog.field_local_echo",
        DialogEchoAuto => "dialog.echo_auto",
        DialogEchoOn => "dialog.echo_on",
        DialogEchoOff => "dialog.echo_off",
        DialogFieldEol => "dialog.field_eol",
        DialogHexView => "dialog.hex_view",
        DialogSecSaved => "dialog.sec_saved",
        DialogNoSaved => "dialog.no_saved",
        DialogBtnSave => "dialog.btn_save",
        DialogBtnUpdate => "dialog.btn_update",
        DialogBtnNew => "dialog.btn_new",
        DialogBtnConnect => "dialog.btn_connect",
        DialogBtnCancel => "dialog.btn_cancel",
        DialogBtnEdit => "dialog.btn_edit",
        DialogBtnDelete => "dialog.btn_delete",
        DialogErrHostRequired => "dialog.err_host_required",
        DialogErrHostInvalid => "dialog.err_host_invalid",
        DialogErrPortInvalid => "dialog.err_port_invalid",
        DialogFooterHint => "dialog.footer_hint",
        BarModeTelnet => "bar.mode_telnet",
        BarModeRawTcp => "bar.mode_raw_tcp",
        BarEchoAuto => "bar.echo_auto",
        BarEchoOn => "bar.echo_on",
        BarEchoOff => "bar.echo_off",
        BarHexView => "bar.hex_view",
        BarSendBreak => "bar.send_break",
        BarSendAyt => "bar.send_ayt",
        BarHexPlaceholder => "bar.hex_placeholder",
        BarSendHex => "bar.send_hex",
        BarHexSent => "bar.hex_sent" (fn bar_hex_sent(count)),
        HexErrEmpty => "hex_err_empty",
        HexErrOdd => "hex_err_odd",
        HexErrChar => "hex_err_char",
        HexErrToken => "hex_err_token",
        StatusNaws => "status.naws",
        StatusSga => "status.sga",
        StatusRemoteEcho => "status.remote_echo",
        StatusHex => "status.hex",
        QcBadgeTelnet => "qc.badge_telnet",
        QcBadgeRawTcp => "qc.badge_raw_tcp",
        QcConnectTelnet => "qc.connect_telnet" (fn qc_connect_telnet(endpoint)),
        QcConnectTcp => "qc.connect_tcp" (fn qc_connect_tcp(endpoint)),
        SettingsTabLabel => "settings.tab_label",
        SettingsSecDefaults => "settings.sec_defaults",
        SettingsSecActions => "settings.sec_actions",
        SettingsTermType => "settings.term_type",
        SettingsLocalEcho => "settings.local_echo",
        SettingsLineEnding => "settings.line_ending",
        SettingsTimeout => "settings.timeout",
        SettingsKeepalive => "settings.keepalive",
        SettingsKeepaliveOff => "settings.keepalive_off",
        SettingsOpenTelnet => "settings.open_telnet",
        SettingsOpenRawTcp => "settings.open_raw_tcp",
        TooltipClose => "tooltip.close",
        SidebarSectionTitle => "sidebar.section_title",
        SidebarShortName => "sidebar.short_name",
        MenuNewTelnet => "menu.new_telnet",
        MenuNewTelnetDesc => "menu.new_telnet_desc",
        MenuNewRawTcp => "menu.new_raw_tcp",
        MenuNewRawTcpDesc => "menu.new_raw_tcp_desc",
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.telnet`.
    pub catalog TelnetCmdKey (namespace = "cmd", catalog = "cmd") {
        CategoryTelnet => "category.telnet",
        ConnectTitle => "pawsh.telnet.connect.title",
        ConnectDesc => "pawsh.telnet.connect.desc",
        ConnectRawTcpTitle => "pawsh.telnet.connect_raw_tcp.title",
        ConnectRawTcpDesc => "pawsh.telnet.connect_raw_tcp.desc",
        ToggleLocalEchoTitle => "pawsh.telnet.toggle_local_echo.title",
        ToggleLocalEchoDesc => "pawsh.telnet.toggle_local_echo.desc",
        ToggleHexModeTitle => "pawsh.telnet.toggle_hex_mode.title",
        ToggleHexModeDesc => "pawsh.telnet.toggle_hex_mode.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = TelnetKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = TelnetKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = TelnetCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TelnetCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(TelnetKey::BUNDLES, TelnetCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn telnet_catalogs_are_valid_and_support_cldr_plurals() {
        pawsh_core::assert_catalog_valid!(TelnetKey);
        pawsh_core::assert_catalog_valid!(TelnetCmdKey);

        assert_eq!(
            TelnetKey::bar_hex_sent(1usize).format_static(Locale::En),
            "Sent 1 byte"
        );
        assert_eq!(
            TelnetKey::bar_hex_sent(6usize).format_static(Locale::En),
            "Sent 6 bytes"
        );
        assert_eq!(
            TelnetKey::bar_hex_sent(6usize).format_static(Locale::ZhCn),
            "已发送 6 字节"
        );
    }
}
