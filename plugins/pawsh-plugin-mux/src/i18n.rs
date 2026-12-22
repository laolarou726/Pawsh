//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.mux`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed translation catalog for `"pawsh.mux"` (`mux.*` namespace).
    pub catalog MuxKey (namespace = "mux") {
        // Mode labels
        ModeTmuxCc => "mode.tmux_cc" {
            en: "tmux -CC",
            zh_cn: "tmux -CC",
        },
        ModePawshMux => "mode.pawsh_mux" {
            en: "Pawsh Mux",
            zh_cn: "Pawsh 复用器",
        },

        // Status bar badge
        StatusTmuxBadge => "status.tmux_badge" (fn status_tmux_badge(session, windows, panes)) {
            en: "tmux -CC · {session} ({windows}w/{panes}p)",
            zh_cn: "tmux -CC · {session} ({windows}窗/{panes}格)",
        },
        StatusTmuxBadgeShort => "status.tmux_badge_short" (fn status_tmux_badge_short(session)) {
            en: "tmux -CC · {session}",
            zh_cn: "tmux -CC · {session}",
        },
        StatusMuxBadge => "status.mux_badge" (fn status_mux_badge(session, clients)) {
            en: "Mux · {session} ({clients})",
            zh_cn: "Mux · {session} ({clients})",
        },
        StatusMuxBadgeShort => "status.mux_badge_short" (fn status_mux_badge_short(session)) {
            en: "Mux · {session}",
            zh_cn: "Mux · {session}",
        },
        StatusPaused => "status.paused" {
            en: "paused",
            zh_cn: "已暂停",
        },

        // Panel modal
        PanelTitle => "panel.title" {
            en: "Terminal Multiplexer",
            zh_cn: "终端复用器",
        },
        PanelTabTmux => "panel.tab_tmux" {
            en: "tmux -CC Control Mode",
            zh_cn: "tmux -CC 控制模式",
        },
        PanelTabDaemon => "panel.tab_daemon" {
            en: "Pawsh Mux Daemon",
            zh_cn: "Pawsh Mux 守护服务",
        },
        PanelSecTmuxAttach => "panel.sec_tmux_attach" {
            en: "Attach / Start tmux -CC Session",
            zh_cn: "接入 / 启动 tmux -CC 会话",
        },
        PanelSecDaemonAttach => "panel.sec_daemon_attach" {
            en: "Connect / Create Persistent Mux Session",
            zh_cn: "连接 / 创建持久化 Mux 会话",
        },
        PanelSecActiveSessions => "panel.sec_active_sessions" {
            en: "Active Mux Sessions",
            zh_cn: "活动复用器会话",
        },
        PanelNoActive => "panel.no_active" {
            en: "No active multiplexer sessions.",
            zh_cn: "当前暂无活动的终端复用器会话。",
        },
        PanelFieldSession => "panel.field_session" {
            en: "Session Name",
            zh_cn: "会话名称",
        },
        PanelPlaceholderSession => "panel.placeholder_session" {
            en: "main",
            zh_cn: "main",
        },
        PanelFieldSshHost => "panel.field_ssh_host" {
            en: "SSH Host (optional, for remote tmux -CC)",
            zh_cn: "SSH 主机（可选，用于远程 tmux -CC）",
        },
        PanelPlaceholderSshHost => "panel.placeholder_ssh_host" {
            en: "ubuntu@prod-01 (leave blank for local)",
            zh_cn: "ubuntu@prod-01（留空表示本机）",
        },
        PanelFieldEndpoint => "panel.field_endpoint" {
            en: "Daemon Endpoint (optional)",
            zh_cn: "守护服务端点（可选）",
        },
        PanelPlaceholderEndpoint => "panel.placeholder_endpoint" {
            en: "127.0.0.1:0 or local socket path",
            zh_cn: "127.0.0.1:0 或本地套接字路径",
        },
        PanelBtnAttachTmux => "panel.btn_attach_tmux" {
            en: "Attach tmux -CC",
            zh_cn: "接入 tmux -CC",
        },
        PanelBtnAttachMux => "panel.btn_attach_mux" {
            en: "Attach / Create Mux",
            zh_cn: "接入 / 创建 Mux",
        },
        PanelBtnDetach => "panel.btn_detach" {
            en: "Detach Active",
            zh_cn: "分离当前会话",
        },
        PanelBtnClose => "panel.btn_close" {
            en: "Close",
            zh_cn: "关闭",
        },
        PanelTooltipClose => "panel.tooltip_close" {
            en: "Close",
            zh_cn: "关闭",
        },
        PanelFooterHint => "panel.footer_hint" {
            en: "Tab next field · ↵ Attach · Esc Close",
            zh_cn: "Tab 切换输入框 · ↵ 接入 · Esc 关闭",
        },
        PanelErrorSessionRequired => "panel.error_session_required" {
            en: "Session name is required.",
            zh_cn: "请填写会话名称。",
        },
        PanelErrorSessionInvalid => "panel.error_session_invalid" {
            en: "Session name may only contain letters, digits, '.', '_', '-', or ':'.",
            zh_cn: "会话名称仅支持字母、数字及 '.'、'_'、'-'、':'。",
        },
        PanelInfoWindowsPanes => "panel.info_windows_panes" (fn panel_info_windows_panes(windows, panes)) {
            en: "{windows, plural, one {# window} other {# windows}} · {panes, plural, one {# pane} other {# panes}}",
            zh_cn: "{windows} 个窗口 · {panes} 个窗格",
        },
        PanelInfoClients => "panel.info_clients" (fn panel_info_clients(clients)) {
            en: "{clients, plural, one {# attached client} other {# attached clients}}",
            zh_cn: "{clients} 个已连接客户端",
        },

        // Settings tab
        SettingsTabLabel => "settings.tab_label" {
            en: "Multiplexer",
            zh_cn: "终端复用器",
        },
        SettingsSecTmux => "settings.sec_tmux" {
            en: "TMUX -CC CONTROL MODE",
            zh_cn: "TMUX -CC 控制模式",
        },
        SettingsSecDaemon => "settings.sec_daemon" {
            en: "HEADLESS PAWSH-MUX-SERVER",
            zh_cn: "无头 PAWSH-MUX-SERVER 守护服务",
        },
        SettingsTmuxBinaryTitle => "settings.tmux_binary_title" {
            en: "tmux Executable",
            zh_cn: "tmux 可执行文件",
        },
        SettingsSyncLayoutTitle => "settings.sync_layout_title" {
            en: "Native Split-Pane Layout Sync",
            zh_cn: "原生分屏布局同步",
        },
        SettingsScrollbackTitle => "settings.scrollback_title" {
            en: "Daemon Scrollback Replay Buffer",
            zh_cn: "守护服务回放环形缓冲区",
        },
        SettingsScrollbackKb => "settings.scrollback_kb" (fn settings_scrollback_kb(kb)) {
            en: "{kb} KiB",
            zh_cn: "{kb} KiB",
        },
        SettingsOpenPanel => "settings.open_panel" {
            en: "Open Multiplexer Panel",
            zh_cn: "打开复用器控制面板",
        },
        SettingsSavedProfiles => "settings.saved_profiles" (fn settings_saved_profiles(count)) {
            en: "{count, plural, one {# saved mux profile} other {# saved mux profiles}}",
            zh_cn: "已保存 {count} 个复用器配置",
        },
        SidebarShortName => "sidebar.short_name" {
            en: "Mux",
            zh_cn: "复用器",
        },
        QcTmuxMainTitle => "qc.tmux_main_title" {
            en: "tmux -CC (main)",
            zh_cn: "tmux -CC (main)",
        },
        QcTmuxMainSubtitle => "qc.tmux_main_subtitle" {
            en: "Local control mode",
            zh_cn: "本地控制模式",
        },
        QcMuxMainTitle => "qc.mux_main_title" {
            en: "Pawsh Mux (main)",
            zh_cn: "Pawsh Mux (main)",
        },
        QcMuxMainSubtitle => "qc.mux_main_subtitle" {
            en: "Persistent local session",
            zh_cn: "持久化本地会话",
        },
        MenuNewMux => "menu.new_mux" {
            en: "Terminal Multiplexer",
            zh_cn: "终端复用器",
        },
        MenuNewMuxDesc => "menu.new_mux_desc" {
            en: "Attach tmux -CC or persistent Pawsh Mux",
            zh_cn: "接入 tmux -CC 或持久化 Pawsh Mux 会话",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command-palette translation catalog for `"pawsh.mux"` (`cmd.*` namespace).
    pub catalog MuxCmdKey (namespace = "cmd") {
        CategoryMux => "category.mux" {
            en: "Multiplexer",
            zh_cn: "终端复用器",
        },
        OpenPanelTitle => "pawsh.mux.open_panel.title" {
            en: "Open Multiplexer Control Panel",
            zh_cn: "打开终端复用器控制面板",
        },
        OpenPanelDesc => "pawsh.mux.open_panel.desc" {
            en: "Manage tmux -CC control mode and persistent Pawsh Mux daemon sessions",
            zh_cn: "管理 tmux -CC 控制模式与持久化 Pawsh Mux 守护会话",
        },
        AttachTmuxCcTitle => "pawsh.mux.attach_tmux_cc.title" {
            en: "Attach tmux -CC Control Mode",
            zh_cn: "接入 tmux -CC 控制模式",
        },
        AttachTmuxCcDesc => "pawsh.mux.attach_tmux_cc.desc" {
            en: "Attach to or create a native tmux -CC control-mode session",
            zh_cn: "接入或创建原生分屏同步的 tmux -CC 控制模式会话",
        },
        DetachTitle => "pawsh.mux.detach.title" {
            en: "Detach Active Multiplexer Session",
            zh_cn: "分离当前复用器会话",
        },
        DetachDesc => "pawsh.mux.detach.desc" {
            en: "Detach cleanly from the active tmux -CC or Pawsh Mux session without killing processes",
            zh_cn: "安全分离当前活动的 tmux -CC 或 Pawsh Mux 会话，后台进程保持运行",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = MuxKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = MuxKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = MuxCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = MuxCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(MuxKey);
        pawsh_core::assert_catalog_valid!(MuxCmdKey);

        assert_eq!(MuxKey::SettingsTabLabel.key(), "mux.settings.tab_label");
        assert_eq!(
            MuxKey::panel_info_windows_panes(1usize, 1usize).format_static(Locale::En),
            "1 window · 1 pane"
        );
        assert_eq!(
            MuxKey::panel_info_windows_panes(2usize, 5usize).format_static(Locale::En),
            "2 windows · 5 panes"
        );
        assert_eq!(
            MuxKey::panel_info_clients(1usize).format_static(Locale::En),
            "1 attached client"
        );
        assert_eq!(
            MuxKey::panel_info_clients(3usize).format_static(Locale::En),
            "3 attached clients"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(0usize).format_static(Locale::En),
            "0 saved mux profiles"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(1usize).format_static(Locale::En),
            "1 saved mux profile"
        );
        assert_eq!(
            MuxKey::settings_saved_profiles(2usize).format_static(Locale::ZhCn),
            "已保存 2 个复用器配置"
        );
    }
}
