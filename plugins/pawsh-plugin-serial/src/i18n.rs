//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.serial`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "serial",
    Locale::En,
    &[
        ("panel.title", "Serial Port Connection"),
        (
            "panel.subtitle",
            "Connect to COM / USB-UART devices, configure framing, and manage saved serial profiles.",
        ),
        ("panel.sec_discovered", "DISCOVERED PORTS"),
        ("panel.refresh", "Refresh"),
        (
            "panel.no_ports",
            "No serial ports detected. Enter a device path manually below.",
        ),
        ("panel.sec_connection", "PORT & LINE PARAMETERS"),
        ("panel.field_name", "Profile Name (optional)"),
        (
            "panel.placeholder_name",
            "e.g. ESP32 Console or Router UART",
        ),
        ("panel.field_port", "Port Path *"),
        ("panel.placeholder_port", "COM3 or /dev/ttyUSB0"),
        ("panel.field_baud", "Baud Rate"),
        ("panel.placeholder_baud", "115200"),
        ("panel.field_data_bits", "Data Bits"),
        ("panel.field_stop_bits", "Stop Bits"),
        ("panel.field_parity", "Parity"),
        ("panel.parity_none", "None"),
        ("panel.parity_odd", "Odd"),
        ("panel.parity_even", "Even"),
        ("panel.field_flow", "Flow Control"),
        ("panel.flow_none", "None"),
        ("panel.flow_hardware", "RTS / CTS"),
        ("panel.flow_software", "XON / XOFF"),
        ("panel.field_line_ending", "Line Ending"),
        ("panel.sec_signals", "SIGNALS & MONITOR OPTIONS"),
        ("panel.dtr_on_open", "Assert DTR on open"),
        ("panel.rts_on_open", "Assert RTS on open"),
        ("panel.hex_view", "Hex View (canonical hex+ASCII dump)"),
        ("panel.local_echo", "Local Echo"),
        ("panel.sec_saved", "SAVED SERIAL PROFILES"),
        ("panel.no_saved", "No saved serial profiles yet."),
        ("panel.btn_save", "Save Profile"),
        ("panel.btn_connect", "Connect"),
        ("panel.btn_cancel", "Cancel"),
        ("panel.btn_edit", "Edit"),
        ("panel.btn_delete", "Delete"),
        ("panel.err_port_required", "Serial port path is required."),
        (
            "panel.err_baud_invalid",
            "Baud rate must be between 50 and 12000000.",
        ),
        ("panel.footer_hint", "Tab next field · ↵ Connect"),
        ("bar.hex_view", "HEX View"),
        ("bar.dtr", "DTR"),
        ("bar.rts", "RTS"),
        ("bar.echo", "Echo"),
        ("bar.break", "Break"),
        ("bar.hex_placeholder", "Hex bytes (e.g. AA 55 01 0D 0A)"),
        ("bar.send_hex", "Send Hex"),
        ("bar.hex_sent", "Sent {count} byte(s)"),
        (
            "hex_err_empty",
            "Enter at least one hex byte (e.g. AA 55 01).",
        ),
        (
            "hex_err_odd",
            "Hex token must have an even number of digits.",
        ),
        ("hex_err_char", "Input contains non-hexadecimal characters."),
        ("hex_err_token", "Invalid hexadecimal byte token."),
        ("status.hex_badge", "HEX"),
        ("status.dtr_on", "DTR:1"),
        ("status.dtr_off", "DTR:0"),
        ("status.rts_on", "RTS:1"),
        ("status.rts_off", "RTS:0"),
        ("qc.badge_port", "Serial Port"),
        ("qc.badge_saved", "Serial"),
        ("qc.badge_direct", "Direct Serial"),
        ("qc.connect_to", "Open Serial {port}"),
        ("settings.tab_label", "Serial"),
        ("settings.sec_defaults", "DEFAULT SERIAL PARAMETERS"),
        ("settings.sec_actions", "QUICK ACTIONS"),
        ("settings.default_baud", "Default Baud Rate"),
        ("settings.default_framing", "Default Data / Parity / Stop"),
        ("settings.default_flow", "Default Flow Control"),
        ("settings.default_dtr_title", "Assert DTR by Default"),
        (
            "settings.default_dtr_desc",
            "Set Data Terminal Ready high automatically when opening serial ports.",
        ),
        ("settings.default_rts_title", "Assert RTS by Default"),
        (
            "settings.default_rts_desc",
            "Set Request To Send high automatically when hardware flow control is disabled.",
        ),
        ("settings.default_hex_title", "Enable Hex View by Default"),
        (
            "settings.default_hex_desc",
            "Format incoming raw bytes as canonical hex+ASCII dump rows on new serial sessions.",
        ),
        ("settings.open_panel", "Open Serial Connection Panel"),
        ("tooltip.close", "Close"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "serial",
    Locale::ZhCn,
    &[
        ("panel.title", "串口连接"),
        (
            "panel.subtitle",
            "连接 COM / USB-UART 串口设备，配置波特率与帧参数，并管理已保存的串口配置。",
        ),
        ("panel.sec_discovered", "已发现的串口"),
        ("panel.refresh", "刷新"),
        (
            "panel.no_ports",
            "未检测到串口设备，请在下方手动输入设备路径。",
        ),
        ("panel.sec_connection", "端口与通信参数"),
        ("panel.field_name", "配置名称（可选）"),
        (
            "panel.placeholder_name",
            "例如 ESP32 调试串口或路由器 Console",
        ),
        ("panel.field_port", "端口路径 *"),
        ("panel.placeholder_port", "COM3 或 /dev/ttyUSB0"),
        ("panel.field_baud", "波特率"),
        ("panel.placeholder_baud", "115200"),
        ("panel.field_data_bits", "数据位"),
        ("panel.field_stop_bits", "停止位"),
        ("panel.field_parity", "校验位"),
        ("panel.parity_none", "无"),
        ("panel.parity_odd", "奇校验"),
        ("panel.parity_even", "偶校验"),
        ("panel.field_flow", "流控"),
        ("panel.flow_none", "无"),
        ("panel.flow_hardware", "硬件 RTS/CTS"),
        ("panel.flow_software", "软件 XON/XOFF"),
        ("panel.field_line_ending", "换行符"),
        ("panel.sec_signals", "控制信号与监视模式"),
        ("panel.dtr_on_open", "打开端口时拉高 DTR"),
        ("panel.rts_on_open", "打开端口时拉高 RTS"),
        ("panel.hex_view", "十六进制显示（标准 Hex+ASCII 视图）"),
        ("panel.local_echo", "本地回显"),
        ("panel.sec_saved", "已保存的串口配置"),
        ("panel.no_saved", "暂无已保存的串口配置。"),
        ("panel.btn_save", "保存配置"),
        ("panel.btn_connect", "连接"),
        ("panel.btn_cancel", "取消"),
        ("panel.btn_edit", "编辑"),
        ("panel.btn_delete", "删除"),
        ("panel.err_port_required", "请输入串口设备路径。"),
        (
            "panel.err_baud_invalid",
            "波特率必须在 50 至 12000000 之间。",
        ),
        ("panel.footer_hint", "Tab 切换字段 · ↵ 连接"),
        ("bar.hex_view", "HEX 视图"),
        ("bar.dtr", "DTR"),
        ("bar.rts", "RTS"),
        ("bar.echo", "回显"),
        ("bar.break", "中断"),
        (
            "bar.hex_placeholder",
            "输入十六进制字节（如 AA 55 01 0D 0A）",
        ),
        ("bar.send_hex", "发送 Hex"),
        ("bar.hex_sent", "已发送 {count} 字节"),
        (
            "hex_err_empty",
            "请至少输入一个十六进制字节（如 AA 55 01）。",
        ),
        ("hex_err_odd", "十六进制字段必须包含偶数个字符。"),
        ("hex_err_char", "输入包含非法的十六进制字符。"),
        ("hex_err_token", "无效的十六进制字节格式。"),
        ("status.hex_badge", "HEX"),
        ("status.dtr_on", "DTR:1"),
        ("status.dtr_off", "DTR:0"),
        ("status.rts_on", "RTS:1"),
        ("status.rts_off", "RTS:0"),
        ("qc.badge_port", "本地串口"),
        ("qc.badge_saved", "串口配置"),
        ("qc.badge_direct", "直连串口"),
        ("qc.connect_to", "打开串口 {port}"),
        ("settings.tab_label", "串口"),
        ("settings.sec_defaults", "默认串口参数"),
        ("settings.sec_actions", "快捷操作"),
        ("settings.default_baud", "默认波特率"),
        ("settings.default_framing", "默认数据位 / 校验 / 停止位"),
        ("settings.default_flow", "默认流控"),
        ("settings.default_dtr_title", "默认拉高 DTR 信号"),
        (
            "settings.default_dtr_desc",
            "打开串口时自动置位数据终端就绪（DTR）信号。",
        ),
        ("settings.default_rts_title", "默认拉高 RTS 信号"),
        (
            "settings.default_rts_desc",
            "未启用硬件流控时，打开串口自动置位请求发送（RTS）信号。",
        ),
        ("settings.default_hex_title", "默认开启十六进制显示"),
        (
            "settings.default_hex_desc",
            "新建串口会话时自动将接收字节格式化为标准 Hex+ASCII 调试行。",
        ),
        ("settings.open_panel", "打开串口连接面板"),
        ("tooltip.close", "关闭"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.serial", "Serial"),
        ("pawsh.serial.open_panel.title", "Serial Port Connection"),
        (
            "pawsh.serial.open_panel.desc",
            "Open the Serial Port connection & saved profiles panel",
        ),
        (
            "pawsh.serial.toggle_hex_mode.title",
            "Serial: Toggle Hex Display Mode",
        ),
        (
            "pawsh.serial.toggle_hex_mode.desc",
            "Toggle canonical Hex+ASCII display on the active serial session",
        ),
        ("pawsh.serial.toggle_dtr.title", "Serial: Toggle DTR Signal"),
        (
            "pawsh.serial.toggle_dtr.desc",
            "Toggle the live Data Terminal Ready (DTR) line on the active serial session",
        ),
        ("pawsh.serial.toggle_rts.title", "Serial: Toggle RTS Signal"),
        (
            "pawsh.serial.toggle_rts.desc",
            "Toggle the live Request To Send (RTS) line on the active serial session",
        ),
        (
            "pawsh.serial.refresh_ports.title",
            "Serial: Refresh Local Ports",
        ),
        (
            "pawsh.serial.refresh_ports.desc",
            "Rescan OS COM / tty serial ports",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.serial", "串口"),
        ("pawsh.serial.open_panel.title", "打开串口连接面板"),
        (
            "pawsh.serial.open_panel.desc",
            "打开串口设备连接与配置管理面板",
        ),
        (
            "pawsh.serial.toggle_hex_mode.title",
            "串口：切换十六进制显示",
        ),
        (
            "pawsh.serial.toggle_hex_mode.desc",
            "在当前串口会话中开启或关闭 Hex+ASCII 十六进制视图",
        ),
        ("pawsh.serial.toggle_dtr.title", "串口：切换 DTR 信号"),
        (
            "pawsh.serial.toggle_dtr.desc",
            "实时切换当前串口会话的 DTR（数据终端就绪）控制线电平",
        ),
        ("pawsh.serial.toggle_rts.title", "串口：切换 RTS 信号"),
        (
            "pawsh.serial.toggle_rts.desc",
            "实时切换当前串口会话的 RTS（请求发送）控制线电平",
        ),
        ("pawsh.serial.refresh_ports.title", "串口：刷新本地端口列表"),
        (
            "pawsh.serial.refresh_ports.desc",
            "重新扫描系统 COM / tty 串口设备",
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
        assert_eq!(en_keys, zh_keys, "serial EN/ZH bundle keys must match 1:1");
        assert_eq!(
            en_keys.len(),
            BUNDLE_EN.entries.len(),
            "serial EN bundle must not contain duplicate keys"
        );
        assert_eq!(
            zh_keys.len(),
            BUNDLE_ZH_CN.entries.len(),
            "serial ZH bundle must not contain duplicate keys"
        );
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "serial cmd EN/ZH keys must match 1:1");
        assert_eq!(cmd_en.len(), CMD_BUNDLE_EN.entries.len());
        assert_eq!(cmd_zh.len(), CMD_BUNDLE_ZH_CN.entries.len());
        assert!(CMD_BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(CMD_BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));
    }
}
