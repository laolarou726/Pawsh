//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.mosh`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "mosh",
    Locale::En,
    &[
        // Predict modes
        ("predict.adaptive", "Adaptive"),
        ("predict.always", "Always"),
        ("predict.never", "Never"),
        ("predict.experimental", "Experimental"),
        // Roaming states
        ("roaming.connected", "Connected"),
        ("roaming.roaming", "Roaming"),
        ("roaming.reconnecting", "Reconnecting"),
        ("roaming.disconnected", "Disconnected"),
        ("roaming.unavailable", "Unavailable"),
        // Errors & installation guidance
        (
            "error.not_installed",
            "Mosh CLI was not found. Install locally (`brew install mosh` on macOS, `sudo apt install mosh` on Linux, or enable Windows WSL fallback and install `mosh` inside WSL).",
        ),
        ("error.host_required", "Hostname or IP address is required."),
        (
            "error.host_invalid",
            "Hostname must not contain whitespace or start with '-'.",
        ),
        (
            "error.ssh_port_range",
            "SSH port must be between 1 and 65535.",
        ),
        (
            "error.udp_range_invalid",
            "UDP port range must be N or START:END (e.g. 60000:61000).",
        ),
        // Modal
        ("modal.title", "Mosh Roaming Connect"),
        (
            "modal.subtitle",
            "UDP-based mobile shell with seamless IP roaming and local predictive echo.",
        ),
        ("modal.env_native", "Native mosh detected: {path}"),
        ("modal.env_wsl", "Windows WSL mosh fallback ready: {path}"),
        (
            "modal.env_missing",
            "mosh not found locally. Install via `brew install mosh` (macOS), `apt/dnf/pacman install mosh` (Linux), or `wsl --install` + `sudo apt install mosh` (Windows).",
        ),
        ("modal.section_saved", "Saved Mosh Profiles"),
        ("modal.no_saved", "No saved Mosh profiles yet."),
        ("modal.section_editor_new", "Quick Connect / New Profile"),
        ("modal.section_editor_edit", "Edit Mosh Profile"),
        ("modal.field_name", "Profile Name (optional)"),
        ("modal.placeholder_name", "e.g. prod-roam-01"),
        ("modal.field_host", "Hostname / IP *"),
        ("modal.placeholder_host", "10.0.1.42 or host.example.com"),
        ("modal.field_username", "Username"),
        ("modal.placeholder_username", "ubuntu"),
        ("modal.field_ssh_port", "SSH Port"),
        ("modal.field_udp_range", "UDP Port Range"),
        (
            "modal.field_server_path",
            "Remote mosh-server Path (optional)",
        ),
        (
            "modal.placeholder_server_path",
            "/usr/local/bin/mosh-server",
        ),
        ("modal.field_predict", "Predictive Echo Mode"),
        ("modal.field_identity", "SSH Identity File (optional)"),
        ("modal.placeholder_identity", "~/.ssh/id_ed25519"),
        ("modal.field_proxy_jump", "SSH ProxyJump (optional)"),
        ("modal.placeholder_proxy_jump", "bastion.corp"),
        ("modal.field_use_wsl", "Launch via Windows WSL (`wsl mosh`)"),
        ("modal.field_wsl_distro", "WSL Distribution (optional)"),
        ("modal.placeholder_wsl_distro", "Ubuntu"),
        ("modal.btn_connect", "Connect"),
        ("modal.btn_save_connect", "Save & Connect"),
        ("modal.btn_save", "Save Profile"),
        ("modal.btn_new", "New"),
        ("modal.btn_cancel", "Cancel"),
        ("modal.tooltip_edit", "Edit Profile"),
        ("modal.tooltip_delete", "Delete Profile"),
        ("modal.tooltip_favorite", "Toggle Favorite"),
        ("modal.tooltip_close", "Close"),
        ("modal.footer_hint", "Tab next field · ↵ Connect"),
        // Status bar
        ("status.badge_rtt", "Mosh · {state} · {rtt}ms"),
        ("status.badge_no_rtt", "Mosh · {state}"),
        ("status.pending", "{count} pred"),
        // Settings tab
        ("settings.tab_label", "Mosh"),
        ("settings.sec_environment", "LOCAL MOSH ENVIRONMENT"),
        ("settings.sec_defaults", "DEFAULT CONNECTION & PREDICTION"),
        ("settings.badge_native", "Native Ready"),
        ("settings.badge_wsl", "WSL Fallback"),
        ("settings.badge_missing", "Not Installed"),
        ("settings.refresh_env", "Re-detect"),
        ("settings.open_connect", "Open Mosh Connect"),
        (
            "settings.default_predict_title",
            "Default Predictive Echo Mode",
        ),
        (
            "settings.default_predict_desc",
            "Controls speculative local keystroke echo (--predict) for new Mosh profiles.",
        ),
        ("settings.wsl_fallback_title", "Enable Windows WSL Fallback"),
        (
            "settings.wsl_fallback_desc",
            "Automatically run `wsl -- mosh` on Windows when native `mosh` is unavailable.",
        ),
        (
            "settings.adaptive_ms_title",
            "Adaptive Prediction Threshold",
        ),
        (
            "settings.adaptive_ms_desc",
            "Minimum RTT (ms) before adaptive local echo activates speculative display.",
        ),
        ("settings.underline_ms_title", "Underline Latency Threshold"),
        (
            "settings.underline_ms_desc",
            "RTT threshold (ms) above which unconfirmed predicted characters are underlined.",
        ),
        ("settings.saved_count", "{count} saved Mosh profile(s)"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "mosh",
    Locale::ZhCn,
    &[
        // Predict modes
        ("predict.adaptive", "自适应"),
        ("predict.always", "始终预测"),
        ("predict.never", "关闭预测"),
        ("predict.experimental", "实验模式"),
        // Roaming states
        ("roaming.connected", "已连接"),
        ("roaming.roaming", "漫游中"),
        ("roaming.reconnecting", "正在恢复"),
        ("roaming.disconnected", "已断开"),
        ("roaming.unavailable", "不可用"),
        // Errors & installation guidance
        (
            "error.not_installed",
            "未检测到本地 Mosh 客户端。请安装 Mosh（macOS：`brew install mosh`；Linux：`sudo apt install mosh`；Windows：启用 WSL 回退并在 WSL 中安装 `mosh`）。",
        ),
        ("error.host_required", "请填写主机名或 IP 地址。"),
        (
            "error.host_invalid",
            "主机名不能包含空白字符或以 '-' 开头。",
        ),
        ("error.ssh_port_range", "SSH 端口必须在 1 到 65535 之间。"),
        (
            "error.udp_range_invalid",
            "UDP 端口范围格式须为单端口或 起始:结束（如 60000:61000）。",
        ),
        // Modal
        ("modal.title", "Mosh UDP 漫游连接"),
        (
            "modal.subtitle",
            "基于 UDP 的移动终端会话，支持网络无缝漫游与本地预测回显。",
        ),
        ("modal.env_native", "已检测到原生 mosh：{path}"),
        ("modal.env_wsl", "已就绪 Windows WSL mosh 回退：{path}"),
        (
            "modal.env_missing",
            "未检测到本地 mosh。可通过 `brew install mosh` (macOS)、`apt/dnf/pacman install mosh` (Linux) 或 `wsl --install` + `sudo apt install mosh` (Windows) 安装。",
        ),
        ("modal.section_saved", "已保存的 Mosh 主机"),
        ("modal.no_saved", "暂无已保存的 Mosh 主机配置。"),
        ("modal.section_editor_new", "快速连接 / 新建配置"),
        ("modal.section_editor_edit", "编辑 Mosh 配置"),
        ("modal.field_name", "配置名称（可选）"),
        ("modal.placeholder_name", "例如 prod-roam-01"),
        ("modal.field_host", "主机名 / IP *"),
        ("modal.placeholder_host", "10.0.1.42 或 host.example.com"),
        ("modal.field_username", "用户名"),
        ("modal.placeholder_username", "ubuntu"),
        ("modal.field_ssh_port", "SSH 端口"),
        ("modal.field_udp_range", "UDP 端口范围"),
        ("modal.field_server_path", "远端 mosh-server 路径（可选）"),
        (
            "modal.placeholder_server_path",
            "/usr/local/bin/mosh-server",
        ),
        ("modal.field_predict", "本地预测回显模式"),
        ("modal.field_identity", "SSH 私钥文件（可选）"),
        ("modal.placeholder_identity", "~/.ssh/id_ed25519"),
        ("modal.field_proxy_jump", "SSH 跳板机 ProxyJump（可选）"),
        ("modal.placeholder_proxy_jump", "bastion.corp"),
        ("modal.field_use_wsl", "通过 Windows WSL 启动 (`wsl mosh`)"),
        ("modal.field_wsl_distro", "WSL 发行版（可选）"),
        ("modal.placeholder_wsl_distro", "Ubuntu"),
        ("modal.btn_connect", "立即连接"),
        ("modal.btn_save_connect", "保存并连接"),
        ("modal.btn_save", "保存配置"),
        ("modal.btn_new", "新建"),
        ("modal.btn_cancel", "取消"),
        ("modal.tooltip_edit", "编辑配置"),
        ("modal.tooltip_delete", "删除配置"),
        ("modal.tooltip_favorite", "切换收藏"),
        ("modal.tooltip_close", "关闭"),
        ("modal.footer_hint", "Tab 切换输入框 · ↵ 连接"),
        // Status bar
        ("status.badge_rtt", "Mosh · {state} · {rtt}ms"),
        ("status.badge_no_rtt", "Mosh · {state}"),
        ("status.pending", "{count} 待确认"),
        // Settings tab
        ("settings.tab_label", "Mosh"),
        ("settings.sec_environment", "本地 MOSH 运行环境"),
        ("settings.sec_defaults", "默认连接与预测回显"),
        ("settings.badge_native", "原生就绪"),
        ("settings.badge_wsl", "WSL 回退"),
        ("settings.badge_missing", "未安装"),
        ("settings.refresh_env", "重新检测"),
        ("settings.open_connect", "打开 Mosh 连接弹窗"),
        ("settings.default_predict_title", "默认预测回显模式"),
        (
            "settings.default_predict_desc",
            "控制新建 Mosh 配置的本地按键预测策略 (--predict)。",
        ),
        ("settings.wsl_fallback_title", "启用 Windows WSL 回退"),
        (
            "settings.wsl_fallback_desc",
            "Windows 上未安装原生 mosh 时自动通过 `wsl -- mosh` 启动会话。",
        ),
        ("settings.adaptive_ms_title", "自适应预测激活阈值"),
        (
            "settings.adaptive_ms_desc",
            "自适应模式下开始显示本地预测字符所需的最小往返延迟 (ms)。",
        ),
        ("settings.underline_ms_title", "下划线提示延迟阈值"),
        (
            "settings.underline_ms_desc",
            "当延迟超过该阈值 (ms) 时，为尚未确认的预测字符添加下划线样式。",
        ),
        ("settings.saved_count", "已保存 {count} 个 Mosh 主机配置"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.mosh", "Mosh"),
        ("pawsh.mosh.connect.title", "Mosh Connect / Profiles"),
        (
            "pawsh.mosh.connect.desc",
            "Open the Mosh UDP roaming quick-connect and profile editor modal",
        ),
        ("pawsh.mosh.settings.title", "Mosh Transport Settings"),
        (
            "pawsh.mosh.settings.desc",
            "Open Mosh binary detection, WSL fallback, and predictive echo preferences",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.mosh", "Mosh"),
        ("pawsh.mosh.connect.title", "Mosh 快速连接 / 主机管理"),
        (
            "pawsh.mosh.connect.desc",
            "打开 Mosh UDP 漫游快速连接与主机配置编辑器弹窗",
        ),
        ("pawsh.mosh.settings.title", "Mosh 传输设置"),
        (
            "pawsh.mosh.settings.desc",
            "打开 Mosh 客户端检测、WSL 回退与本地预测回显设置",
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
        assert_eq!(en_keys, zh_keys, "mosh EN/ZH keys must match 1:1");
        assert_eq!(en_keys.len(), BUNDLE_EN.entries.len());
        assert_eq!(zh_keys.len(), BUNDLE_ZH_CN.entries.len());
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "mosh cmd EN/ZH keys must match 1:1");
        assert_eq!(cmd_en.len(), CMD_BUNDLE_EN.entries.len());
        assert_eq!(cmd_zh.len(), CMD_BUNDLE_ZH_CN.entries.len());
        assert!(CMD_BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(CMD_BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));
    }
}
