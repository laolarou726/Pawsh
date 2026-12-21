//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.mux`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "mux",
    Locale::En,
    &[
        // Mode labels
        ("mode.tmux_cc", "tmux -CC"),
        ("mode.pawsh_mux", "Pawsh Mux"),
        // Status bar badge
        (
            "status.tmux_badge",
            "tmux -CC · {session} ({windows}w/{panes}p)",
        ),
        ("status.tmux_badge_short", "tmux -CC · {session}"),
        ("status.mux_badge", "Mux · {session} ({clients})"),
        ("status.mux_badge_short", "Mux · {session}"),
        ("status.paused", "paused"),
        // Panel modal
        ("panel.title", "Terminal Multiplexer"),
        (
            "panel.subtitle",
            "Attach native iTerm2-style tmux -CC sessions or persistent headless Pawsh Mux sessions.",
        ),
        ("panel.tab_tmux", "tmux -CC Control Mode"),
        ("panel.tab_daemon", "Pawsh Mux Daemon"),
        ("panel.sec_tmux_attach", "Attach / Start tmux -CC Session"),
        (
            "panel.sec_daemon_attach",
            "Connect / Create Persistent Mux Session",
        ),
        ("panel.sec_active_sessions", "Active Mux Sessions"),
        ("panel.no_active", "No active multiplexer sessions."),
        ("panel.field_session", "Session Name"),
        ("panel.placeholder_session", "main"),
        (
            "panel.field_ssh_host",
            "SSH Host (optional, for remote tmux -CC)",
        ),
        (
            "panel.placeholder_ssh_host",
            "ubuntu@prod-01 (leave blank for local)",
        ),
        ("panel.field_endpoint", "Daemon Endpoint (optional)"),
        (
            "panel.placeholder_endpoint",
            "127.0.0.1:0 or local socket path",
        ),
        ("panel.btn_attach_tmux", "Attach tmux -CC"),
        ("panel.btn_attach_mux", "Attach / Create Mux"),
        ("panel.btn_detach", "Detach Active"),
        ("panel.btn_close", "Close"),
        ("panel.tooltip_close", "Close"),
        ("panel.footer_hint", "Tab next field · ↵ Attach · Esc Close"),
        ("panel.error_session_required", "Session name is required."),
        (
            "panel.error_session_invalid",
            "Session name may only contain letters, digits, '.', '_', '-', or ':'.",
        ),
        (
            "panel.info_windows_panes",
            "{windows} windows · {panes} panes",
        ),
        ("panel.info_clients", "{clients} attached client(s)"),
        // Settings tab
        ("settings.tab_label", "Multiplexer"),
        ("settings.sec_tmux", "TMUX -CC CONTROL MODE"),
        ("settings.sec_daemon", "HEADLESS PAWSH-MUX-SERVER"),
        ("settings.tmux_binary_title", "tmux Executable"),
        (
            "settings.tmux_binary_desc",
            "Binary invoked when attaching local tmux -CC control-mode sessions.",
        ),
        (
            "settings.sync_layout_title",
            "Native Split-Pane Layout Sync",
        ),
        (
            "settings.sync_layout_desc",
            "Map tmux %layout-change trees directly into Pawsh native split panes.",
        ),
        (
            "settings.scrollback_title",
            "Daemon Scrollback Replay Buffer",
        ),
        (
            "settings.scrollback_desc",
            "Ring-buffered output retained per persistent session for instant re-attach replay.",
        ),
        ("settings.scrollback_kb", "{kb} KiB"),
        ("settings.open_panel", "Open Multiplexer Panel"),
        ("settings.saved_profiles", "{count} saved mux profile(s)"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "mux",
    Locale::ZhCn,
    &[
        // Mode labels
        ("mode.tmux_cc", "tmux -CC"),
        ("mode.pawsh_mux", "Pawsh 复用器"),
        // Status bar badge
        (
            "status.tmux_badge",
            "tmux -CC · {session} ({windows}窗/{panes}格)",
        ),
        ("status.tmux_badge_short", "tmux -CC · {session}"),
        ("status.mux_badge", "Mux · {session} ({clients})"),
        ("status.mux_badge_short", "Mux · {session}"),
        ("status.paused", "已暂停"),
        // Panel modal
        ("panel.title", "终端复用器"),
        (
            "panel.subtitle",
            "原生接入 iTerm2 风格 tmux -CC 控制模式或无头持久化 Pawsh Mux 会话。",
        ),
        ("panel.tab_tmux", "tmux -CC 控制模式"),
        ("panel.tab_daemon", "Pawsh Mux 守护服务"),
        ("panel.sec_tmux_attach", "接入 / 启动 tmux -CC 会话"),
        ("panel.sec_daemon_attach", "连接 / 创建持久化 Mux 会话"),
        ("panel.sec_active_sessions", "活动复用器会话"),
        ("panel.no_active", "当前暂无活动的终端复用器会话。"),
        ("panel.field_session", "会话名称"),
        ("panel.placeholder_session", "main"),
        (
            "panel.field_ssh_host",
            "SSH 主机（可选，用于远程 tmux -CC）",
        ),
        (
            "panel.placeholder_ssh_host",
            "ubuntu@prod-01（留空表示本机）",
        ),
        ("panel.field_endpoint", "守护服务端点（可选）"),
        ("panel.placeholder_endpoint", "127.0.0.1:0 或本地套接字路径"),
        ("panel.btn_attach_tmux", "接入 tmux -CC"),
        ("panel.btn_attach_mux", "接入 / 创建 Mux"),
        ("panel.btn_detach", "分离当前会话"),
        ("panel.btn_close", "关闭"),
        ("panel.tooltip_close", "关闭"),
        ("panel.footer_hint", "Tab 切换输入框 · ↵ 接入 · Esc 关闭"),
        ("panel.error_session_required", "请填写会话名称。"),
        (
            "panel.error_session_invalid",
            "会话名称仅支持字母、数字及 '.'、'_'、'-'、':'。",
        ),
        (
            "panel.info_windows_panes",
            "{windows} 个窗口 · {panes} 个窗格",
        ),
        ("panel.info_clients", "{clients} 个已连接客户端"),
        // Settings tab
        ("settings.tab_label", "终端复用器"),
        ("settings.sec_tmux", "TMUX -CC 控制模式"),
        ("settings.sec_daemon", "无头 PAWSH-MUX-SERVER 守护服务"),
        ("settings.tmux_binary_title", "tmux 可执行文件"),
        (
            "settings.tmux_binary_desc",
            "启动本地 tmux -CC 控制模式会话时调用的命令路径。",
        ),
        ("settings.sync_layout_title", "原生分屏布局同步"),
        (
            "settings.sync_layout_desc",
            "将 tmux 的 %layout-change 布局树直接映射为 Pawsh 原生分屏。",
        ),
        ("settings.scrollback_title", "守护服务回放环形缓冲区"),
        (
            "settings.scrollback_desc",
            "为每个持久化会话保留的环形输出缓存，重连时即时回放历史输出。",
        ),
        ("settings.scrollback_kb", "{kb} KiB"),
        ("settings.open_panel", "打开复用器控制面板"),
        ("settings.saved_profiles", "已保存 {count} 个复用器配置"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("category.mux", "Multiplexer"),
        (
            "pawsh.mux.open_panel.title",
            "Open Multiplexer Control Panel",
        ),
        (
            "pawsh.mux.open_panel.desc",
            "Manage tmux -CC control mode and persistent Pawsh Mux daemon sessions",
        ),
        (
            "pawsh.mux.attach_tmux_cc.title",
            "Attach tmux -CC Control Mode",
        ),
        (
            "pawsh.mux.attach_tmux_cc.desc",
            "Attach to or create a native tmux -CC control-mode session",
        ),
        (
            "pawsh.mux.detach.title",
            "Detach Active Multiplexer Session",
        ),
        (
            "pawsh.mux.detach.desc",
            "Detach cleanly from the active tmux -CC or Pawsh Mux session without killing processes",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("category.mux", "终端复用器"),
        ("pawsh.mux.open_panel.title", "打开终端复用器控制面板"),
        (
            "pawsh.mux.open_panel.desc",
            "管理 tmux -CC 控制模式与持久化 Pawsh Mux 守护会话",
        ),
        ("pawsh.mux.attach_tmux_cc.title", "接入 tmux -CC 控制模式"),
        (
            "pawsh.mux.attach_tmux_cc.desc",
            "接入或创建原生分屏同步的 tmux -CC 控制模式会话",
        ),
        ("pawsh.mux.detach.title", "分离当前复用器会话"),
        (
            "pawsh.mux.detach.desc",
            "安全分离当前活动的 tmux -CC 或 Pawsh Mux 会话，后台进程保持运行",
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
        assert_eq!(en_keys, zh_keys, "mux EN/ZH keys must match 1:1");
        assert_eq!(en_keys.len(), BUNDLE_EN.entries.len());
        assert_eq!(zh_keys.len(), BUNDLE_ZH_CN.entries.len());
        assert!(BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));

        let cmd_en: BTreeSet<&str> = CMD_BUNDLE_EN.entries.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_BUNDLE_ZH_CN.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en, cmd_zh, "mux cmd EN/ZH keys must match 1:1");
        assert_eq!(cmd_en.len(), CMD_BUNDLE_EN.entries.len());
        assert_eq!(cmd_zh.len(), CMD_BUNDLE_ZH_CN.entries.len());
        assert!(CMD_BUNDLE_EN.entries.iter().all(|(_, v)| !v.is_empty()));
        assert!(CMD_BUNDLE_ZH_CN.entries.iter().all(|(_, v)| !v.is_empty()));
    }
}
