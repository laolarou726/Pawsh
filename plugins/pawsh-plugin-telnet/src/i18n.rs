//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.telnet`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"telnet"` namespace.
    pub catalog TelnetKey (namespace = "telnet") {
        DialogTitle => "dialog.title" {
            en: "Telnet & Raw TCP Connection",
            zh_cn: "Telnet 与 Raw TCP 连接",
        },
        DialogModeTelnet => "dialog.mode_telnet" {
            en: "Telnet (RFC 854)",
            zh_cn: "Telnet (RFC 854)",
        },
        DialogModeRawTcp => "dialog.mode_raw_tcp" {
            en: "Raw TCP",
            zh_cn: "Raw TCP",
        },
        DialogSecTarget => "dialog.sec_target" {
            en: "ENDPOINT & PROTOCOL",
            zh_cn: "目标地址与协议",
        },
        DialogFieldName => "dialog.field_name" {
            en: "Profile Name (optional)",
            zh_cn: "配置名称（可选）",
        },
        DialogPlaceholderName => "dialog.placeholder_name" {
            en: "e.g. Core Switch or Local Redis",
            zh_cn: "例如 核心交换机 或 本地 Redis",
        },
        DialogFieldHost => "dialog.field_host" {
            en: "Hostname / IP *",
            zh_cn: "主机名 / IP *",
        },
        DialogPlaceholderHost => "dialog.placeholder_host" {
            en: "192.168.1.1 or router.lan",
            zh_cn: "192.168.1.1 或 router.lan",
        },
        DialogFieldPort => "dialog.field_port" {
            en: "Port *",
            zh_cn: "端口 *",
        },
        DialogFieldTermType => "dialog.field_term_type" {
            en: "Terminal Type (TTYPE)",
            zh_cn: "终端类型 (TTYPE)",
        },
        DialogFieldTimeout => "dialog.field_timeout" {
            en: "Timeout (s)",
            zh_cn: "超时（秒）",
        },
        DialogFieldKeepalive => "dialog.field_keepalive" {
            en: "Keepalive (s)",
            zh_cn: "保活间隔（秒）",
        },
        DialogFieldLocalEcho => "dialog.field_local_echo" {
            en: "Local Echo",
            zh_cn: "本地回显",
        },
        DialogEchoAuto => "dialog.echo_auto" {
            en: "Auto",
            zh_cn: "自动",
        },
        DialogEchoOn => "dialog.echo_on" {
            en: "On",
            zh_cn: "开启",
        },
        DialogEchoOff => "dialog.echo_off" {
            en: "Off",
            zh_cn: "关闭",
        },
        DialogFieldEol => "dialog.field_eol" {
            en: "Line Ending",
            zh_cn: "换行符",
        },
        DialogHexView => "dialog.hex_view" {
            en: "Hex View",
            zh_cn: "十六进制显示",
        },
        DialogSecSaved => "dialog.sec_saved" {
            en: "SAVED TELNET / TCP HOSTS",
            zh_cn: "已保存的 Telnet / TCP 主机",
        },
        DialogNoSaved => "dialog.no_saved" {
            en: "No saved Telnet or Raw TCP hosts yet.",
            zh_cn: "暂无已保存的 Telnet 或 Raw TCP 主机。",
        },
        DialogBtnSave => "dialog.btn_save" {
            en: "Save Host",
            zh_cn: "保存主机",
        },
        DialogBtnConnect => "dialog.btn_connect" {
            en: "Connect",
            zh_cn: "连接",
        },
        DialogBtnCancel => "dialog.btn_cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        DialogBtnEdit => "dialog.btn_edit" {
            en: "Edit",
            zh_cn: "编辑",
        },
        DialogBtnDelete => "dialog.btn_delete" {
            en: "Delete",
            zh_cn: "删除",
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
            en: "Port must be between 1 and 65535.",
            zh_cn: "端口必须在 1 至 65535 之间。",
        },
        DialogFooterHint => "dialog.footer_hint" {
            en: "Tab next field · ↵ Connect",
            zh_cn: "Tab 切换字段 · ↵ 连接",
        },
        BarModeTelnet => "bar.mode_telnet" {
            en: "TELNET",
            zh_cn: "TELNET",
        },
        BarModeRawTcp => "bar.mode_raw_tcp" {
            en: "RAW TCP",
            zh_cn: "RAW TCP",
        },
        BarEchoAuto => "bar.echo_auto" {
            en: "Echo: Auto",
            zh_cn: "回显：自动",
        },
        BarEchoOn => "bar.echo_on" {
            en: "Echo: On",
            zh_cn: "回显：开启",
        },
        BarEchoOff => "bar.echo_off" {
            en: "Echo: Off",
            zh_cn: "回显：关闭",
        },
        BarHexView => "bar.hex_view" {
            en: "HEX View",
            zh_cn: "HEX 视图",
        },
        BarSendBreak => "bar.send_break" {
            en: "BRK",
            zh_cn: "中断",
        },
        BarSendAyt => "bar.send_ayt" {
            en: "AYT",
            zh_cn: "探测",
        },
        BarHexPlaceholder => "bar.hex_placeholder" {
            en: "Hex bytes (e.g. 50 49 4E 47 0D 0A)",
            zh_cn: "输入十六进制字节（如 50 49 4E 47 0D 0A）",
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
        StatusNaws => "status.naws" {
            en: "NAWS",
            zh_cn: "NAWS",
        },
        StatusSga => "status.sga" {
            en: "SGA",
            zh_cn: "SGA",
        },
        StatusRemoteEcho => "status.remote_echo" {
            en: "R-ECHO",
            zh_cn: "远端回显",
        },
        StatusHex => "status.hex" {
            en: "HEX",
            zh_cn: "HEX",
        },
        QcBadgeTelnet => "qc.badge_telnet" {
            en: "Telnet",
            zh_cn: "Telnet",
        },
        QcBadgeRawTcp => "qc.badge_raw_tcp" {
            en: "Raw TCP",
            zh_cn: "Raw TCP",
        },
        QcConnectTelnet => "qc.connect_telnet" (fn qc_connect_telnet(endpoint)) {
            en: "Telnet {endpoint}",
            zh_cn: "Telnet {endpoint}",
        },
        QcConnectTcp => "qc.connect_tcp" (fn qc_connect_tcp(endpoint)) {
            en: "Raw TCP {endpoint}",
            zh_cn: "Raw TCP {endpoint}",
        },
        SettingsTabLabel => "settings.tab_label" {
            en: "Telnet / TCP",
            zh_cn: "Telnet / TCP",
        },
        SettingsSecDefaults => "settings.sec_defaults" {
            en: "DEFAULT TELNET & RAW TCP SETTINGS",
            zh_cn: "默认 Telnet 与 Raw TCP 设置",
        },
        SettingsSecActions => "settings.sec_actions" {
            en: "QUICK ACTIONS",
            zh_cn: "快捷操作",
        },
        SettingsTermType => "settings.term_type" {
            en: "Default Terminal Type",
            zh_cn: "默认终端类型",
        },
        SettingsLocalEcho => "settings.local_echo" {
            en: "Default Local Echo",
            zh_cn: "默认本地回显",
        },
        SettingsLineEnding => "settings.line_ending" {
            en: "Default Line Ending",
            zh_cn: "默认换行符",
        },
        SettingsTimeout => "settings.timeout" {
            en: "Connection Timeout",
            zh_cn: "连接超时",
        },
        SettingsKeepalive => "settings.keepalive" {
            en: "Keepalive Interval",
            zh_cn: "保活间隔",
        },
        SettingsKeepaliveOff => "settings.keepalive_off" {
            en: "Off",
            zh_cn: "关闭",
        },
        SettingsOpenTelnet => "settings.open_telnet" {
            en: "New Telnet Connection",
            zh_cn: "新建 Telnet 连接",
        },
        SettingsOpenRawTcp => "settings.open_raw_tcp" {
            en: "New Raw TCP Connection",
            zh_cn: "新建 Raw TCP 连接",
        },
        TooltipClose => "tooltip.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        SidebarSectionTitle => "sidebar.section_title" {
            en: "Telnet / Raw TCP",
            zh_cn: "Telnet / Raw TCP",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "Telnet/TCP",
            zh_cn: "Telnet/TCP",
        },
        MenuNewTelnet => "menu.new_telnet" {
            en: "Telnet Connection",
            zh_cn: "Telnet 连接",
        },
        MenuNewTelnetDesc => "menu.new_telnet_desc" {
            en: "RFC 854 interactive Telnet session",
            zh_cn: "RFC 854 交互式 Telnet 会话",
        },
        MenuNewRawTcp => "menu.new_raw_tcp" {
            en: "Raw TCP Socket",
            zh_cn: "Raw TCP 套接字",
        },
        MenuNewRawTcpDesc => "menu.new_raw_tcp_desc" {
            en: "Direct bidirectional TCP stream",
            zh_cn: "原始双向 TCP 调试连接",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.telnet`.
    pub catalog TelnetCmdKey (namespace = "cmd") {
        CategoryTelnet => "category.telnet" {
            en: "Telnet / TCP",
            zh_cn: "Telnet / TCP",
        },
        ConnectTitle => "pawsh.telnet.connect.title" {
            en: "Telnet: New Connection",
            zh_cn: "Telnet：新建连接",
        },
        ConnectDesc => "pawsh.telnet.connect.desc" {
            en: "Open the RFC 854 Telnet & saved hosts connection dialog",
            zh_cn: "打开 RFC 854 Telnet 连接与已保存主机管理弹窗",
        },
        ConnectRawTcpTitle => "pawsh.telnet.connect_raw_tcp.title" {
            en: "Raw TCP: New Connection",
            zh_cn: "Raw TCP：新建连接",
        },
        ConnectRawTcpDesc => "pawsh.telnet.connect_raw_tcp.desc" {
            en: "Open a raw bidirectional TCP socket debugger session (Redis, SMTP, HTTP, custom)",
            zh_cn: "打开原始双向 TCP 套接字调试会话（Redis、SMTP、HTTP 或自定义协议）",
        },
        ToggleLocalEchoTitle => "pawsh.telnet.toggle_local_echo.title" {
            en: "Telnet / TCP: Cycle Local Echo",
            zh_cn: "Telnet / TCP：切换本地回显",
        },
        ToggleLocalEchoDesc => "pawsh.telnet.toggle_local_echo.desc" {
            en: "Cycle Local Echo mode (Auto / On / Off) on the active Telnet or Raw TCP session",
            zh_cn: "在当前 Telnet 或 Raw TCP 会话中循环切换本地回显模式（自动 / 开启 / 关闭）",
        },
        ToggleHexModeTitle => "pawsh.telnet.toggle_hex_mode.title" {
            en: "Telnet / TCP: Toggle Hex Display Mode",
            zh_cn: "Telnet / TCP：切换十六进制显示",
        },
        ToggleHexModeDesc => "pawsh.telnet.toggle_hex_mode.desc" {
            en: "Toggle canonical Hex+ASCII display on the active Telnet or Raw TCP session",
            zh_cn: "在当前 Telnet 或 Raw TCP 会话中开启或关闭 Hex+ASCII 十六进制视图",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = TelnetKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = TelnetKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = TelnetCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TelnetCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    TelnetKey::BUNDLE_EN,
    TelnetKey::BUNDLE_ZH_CN,
    TelnetCmdKey::BUNDLE_EN,
    TelnetCmdKey::BUNDLE_ZH_CN,
];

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
