//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.serial`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"serial"` namespace.
    pub catalog SerialKey (namespace = "serial") {
        PanelTitle => "panel.title" {
            en: "Serial Port Connection",
            zh_cn: "串口连接",
        },
        PanelTitleEdit => "panel.title_edit" {
            en: "Edit Serial Port Profile",
            zh_cn: "编辑串口配置",
        },
        PanelSecDiscovered => "panel.sec_discovered" {
            en: "DISCOVERED PORTS",
            zh_cn: "已发现的串口",
        },
        PanelRefresh => "panel.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        PanelNoPorts => "panel.no_ports" {
            en: "No serial ports detected.",
            zh_cn: "未检测到串口设备。",
        },
        PanelSecConnection => "panel.sec_connection" {
            en: "PORT & LINE PARAMETERS",
            zh_cn: "端口与通信参数",
        },
        PanelFieldName => "panel.field_name" {
            en: "Profile Name",
            zh_cn: "配置名称",
        },
        PanelPlaceholderName => "panel.placeholder_name" {
            en: "ESP32 Console",
            zh_cn: "例如：ESP32 调试串口",
        },
        PanelFieldPort => "panel.field_port" {
            en: "Port Path *",
            zh_cn: "端口路径 *",
        },
        PanelPlaceholderPort => "panel.placeholder_port" {
            en: "COM3 or /dev/ttyUSB0",
            zh_cn: "COM3 或 /dev/ttyUSB0",
        },
        PanelFieldBaud => "panel.field_baud" {
            en: "Baud Rate",
            zh_cn: "波特率",
        },
        PanelPlaceholderBaud => "panel.placeholder_baud" {
            en: "115200",
            zh_cn: "115200",
        },
        PanelFieldDataBits => "panel.field_data_bits" {
            en: "Data Bits",
            zh_cn: "数据位",
        },
        PanelFieldStopBits => "panel.field_stop_bits" {
            en: "Stop Bits",
            zh_cn: "停止位",
        },
        PanelFieldParity => "panel.field_parity" {
            en: "Parity",
            zh_cn: "校验位",
        },
        PanelParityNone => "panel.parity_none" {
            en: "None",
            zh_cn: "无",
        },
        PanelParityOdd => "panel.parity_odd" {
            en: "Odd",
            zh_cn: "奇校验",
        },
        PanelParityEven => "panel.parity_even" {
            en: "Even",
            zh_cn: "偶校验",
        },
        PanelFieldFlow => "panel.field_flow" {
            en: "Flow Control",
            zh_cn: "流控",
        },
        PanelFlowNone => "panel.flow_none" {
            en: "None",
            zh_cn: "无",
        },
        PanelFlowHardware => "panel.flow_hardware" {
            en: "RTS / CTS",
            zh_cn: "硬件 RTS/CTS",
        },
        PanelFlowSoftware => "panel.flow_software" {
            en: "XON / XOFF",
            zh_cn: "软件 XON/XOFF",
        },
        PanelFieldLineEnding => "panel.field_line_ending" {
            en: "Line Ending",
            zh_cn: "换行符",
        },
        PanelSecSignals => "panel.sec_signals" {
            en: "SIGNALS & MONITOR OPTIONS",
            zh_cn: "控制信号与监视模式",
        },
        PanelDtrOnOpen => "panel.dtr_on_open" {
            en: "Assert DTR on open",
            zh_cn: "打开端口时拉高 DTR",
        },
        PanelRtsOnOpen => "panel.rts_on_open" {
            en: "Assert RTS on open",
            zh_cn: "打开端口时拉高 RTS",
        },
        PanelHexView => "panel.hex_view" {
            en: "Hex View",
            zh_cn: "十六进制显示",
        },
        PanelLocalEcho => "panel.local_echo" {
            en: "Local Echo",
            zh_cn: "本地回显",
        },
        PanelSecSaved => "panel.sec_saved" {
            en: "SAVED SERIAL PROFILES",
            zh_cn: "已保存的串口配置",
        },
        PanelNoSaved => "panel.no_saved" {
            en: "No saved serial profiles yet.",
            zh_cn: "暂无已保存的串口配置。",
        },
        PanelBtnSave => "panel.btn_save" {
            en: "Save Profile",
            zh_cn: "保存配置",
        },
        PanelBtnUpdate => "panel.btn_update" {
            en: "Save Changes",
            zh_cn: "保存修改",
        },
        PanelBtnNew => "panel.btn_new" {
            en: "New",
            zh_cn: "新建",
        },
        PanelBtnConnect => "panel.btn_connect" {
            en: "Connect",
            zh_cn: "连接",
        },
        PanelBtnCancel => "panel.btn_cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        PanelBtnEdit => "panel.btn_edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        PanelBtnDelete => "panel.btn_delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        PanelErrPortRequired => "panel.err_port_required" {
            en: "Serial port path is required.",
            zh_cn: "请输入串口设备路径。",
        },
        PanelErrBaudInvalid => "panel.err_baud_invalid" {
            en: "Baud rate must be between 50 and 12000000.",
            zh_cn: "波特率必须在 50 至 12000000 之间。",
        },
        PanelFooterHint => "panel.footer_hint" {
            en: "Tab next field · ↵ Connect",
            zh_cn: "Tab 切换字段 · ↵ 连接",
        },
        BarHexView => "bar.hex_view" {
            en: "HEX View",
            zh_cn: "HEX 视图",
        },
        BarDtr => "bar.dtr" {
            en: "DTR",
            zh_cn: "DTR",
        },
        BarRts => "bar.rts" {
            en: "RTS",
            zh_cn: "RTS",
        },
        BarEcho => "bar.echo" {
            en: "Echo",
            zh_cn: "回显",
        },
        BarBreak => "bar.break" {
            en: "Break",
            zh_cn: "中断",
        },
        BarHexPlaceholder => "bar.hex_placeholder" {
            en: "Hex bytes (AA 55 01…)",
            zh_cn: "十六进制字节（AA 55 01…）",
        },
        BarSendHex => "bar.send_hex" {
            en: "Send Hex",
            zh_cn: "发送 Hex",
        },
        BarHexSent => "bar.hex_sent" (fn bar_hex_sent(count)) {
            en: "Sent {count, plural, one {# byte} other {# bytes}}",
            zh_cn: "已发送 {count} 字节",
        },
        HexErrEmpty => "hex_err_empty" {
            en: "Enter at least one hex byte.",
            zh_cn: "请至少输入一个十六进制字节。",
        },
        HexErrOdd => "hex_err_odd" {
            en: "Hex token must have an even number of digits.",
            zh_cn: "十六进制字段必须包含偶数个字符。",
        },
        HexErrChar => "hex_err_char" {
            en: "Input contains non-hexadecimal characters.",
            zh_cn: "输入包含非法的十六进制字符。",
        },
        HexErrToken => "hex_err_token" {
            en: "Invalid hexadecimal byte token.",
            zh_cn: "无效的十六进制字节格式。",
        },
        StatusHexBadge => "status.hex_badge" {
            en: "HEX",
            zh_cn: "HEX",
        },
        StatusDtrOn => "status.dtr_on" {
            en: "DTR:1",
            zh_cn: "DTR:1",
        },
        StatusDtrOff => "status.dtr_off" {
            en: "DTR:0",
            zh_cn: "DTR:0",
        },
        StatusRtsOn => "status.rts_on" {
            en: "RTS:1",
            zh_cn: "RTS:1",
        },
        StatusRtsOff => "status.rts_off" {
            en: "RTS:0",
            zh_cn: "RTS:0",
        },
        QcBadgePort => "qc.badge_port" {
            en: "Serial Port",
            zh_cn: "本地串口",
        },
        QcBadgeSaved => "qc.badge_saved" {
            en: "Serial",
            zh_cn: "串口配置",
        },
        QcBadgeDirect => "qc.badge_direct" {
            en: "Direct Serial",
            zh_cn: "直连串口",
        },
        QcConnectTo => "qc.connect_to" (fn qc_connect_to(port)) {
            en: "Open Serial {port}",
            zh_cn: "打开串口 {port}",
        },
        SettingsTabLabel => "settings.tab_label" {
            en: "Serial",
            zh_cn: "串口",
        },
        SettingsSecDefaults => "settings.sec_defaults" {
            en: "DEFAULTS",
            zh_cn: "默认参数",
        },
        SettingsSecActions => "settings.sec_actions" {
            en: "QUICK ACTIONS",
            zh_cn: "快捷操作",
        },
        SettingsDefaultBaud => "settings.default_baud" {
            en: "Baud Rate",
            zh_cn: "波特率",
        },
        SettingsDefaultFlow => "settings.default_flow" {
            en: "Flow Control",
            zh_cn: "流控",
        },
        SettingsDefaultDtrTitle => "settings.default_dtr_title" {
            en: "Assert DTR",
            zh_cn: "拉高 DTR 信号",
        },
        SettingsDefaultRtsTitle => "settings.default_rts_title" {
            en: "Assert RTS",
            zh_cn: "拉高 RTS 信号",
        },
        SettingsDefaultRtsDesc => "settings.default_rts_desc" {
            en: "Only when hardware flow control is disabled.",
            zh_cn: "仅在未启用硬件流控时生效。",
        },
        SettingsDefaultHexTitle => "settings.default_hex_title" {
            en: "Hex View",
            zh_cn: "十六进制显示",
        },
        SettingsOpenPanel => "settings.open_panel" {
            en: "New Serial Connection",
            zh_cn: "新建串口连接",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        SidebarSectionTitle => "sidebar.section_title" {
            en: "Serial Ports",
            zh_cn: "串口设备",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "Serial",
            zh_cn: "串口",
        },
        MenuNewSerial => "menu.new_serial" {
            en: "Serial Port",
            zh_cn: "串口连接",
        },
        MenuNewSerialDesc => "menu.new_serial_desc" {
            en: "Connect to COM / tty UART device",
            zh_cn: "连接本地 COM / tty 串口设备",
        },
        // Serial XMODEM / XMODEM-1K / YMODEM file transfer controls & status
        XferBtnSend => "xfer.btn_send" {
            en: "Send File",
            zh_cn: "发送文件",
        },
        XferBtnReceive => "xfer.btn_receive" {
            en: "Receive",
            zh_cn: "接收文件",
        },
        XferCancel => "xfer.cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        XferDirSend => "xfer.dir_send" {
            en: "Send",
            zh_cn: "发送",
        },
        XferDirReceive => "xfer.dir_receive" {
            en: "Receive",
            zh_cn: "接收",
        },
        XferEtaLabel => "xfer.eta_label" {
            en: "ETA",
            zh_cn: "预计剩余",
        },
        XferPickerSendPrompt => "xfer.picker_send_prompt" {
            en: "Select file(s) to send over serial",
            zh_cn: "选择要通过串口发送的文件",
        },
        XferPickerRecvDirPrompt => "xfer.picker_recv_dir_prompt" {
            en: "Choose destination folder for YMODEM receive",
            zh_cn: "选择 YMODEM 接收保存目录",
        },
        XferStatusCompleted => "xfer.status_completed" (fn xfer_status_completed(proto, files, size)) {
            en: "{proto}: {files, plural, one {# file} other {# files}}, {size}",
            zh_cn: "{proto}：已完成 {files} 个文件（{size}）",
        },
        XferStatusCancelled => "xfer.status_cancelled" (fn xfer_status_cancelled(proto)) {
            en: "{proto}: Cancelled",
            zh_cn: "{proto}：已取消",
        },
        XferStatusFailed => "xfer.status_failed" (fn xfer_status_failed(proto, error)) {
            en: "{proto} failed: {error}",
            zh_cn: "{proto} 传输失败：{error}",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.serial`.
    pub catalog SerialCmdKey (namespace = "cmd") {
        CategorySerial => "category.serial" {
            en: "Serial",
            zh_cn: "串口",
        },
        OpenPanelTitle => "pawsh.serial.open_panel.title" {
            en: "Serial Port Connection",
            zh_cn: "打开串口连接面板",
        },
        OpenPanelDesc => "pawsh.serial.open_panel.desc" {
            en: "Connect to a serial port or saved profile",
            zh_cn: "连接串口设备或管理已保存配置",
        },
        ToggleHexModeTitle => "pawsh.serial.toggle_hex_mode.title" {
            en: "Serial: Toggle Hex Display Mode",
            zh_cn: "串口：切换十六进制显示",
        },
        ToggleHexModeDesc => "pawsh.serial.toggle_hex_mode.desc" {
            en: "Toggle Hex+ASCII display on the active session",
            zh_cn: "切换当前串口会话的 Hex+ASCII 视图",
        },
        ToggleDtrTitle => "pawsh.serial.toggle_dtr.title" {
            en: "Serial: Toggle DTR Signal",
            zh_cn: "串口：切换 DTR 信号",
        },
        ToggleDtrDesc => "pawsh.serial.toggle_dtr.desc" {
            en: "Toggle the DTR line on the active session",
            zh_cn: "切换当前串口会话的 DTR 控制线",
        },
        ToggleRtsTitle => "pawsh.serial.toggle_rts.title" {
            en: "Serial: Toggle RTS Signal",
            zh_cn: "串口：切换 RTS 信号",
        },
        ToggleRtsDesc => "pawsh.serial.toggle_rts.desc" {
            en: "Toggle the RTS line on the active session",
            zh_cn: "切换当前串口会话的 RTS 控制线",
        },
        RefreshPortsTitle => "pawsh.serial.refresh_ports.title" {
            en: "Serial: Refresh Local Ports",
            zh_cn: "串口：刷新本地端口列表",
        },
        RefreshPortsDesc => "pawsh.serial.refresh_ports.desc" {
            en: "Rescan OS COM / tty serial ports",
            zh_cn: "重新扫描系统 COM / tty 串口设备",
        },
        CancelTransferTitle => "pawsh.serial.cancel_transfer.title" {
            en: "Serial: Cancel Active File Transfer",
            zh_cn: "串口：取消当前文件传输",
        },
        CancelTransferDesc => "pawsh.serial.cancel_transfer.desc" {
            en: "Abort active XMODEM, XMODEM-1K, or YMODEM transfer on the active serial session",
            zh_cn: "中止当前串口会话中正在进行的 XMODEM / XMODEM-1K / YMODEM 传输",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = SerialKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = SerialKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = SerialCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = SerialCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    SerialKey::BUNDLE_EN,
    SerialKey::BUNDLE_ZH_CN,
    SerialCmdKey::BUNDLE_EN,
    SerialCmdKey::BUNDLE_ZH_CN,
];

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
