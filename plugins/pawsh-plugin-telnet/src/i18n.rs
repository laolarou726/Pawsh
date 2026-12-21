//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.telnet`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "telnet",
    Locale::En,
    &[
        ("dialog.title", "Telnet & Raw TCP Connection"),
        (
            "dialog.subtitle",
            "Connect to network routers, switches, BBS hosts (RFC 854 Telnet), or raw TCP daemons.",
        ),
        ("dialog.mode_telnet", "Telnet (RFC 854)"),
        ("dialog.mode_raw_tcp", "Raw TCP"),
        ("dialog.sec_target", "ENDPOINT & PROTOCOL"),
        ("dialog.field_name", "Profile Name (optional)"),
        ("dialog.placeholder_name", "e.g. Core Switch or Local Redis"),
        ("dialog.field_host", "Hostname / IP *"),
        ("dialog.placeholder_host", "192.168.1.1 or router.lan"),
        ("dialog.field_port", "Port *"),
        ("dialog.field_term_type", "Terminal Type (TTYPE)"),
        ("dialog.field_timeout", "Timeout (s)"),
        ("dialog.field_keepalive", "Keepalive (s)"),
        ("dialog.field_local_echo", "Local Echo"),
        ("dialog.echo_auto", "Auto"),
        ("dialog.echo_on", "On"),
        ("dialog.echo_off", "Off"),
        ("dialog.field_eol", "Line Ending"),
        ("dialog.hex_view", "Hex View (canonical hex+ASCII dump)"),
        ("dialog.sec_saved", "SAVED TELNET / TCP HOSTS"),
        ("dialog.no_saved", "No saved Telnet or Raw TCP hosts yet."),
        ("dialog.btn_save", "Save Host"),
        ("dialog.btn_connect", "Connect"),
        ("dialog.btn_cancel", "Cancel"),
        ("dialog.btn_edit", "Edit"),
        ("dialog.btn_delete", "Delete"),
        (
            "dialog.err_host_required",
            "Hostname or IP address is required.",
        ),
        (
            "dialog.err_host_invalid",
            "Hostname must not contain whitespace.",
        ),
        (
            "dialog.err_port_invalid",
            "Port must be between 1 and 65535.",
        ),
        ("dialog.footer_hint", "Tab next field · ↵ Connect"),
        ("bar.mode_telnet", "TELNET"),
        ("bar.mode_raw_tcp", "RAW TCP"),
        ("bar.echo_auto", "Echo: Auto"),
        ("bar.echo_on", "Echo: On"),
        ("bar.echo_off", "Echo: Off"),
        ("bar.hex_view", "HEX View"),
        ("bar.send_break", "BRK"),
        ("bar.send_ayt", "AYT"),
        ("bar.hex_placeholder", "Hex bytes (e.g. 50 49 4E 47 0D 0A)"),
        ("bar.send_hex", "Send Hex"),
        ("bar.hex_sent", "Sent {count} byte(s)"),
        ("hex_err_empty", "Enter at least one hex byte."),
        (
            "hex_err_odd",
            "Hex token must have an even number of digits.",
        ),
        ("hex_err_char", "Input contains non-hexadecimal characters."),
        ("hex_err_token", "Invalid hexadecimal byte token."),
        ("status.naws", "NAWS"),
        ("status.sga", "SGA"),
        ("status.remote_echo", "R-ECHO"),
        ("status.hex", "HEX"),
        ("qc.badge_telnet", "Telnet"),
        ("qc.badge_raw_tcp", "Raw TCP"),
        ("qc.connect_telnet", "Telnet {endpoint}"),
        ("qc.connect_tcp", "Raw TCP {endpoint}"),
        ("settings.tab_label", "Telnet / TCP"),
        ("settings.sec_defaults", "DEFAULT TELNET & RAW TCP SETTINGS"),
        ("settings.sec_actions", "QUICK ACTIONS"),
        ("settings.term_type", "Default Terminal Type (RFC 1091)"),
        ("settings.local_echo", "Default Local Echo"),
        ("settings.line_ending", "Default Line Ending"),
        ("settings.timeout", "Connection Timeout"),
        ("settings.keepalive", "Telnet IAC NOP Keepalive"),
        ("settings.keepalive_off", "Off"),
        ("settings.open_telnet", "New Telnet Connection"),
        ("settings.open_raw_tcp", "New Raw TCP Connection"),
        ("tooltip.close", "Close"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "telnet",
    Locale::ZhCn,
    &[
        ("dialog.title", "Telnet 与 Raw TCP 连接"),
        (
            "dialog.subtitle",
            "连接路由器、交换机、BBS 主机（RFC 854 Telnet）或原始 TCP 协议服务端。",
        ),
        ("dialog.mode_telnet", "Telnet (RFC 854)"),
        ("dialog.mode_raw_tcp", "Raw TCP"),
        ("dialog.sec_target", "目标地址与协议"),
        ("dialog.field_name", "配置名称（可选）"),
        ("dialog.placeholder_name", "例如 核心交换机 或 本地 Redis"),
        ("dialog.field_host", "主机名 / IP *"),
        ("dialog.placeholder_host", "192.168.1.1 或 router.lan"),
        ("dialog.field_port", "端口 *"),
        ("dialog.field_term_type", "终端类型 (TTYPE)"),
        ("dialog.field_timeout", "超时（秒）"),
        ("dialog.field_keepalive", "保活间隔（秒）"),
        ("dialog.field_local_echo", "本地回显"),
        ("dialog.echo_auto", "自动"),
        ("dialog.echo_on", "开启"),
        ("dialog.echo_off", "关闭"),
        ("dialog.field_eol", "换行符"),
        ("dialog.hex_view", "十六进制显示（标准 Hex+ASCII 视图）"),
        ("dialog.sec_saved", "已保存的 Telnet / TCP 主机"),
        ("dialog.no_saved", "暂无已保存的 Telnet 或 Raw TCP 主机。"),
        ("dialog.btn_save", "保存主机"),
        ("dialog.btn_connect", "连接"),
        ("dialog.btn_cancel", "取消"),
        ("dialog.btn_edit", "编辑"),
        ("dialog.btn_delete", "删除"),
        ("dialog.err_host_required", "请输入主机名或 IP 地址。"),
        ("dialog.err_host_invalid", "主机名不能包含空白字符。"),
        ("dialog.err_port_invalid", "端口必须在 1 至 65535 之间。"),
        ("dialog.footer_hint", "Tab 切换字段 · ↵ 连接"),
        ("bar.mode_telnet", "TELNET"),
        ("bar.mode_raw_tcp", "RAW TCP"),
        ("bar.echo_auto", "回显：自动"),
        ("bar.echo_on", "回显：开启"),
        ("bar.echo_off", "回显：关闭"),
        ("bar.hex_view", "HEX 视图"),
        ("bar.send_break", "中断"),
        ("bar.send_ayt", "探测"),
        (
            "bar.hex_placeholder",
            "输入十六进制字节（如 50 49 4E 47 0D 0A）",
        ),
        ("bar.send_hex", "发送 Hex"),
        ("bar.hex_sent", "已发送 {count} 字节"),
        ("hex_err_empty", "请至少输入一个十六进制字节。"),
        ("hex_err_odd", "十六进制字段必须包含偶数个字符。"),
        ("hex_err_char", "输入包含非法的十六进制字符。"),
        ("hex_err_token", "无效的十六进制字节格式。"),
        ("status.naws", "NAWS"),
        ("status.sga", "SGA"),
        ("status.remote_echo", "远端回显"),
        ("status.hex", "HEX"),
        ("qc.badge_telnet", "Telnet"),
        ("qc.badge_raw_tcp", "Raw TCP"),
        ("qc.connect_telnet", "Telnet {endpoint}"),
        ("qc.connect_tcp", "Raw TCP {endpoint}"),
        ("settings.tab_label", "Telnet / TCP"),
        ("settings.sec_defaults", "默认 Telnet 与 Raw TCP 设置"),
        ("settings.sec_actions", "快捷操作"),
        ("settings.term_type", "默认终端类型 (RFC 1091)"),
        ("settings.local_echo", "默认本地回显"),
        ("settings.line_ending", "默认换行符"),
        ("settings.timeout", "连接超时"),
        ("settings.keepalive", "Telnet IAC NOP 心跳保活"),
        ("settings.keepalive_off", "关闭"),
        ("settings.open_telnet", "新建 Telnet 连接"),
        ("settings.open_raw_tcp", "新建 Raw TCP 连接"),
        ("tooltip.close", "关闭"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.telnet", "Telnet / TCP"),
        ("pawsh.telnet.connect.title", "Telnet: New Connection"),
        (
            "pawsh.telnet.connect.desc",
            "Open the RFC 854 Telnet & saved hosts connection dialog",
        ),
        (
            "pawsh.telnet.connect_raw_tcp.title",
            "Raw TCP: New Connection",
        ),
        (
            "pawsh.telnet.connect_raw_tcp.desc",
            "Open a raw bidirectional TCP socket debugger session (Redis, SMTP, HTTP, custom)",
        ),
        (
            "pawsh.telnet.toggle_local_echo.title",
            "Telnet / TCP: Cycle Local Echo",
        ),
        (
            "pawsh.telnet.toggle_local_echo.desc",
            "Cycle Local Echo mode (Auto / On / Off) on the active Telnet or Raw TCP session",
        ),
        (
            "pawsh.telnet.toggle_hex_mode.title",
            "Telnet / TCP: Toggle Hex Display Mode",
        ),
        (
            "pawsh.telnet.toggle_hex_mode.desc",
            "Toggle canonical Hex+ASCII display on the active Telnet or Raw TCP session",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.telnet", "Telnet / TCP"),
        ("pawsh.telnet.connect.title", "Telnet：新建连接"),
        (
            "pawsh.telnet.connect.desc",
            "打开 RFC 854 Telnet 连接与已保存主机管理弹窗",
        ),
        ("pawsh.telnet.connect_raw_tcp.title", "Raw TCP：新建连接"),
        (
            "pawsh.telnet.connect_raw_tcp.desc",
            "打开原始双向 TCP 套接字调试会话（Redis、SMTP、HTTP 或自定义协议）",
        ),
        (
            "pawsh.telnet.toggle_local_echo.title",
            "Telnet / TCP：切换本地回显",
        ),
        (
            "pawsh.telnet.toggle_local_echo.desc",
            "在当前 Telnet 或 Raw TCP 会话中循环切换本地回显模式（自动 / 开启 / 关闭）",
        ),
        (
            "pawsh.telnet.toggle_hex_mode.title",
            "Telnet / TCP：切换十六进制显示",
        ),
        (
            "pawsh.telnet.toggle_hex_mode.desc",
            "在当前 Telnet 或 Raw TCP 会话中开启或关闭 Hex+ASCII 十六进制视图",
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
        assert_eq!(en_keys, zh_keys, "telnet EN/ZH bundle keys must match 1:1");
        assert_eq!(en_keys.len(), BUNDLE_EN.entries.len());
        assert_eq!(zh_keys.len(), BUNDLE_ZH_CN.entries.len());
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "telnet cmd EN/ZH keys must match 1:1");
        assert_eq!(cmd_en.len(), CMD_BUNDLE_EN.entries.len());
        assert_eq!(cmd_zh.len(), CMD_BUNDLE_ZH_CN.entries.len());
        assert!(CMD_BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(CMD_BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));
    }
}
