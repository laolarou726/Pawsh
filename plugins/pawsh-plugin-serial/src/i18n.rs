//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.serial`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"serial"` namespace.
    pub catalog SerialKey (namespace = "serial", catalog = "serial") {
        PanelTitle => "panel.title",
        PanelTitleEdit => "panel.title_edit",
        PanelSecDiscovered => "panel.sec_discovered",
        PanelRefresh => "panel.refresh",
        PanelNoPorts => "panel.no_ports",
        PanelSecConnection => "panel.sec_connection",
        PanelFieldName => "panel.field_name",
        PanelPlaceholderName => "panel.placeholder_name",
        PanelFieldPort => "panel.field_port",
        PanelPlaceholderPort => "panel.placeholder_port",
        PanelFieldBaud => "panel.field_baud",
        PanelPlaceholderBaud => "panel.placeholder_baud",
        PanelFieldDataBits => "panel.field_data_bits",
        PanelFieldStopBits => "panel.field_stop_bits",
        PanelFieldParity => "panel.field_parity",
        PanelParityNone => "panel.parity_none",
        PanelParityOdd => "panel.parity_odd",
        PanelParityEven => "panel.parity_even",
        PanelFieldFlow => "panel.field_flow",
        PanelFlowNone => "panel.flow_none",
        PanelFlowHardware => "panel.flow_hardware",
        PanelFlowSoftware => "panel.flow_software",
        PanelFieldLineEnding => "panel.field_line_ending",
        PanelSecSignals => "panel.sec_signals",
        PanelDtrOnOpen => "panel.dtr_on_open",
        PanelRtsOnOpen => "panel.rts_on_open",
        PanelHexView => "panel.hex_view",
        PanelLocalEcho => "panel.local_echo",
        PanelSecSaved => "panel.sec_saved",
        PanelNoSaved => "panel.no_saved",
        PanelBtnSave => "panel.btn_save",
        PanelBtnUpdate => "panel.btn_update",
        PanelBtnNew => "panel.btn_new",
        PanelBtnConnect => "panel.btn_connect",
        PanelBtnCancel => "panel.btn_cancel",
        PanelBtnEdit => "panel.btn_edit",
        PanelBtnDelete => "panel.btn_delete",
        PanelErrPortRequired => "panel.err_port_required",
        PanelErrBaudInvalid => "panel.err_baud_invalid",
        PanelFooterHint => "panel.footer_hint",
        BarHexView => "bar.hex_view",
        BarDtr => "bar.dtr",
        BarRts => "bar.rts",
        BarEcho => "bar.echo",
        BarBreak => "bar.break",
        BarHexPlaceholder => "bar.hex_placeholder",
        BarSendHex => "bar.send_hex",
        BarHexSent => "bar.hex_sent" (fn bar_hex_sent(count)),
        HexErrEmpty => "hex_err_empty",
        HexErrOdd => "hex_err_odd",
        HexErrChar => "hex_err_char",
        HexErrToken => "hex_err_token",
        StatusHexBadge => "status.hex_badge",
        StatusDtrOn => "status.dtr_on",
        StatusDtrOff => "status.dtr_off",
        StatusRtsOn => "status.rts_on",
        StatusRtsOff => "status.rts_off",
        QcBadgePort => "qc.badge_port",
        QcBadgeSaved => "qc.badge_saved",
        QcBadgeDirect => "qc.badge_direct",
        QcConnectTo => "qc.connect_to" (fn qc_connect_to(port)),
        SettingsTabLabel => "settings.tab_label",
        SettingsSecDefaults => "settings.sec_defaults",
        SettingsSecActions => "settings.sec_actions",
        SettingsDefaultBaud => "settings.default_baud",
        SettingsDefaultFlow => "settings.default_flow",
        SettingsDefaultDtrTitle => "settings.default_dtr_title",
        SettingsDefaultRtsTitle => "settings.default_rts_title",
        SettingsDefaultRtsDesc => "settings.default_rts_desc",
        SettingsDefaultHexTitle => "settings.default_hex_title",
        SettingsOpenPanel => "settings.open_panel",
        TooltipClose => "tooltip.close",
        SidebarSectionTitle => "sidebar.section_title",
        SidebarShortName => "sidebar.short_name",
        MenuNewSerial => "menu.new_serial",
        MenuNewSerialDesc => "menu.new_serial_desc",

        // Serial XMODEM / XMODEM-1K / YMODEM file transfer controls & status
        XferBtnSend => "xfer.btn_send",
        XferBtnReceive => "xfer.btn_receive",
        XferCancel => "xfer.cancel",
        XferDirSend => "xfer.dir_send",
        XferDirReceive => "xfer.dir_receive",
        XferEtaLabel => "xfer.eta_label",
        XferPickerSendPrompt => "xfer.picker_send_prompt",
        XferPickerRecvDirPrompt => "xfer.picker_recv_dir_prompt",
        XferStatusCompleted => "xfer.status_completed" (fn xfer_status_completed(proto, files, size)),
        XferStatusCancelled => "xfer.status_cancelled" (fn xfer_status_cancelled(proto)),
        XferStatusFailed => "xfer.status_failed" (fn xfer_status_failed(proto, error)),
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.serial`.
    pub catalog SerialCmdKey (namespace = "cmd", catalog = "cmd") {
        CategorySerial => "category.serial",
        OpenPanelTitle => "pawsh.serial.open_panel.title",
        OpenPanelDesc => "pawsh.serial.open_panel.desc",
        ToggleHexModeTitle => "pawsh.serial.toggle_hex_mode.title",
        ToggleHexModeDesc => "pawsh.serial.toggle_hex_mode.desc",
        ToggleDtrTitle => "pawsh.serial.toggle_dtr.title",
        ToggleDtrDesc => "pawsh.serial.toggle_dtr.desc",
        ToggleRtsTitle => "pawsh.serial.toggle_rts.title",
        ToggleRtsDesc => "pawsh.serial.toggle_rts.desc",
        RefreshPortsTitle => "pawsh.serial.refresh_ports.title",
        RefreshPortsDesc => "pawsh.serial.refresh_ports.desc",
        CancelTransferTitle => "pawsh.serial.cancel_transfer.title",
        CancelTransferDesc => "pawsh.serial.cancel_transfer.desc",
    }
}

pub const BUNDLE_EN: TranslationBundle = SerialKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = SerialKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = SerialCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SerialCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(SerialKey::BUNDLES, SerialCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn serial_catalogs_are_valid_and_support_cldr_plurals() {
        pawsh_core::assert_catalog_valid!(SerialKey);
        pawsh_core::assert_catalog_valid!(SerialCmdKey);

        assert_eq!(
            SerialKey::bar_hex_sent(1usize).format_static(Locale::En),
            "Sent 1 byte"
        );
        assert_eq!(
            SerialKey::bar_hex_sent(4usize).format_static(Locale::En),
            "Sent 4 bytes"
        );
        assert_eq!(
            SerialKey::bar_hex_sent(4usize).format_static(Locale::ZhCn),
            "已发送 4 字节"
        );
    }
}
