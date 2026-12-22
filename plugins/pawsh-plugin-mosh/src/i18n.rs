//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.mosh`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time checked translation keys for the `"mosh"` namespace.
    pub catalog MoshKey (namespace = "mosh") {
        // Predict modes
        PredictAdaptive => "predict.adaptive" {
            en: "Adaptive",
            zh_cn: "自适应",
        },
        PredictAlways => "predict.always" {
            en: "Always",
            zh_cn: "始终预测",
        },
        PredictNever => "predict.never" {
            en: "Never",
            zh_cn: "关闭预测",
        },
        PredictExperimental => "predict.experimental" {
            en: "Experimental",
            zh_cn: "实验模式",
        },

        // Roaming states
        RoamingConnected => "roaming.connected" {
            en: "Connected",
            zh_cn: "已连接",
        },
        RoamingRoaming => "roaming.roaming" {
            en: "Roaming",
            zh_cn: "漫游中",
        },
        RoamingReconnecting => "roaming.reconnecting" {
            en: "Reconnecting",
            zh_cn: "正在恢复",
        },
        RoamingDisconnected => "roaming.disconnected" {
            en: "Disconnected",
            zh_cn: "已断开",
        },
        RoamingUnavailable => "roaming.unavailable" {
            en: "Unavailable",
            zh_cn: "不可用",
        },

        // Errors & installation guidance
        ErrorNotInstalled => "error.not_installed" {
            en: "Mosh CLI was not found. Install locally (`brew install mosh` on macOS, `sudo apt install mosh` on Linux, or enable Windows WSL fallback and install `mosh` inside WSL).",
            zh_cn: "未检测到本地 Mosh 客户端。请安装 Mosh（macOS：`brew install mosh`；Linux：`sudo apt install mosh`；Windows：启用 WSL 回退并在 WSL 中安装 `mosh`）。",
        },
        ErrorHostRequired => "error.host_required" {
            en: "Hostname or IP address is required.",
            zh_cn: "请填写主机名或 IP 地址。",
        },
        ErrorHostInvalid => "error.host_invalid" {
            en: "Hostname must not contain whitespace or start with '-'.",
            zh_cn: "主机名不能包含空白字符或以 '-' 开头。",
        },
        ErrorSshPortRange => "error.ssh_port_range" {
            en: "SSH port must be between 1 and 65535.",
            zh_cn: "SSH 端口必须在 1 到 65535 之间。",
        },
        ErrorUdpRangeInvalid => "error.udp_range_invalid" {
            en: "UDP port range must be N or START:END (e.g. 60000:61000).",
            zh_cn: "UDP 端口范围格式须为单端口或 起始:结束（如 60000:61000）。",
        },

        // Modal
        ModalTitle => "modal.title" {
            en: "Mosh Roaming Connect",
            zh_cn: "Mosh UDP 漫游连接",
        },
        ModalEnvNative => "modal.env_native" (fn modal_env_native(path)) {
            en: "Native mosh detected: {path}",
            zh_cn: "已检测到原生 mosh：{path}",
        },
        ModalEnvWsl => "modal.env_wsl" (fn modal_env_wsl(path)) {
            en: "Windows WSL mosh fallback ready: {path}",
            zh_cn: "已就绪 Windows WSL mosh 回退：{path}",
        },
        ModalEnvMissing => "modal.env_missing" {
            en: "mosh not found. Install mosh via Homebrew, apt/dnf/pacman, or WSL on Windows.",
            zh_cn: "未检测到本地 mosh，请通过 Homebrew、apt/dnf/pacman 或 Windows WSL 安装。",
        },
        ModalSectionSaved => "modal.section_saved" {
            en: "Saved Mosh Profiles",
            zh_cn: "已保存的 Mosh 主机",
        },
        ModalNoSaved => "modal.no_saved" {
            en: "No saved Mosh profiles yet.",
            zh_cn: "暂无已保存的 Mosh 主机配置。",
        },
        ModalSectionEditorNew => "modal.section_editor_new" {
            en: "Quick Connect / New Profile",
            zh_cn: "快速连接 / 新建配置",
        },
        ModalSectionEditorEdit => "modal.section_editor_edit" {
            en: "Edit Mosh Profile",
            zh_cn: "编辑 Mosh 配置",
        },
        ModalFieldName => "modal.field_name" {
            en: "Profile Name (optional)",
            zh_cn: "配置名称（可选）",
        },
        ModalPlaceholderName => "modal.placeholder_name" {
            en: "e.g. prod-roam-01",
            zh_cn: "例如 prod-roam-01",
        },
        ModalFieldHost => "modal.field_host" {
            en: "Hostname / IP *",
            zh_cn: "主机名 / IP *",
        },
        ModalPlaceholderHost => "modal.placeholder_host" {
            en: "10.0.1.42 or host.example.com",
            zh_cn: "10.0.1.42 或 host.example.com",
        },
        ModalFieldUsername => "modal.field_username" {
            en: "Username",
            zh_cn: "用户名",
        },
        ModalPlaceholderUsername => "modal.placeholder_username" {
            en: "ubuntu",
            zh_cn: "ubuntu",
        },
        ModalFieldSshPort => "modal.field_ssh_port" {
            en: "SSH Port",
            zh_cn: "SSH 端口",
        },
        ModalFieldUdpRange => "modal.field_udp_range" {
            en: "UDP Port Range",
            zh_cn: "UDP 端口范围",
        },
        ModalFieldServerPath => "modal.field_server_path" {
            en: "Remote mosh-server Path (optional)",
            zh_cn: "远端 mosh-server 路径（可选）",
        },
        ModalPlaceholderServerPath => "modal.placeholder_server_path" {
            en: "/usr/local/bin/mosh-server",
            zh_cn: "/usr/local/bin/mosh-server",
        },
        ModalFieldPredict => "modal.field_predict" {
            en: "Predictive Echo Mode",
            zh_cn: "本地预测回显模式",
        },
        ModalFieldIdentity => "modal.field_identity" {
            en: "SSH Identity File (optional)",
            zh_cn: "SSH 私钥文件（可选）",
        },
        ModalPlaceholderIdentity => "modal.placeholder_identity" {
            en: "~/.ssh/id_ed25519",
            zh_cn: "~/.ssh/id_ed25519",
        },
        ModalFieldProxyJump => "modal.field_proxy_jump" {
            en: "SSH ProxyJump (optional)",
            zh_cn: "SSH 跳板机 ProxyJump（可选）",
        },
        ModalPlaceholderProxyJump => "modal.placeholder_proxy_jump" {
            en: "bastion.corp",
            zh_cn: "bastion.corp",
        },
        ModalFieldUseWsl => "modal.field_use_wsl" {
            en: "Launch via Windows WSL (`wsl mosh`)",
            zh_cn: "通过 Windows WSL 启动 (`wsl mosh`)",
        },
        ModalFieldWslDistro => "modal.field_wsl_distro" {
            en: "WSL Distribution (optional)",
            zh_cn: "WSL 发行版（可选）",
        },
        ModalPlaceholderWslDistro => "modal.placeholder_wsl_distro" {
            en: "Ubuntu",
            zh_cn: "Ubuntu",
        },
        ModalBtnConnect => "modal.btn_connect" {
            en: "Connect",
            zh_cn: "立即连接",
        },
        ModalBtnSaveConnect => "modal.btn_save_connect" {
            en: "Save & Connect",
            zh_cn: "保存并连接",
        },
        ModalBtnSave => "modal.btn_save" {
            en: "Save Profile",
            zh_cn: "保存配置",
        },
        ModalBtnNew => "modal.btn_new" {
            en: "New",
            zh_cn: "新建",
        },
        ModalBtnCancel => "modal.btn_cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        ModalTooltipEdit => "modal.tooltip_edit" {
            en: "Edit Profile",
            zh_cn: "编辑配置",
        },
        ModalTooltipDelete => "modal.tooltip_delete" {
            en: "Delete Profile",
            zh_cn: "删除配置",
        },
        ModalTooltipFavorite => "modal.tooltip_favorite" {
            en: "Toggle Favorite",
            zh_cn: "切换收藏",
        },
        ModalTooltipClose => "modal.tooltip_close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ModalFooterHint => "modal.footer_hint" {
            en: "Tab next field · ↵ Connect",
            zh_cn: "Tab 切换输入框 · ↵ 连接",
        },

        // Status bar
        StatusBadgeRtt => "status.badge_rtt" (fn status_badge_rtt(state, rtt)) {
            en: "Mosh · {state} · {rtt}ms",
            zh_cn: "Mosh · {state} · {rtt}ms",
        },
        StatusBadgeNoRtt => "status.badge_no_rtt" (fn status_badge_no_rtt(state)) {
            en: "Mosh · {state}",
            zh_cn: "Mosh · {state}",
        },
        StatusPending => "status.pending" (fn status_pending(count)) {
            en: "{count} pred",
            zh_cn: "{count} 待确认",
        },

        // Settings tab
        SettingsTabLabel => "settings.tab_label" {
            en: "Mosh",
            zh_cn: "Mosh",
        },
        SettingsSecEnvironment => "settings.sec_environment" {
            en: "LOCAL MOSH ENVIRONMENT",
            zh_cn: "本地 MOSH 运行环境",
        },
        SettingsSecDefaults => "settings.sec_defaults" {
            en: "DEFAULT CONNECTION & PREDICTION",
            zh_cn: "默认连接与预测回显",
        },
        SettingsBadgeNative => "settings.badge_native" {
            en: "Native Ready",
            zh_cn: "原生就绪",
        },
        SettingsBadgeWsl => "settings.badge_wsl" {
            en: "WSL Fallback",
            zh_cn: "WSL 回退",
        },
        SettingsBadgeMissing => "settings.badge_missing" {
            en: "Not Installed",
            zh_cn: "未安装",
        },
        SettingsRefreshEnv => "settings.refresh_env" {
            en: "Re-detect",
            zh_cn: "重新检测",
        },
        SettingsOpenConnect => "settings.open_connect" {
            en: "Open Mosh Connect",
            zh_cn: "打开 Mosh 连接弹窗",
        },
        SettingsDefaultPredictTitle => "settings.default_predict_title" {
            en: "Default Predictive Echo Mode",
            zh_cn: "默认预测回显模式",
        },
        SettingsWslFallbackTitle => "settings.wsl_fallback_title" {
            en: "Enable Windows WSL Fallback",
            zh_cn: "启用 Windows WSL 回退",
        },
        SettingsWslFallbackDesc => "settings.wsl_fallback_desc" {
            en: "Use WSL when native mosh is unavailable on Windows.",
            zh_cn: "Windows 未安装原生 mosh 时改用 WSL 运行。",
        },
        SettingsAdaptiveMsTitle => "settings.adaptive_ms_title" {
            en: "Adaptive Prediction Threshold",
            zh_cn: "自适应预测激活阈值",
        },
        SettingsAdaptiveMsDesc => "settings.adaptive_ms_desc" {
            en: "Minimum RTT (ms) to enable adaptive local echo.",
            zh_cn: "启用自适应本地回显的最小 RTT (ms)。",
        },
        SettingsUnderlineMsTitle => "settings.underline_ms_title" {
            en: "Underline Latency Threshold",
            zh_cn: "下划线提示延迟阈值",
        },
        SettingsUnderlineMsDesc => "settings.underline_ms_desc" {
            en: "RTT (ms) above which unconfirmed characters are underlined.",
            zh_cn: "超过此 RTT (ms) 时为未确认字符加下划线。",
        },
        SettingsSavedCount => "settings.saved_count" (fn settings_saved_count(count)) {
            en: "{count, plural, one {# saved Mosh profile} other {# saved Mosh profiles}}",
            zh_cn: "已保存 {count} 个 Mosh 主机配置",
        },
        SidebarSectionTitle => "sidebar.section_title" {
            en: "Mosh Hosts",
            zh_cn: "Mosh 主机",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "Mosh",
            zh_cn: "Mosh",
        },
        MenuNewMosh => "menu.new_mosh" {
            en: "Mosh Connection",
            zh_cn: "Mosh 连接",
        },
        MenuNewMoshDesc => "menu.new_mosh_desc" {
            en: "UDP roaming shell with predictive echo",
            zh_cn: "支持网络漫游与预测回显的 UDP 终端",
        },
    }
}

pawsh_core::define_catalog! {
    /// Compile-time checked command palette translation keys contributed by `pawsh.mosh`.
    pub catalog MoshCmdKey (namespace = "cmd") {
        CategoryMosh => "category.mosh" {
            en: "Mosh",
            zh_cn: "Mosh",
        },
        ConnectTitle => "pawsh.mosh.connect.title" {
            en: "Mosh Connect / Profiles",
            zh_cn: "Mosh 快速连接 / 主机管理",
        },
        ConnectDesc => "pawsh.mosh.connect.desc" {
            en: "Open the Mosh UDP roaming quick-connect and profile editor modal",
            zh_cn: "打开 Mosh UDP 漫游快速连接与主机配置编辑器弹窗",
        },
        SettingsTitle => "pawsh.mosh.settings.title" {
            en: "Mosh Transport Settings",
            zh_cn: "Mosh 传输设置",
        },
        SettingsDesc => "pawsh.mosh.settings.desc" {
            en: "Open Mosh binary detection, WSL fallback, and predictive echo preferences",
            zh_cn: "打开 Mosh 客户端检测、WSL 回退与本地预测回显设置",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = MoshKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MoshKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MoshCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MoshCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] = &[
    MoshKey::BUNDLE_EN,
    MoshKey::BUNDLE_ZH_CN,
    MoshCmdKey::BUNDLE_EN,
    MoshCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn mosh_catalogs_are_valid_and_support_cldr_plurals() {
        pawsh_core::assert_catalog_valid!(MoshKey);
        pawsh_core::assert_catalog_valid!(MoshCmdKey);

        assert_eq!(
            MoshKey::settings_saved_count(0usize).format_static(Locale::En),
            "0 saved Mosh profiles"
        );
        assert_eq!(
            MoshKey::settings_saved_count(1usize).format_static(Locale::En),
            "1 saved Mosh profile"
        );
        assert_eq!(
            MoshKey::settings_saved_count(3usize).format_static(Locale::En),
            "3 saved Mosh profiles"
        );
        assert_eq!(
            MoshKey::settings_saved_count(2usize).format_static(Locale::ZhCn),
            "已保存 2 个 Mosh 主机配置"
        );
    }
}
