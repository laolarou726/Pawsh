//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.notifications`.

use pawsh_core::{Locale, TranslationBundle};

pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "notifications",
    Locale::En,
    &[
        ("plugin.name", "Command Notifications"),
        (
            "plugin.description",
            "Show native OS system notifications when long-running terminal commands finish.",
        ),
        ("tab.title", "Notifications"),
        ("toast.succeeded", "Command succeeded"),
        ("toast.succeeded_dur", "Command succeeded · {duration}"),
        ("toast.failed", "Command failed"),
        ("toast.failed_dur", "Command failed · {duration}"),
        ("toast.failed_code", "Command failed (exit {code})"),
        (
            "toast.failed_code_dur",
            "Command failed (exit {code}) · {duration}",
        ),
        ("toast.body_with_cmd", "{command} — {session}"),
        ("toast.body_session_only", "Session: {session}"),
        ("toast.bell_title", "Terminal Bell"),
        ("toast.bell_body", "Bell received in {session}"),
        ("toast.test_title", "Pawsh Notifications Ready"),
        (
            "toast.test_body",
            "System notifications are active and will alert you when commands finish.",
        ),
        ("settings.section.general", "COMMAND NOTIFICATIONS"),
        ("settings.enabled.title", "Enable System Notifications"),
        (
            "settings.enabled.subtitle",
            "Send native OS alerts when OSC 133 shell commands complete",
        ),
        ("settings.section.triggers", "TRIGGER RULES"),
        ("settings.focus_scope.title", "When to Notify"),
        (
            "settings.focus_scope.subtitle",
            "Choose whether alerts trigger only for background tabs/unfocused windows or always",
        ),
        (
            "settings.focus_scope.unfocused_or_tab",
            "Background / Unfocused",
        ),
        ("settings.focus_scope.unfocused_window", "Unfocused Window"),
        ("settings.focus_scope.always", "Always"),
        ("settings.status_filter.title", "Exit Status Filter"),
        (
            "settings.status_filter.subtitle",
            "Notify on all finished commands, only failures, or only successes",
        ),
        ("settings.status_filter.all", "All"),
        ("settings.status_filter.failed", "Failed Only"),
        ("settings.status_filter.succeeded", "Succeeded Only"),
        ("settings.min_duration.title", "Minimum Command Duration"),
        (
            "settings.min_duration.subtitle",
            "Skip fast commands shorter than this threshold (0s notifies every command)",
        ),
        ("settings.section.content", "CONTENT & FALLBACK"),
        ("settings.include_cmd.title", "Include Command Text"),
        (
            "settings.include_cmd.subtitle",
            "Show a truncated preview of the executed command in the notification body",
        ),
        ("settings.include_exit.title", "Include Exit Code"),
        (
            "settings.include_exit.subtitle",
            "Display non-zero exit codes in the notification title for failed commands",
        ),
        ("settings.bell.title", "Also Notify on Terminal Bell (BEL)"),
        (
            "settings.bell.subtitle",
            "Fallback alert for shells or SSH hosts without OSC 133 integration (1.5s cooldown)",
        ),
        ("settings.section.filters", "IGNORED COMMANDS"),
        (
            "settings.ignored.subtitle",
            "Comma-separated program names (such as interactive editors or pagers) that never trigger alerts",
        ),
        (
            "settings.ignored.placeholder",
            "vim, nvim, less, top, htop, ssh, tmux",
        ),
        (
            "settings.osc133_hint",
            "Command completion detection uses OSC 133 shell integration. Configure your local shells in one click under Command Blocks.",
        ),
        ("settings.open_command_blocks", "Shell Integration"),
        ("settings.test_button", "Send Test Notification"),
        ("settings.test_sent", "Test notification dispatched"),
        ("settings.sent_count", "{count} sent"),
        ("settings.reset", "Reset Defaults"),
    ],
);

pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "notifications",
    Locale::ZhCn,
    &[
        ("plugin.name", "命令完成通知"),
        (
            "plugin.description",
            "当耗时较长的终端命令执行结束时，发送原生操作系统桌面通知。",
        ),
        ("tab.title", "系统通知"),
        ("toast.succeeded", "命令执行成功"),
        ("toast.succeeded_dur", "命令执行成功 · {duration}"),
        ("toast.failed", "命令执行失败"),
        ("toast.failed_dur", "命令执行失败 · {duration}"),
        ("toast.failed_code", "命令执行失败 (退出码 {code})"),
        (
            "toast.failed_code_dur",
            "命令执行失败 (退出码 {code}) · {duration}",
        ),
        ("toast.body_with_cmd", "{command} — {session}"),
        ("toast.body_session_only", "会话：{session}"),
        ("toast.bell_title", "终端响铃"),
        ("toast.bell_body", "{session} 收到响铃信号"),
        ("toast.test_title", "Pawsh 系统通知已就绪"),
        (
            "toast.test_body",
            "系统通知已启用，命令执行完成后将通过桌面通知提醒您。",
        ),
        ("settings.section.general", "命令完成通知"),
        ("settings.enabled.title", "启用系统通知"),
        (
            "settings.enabled.subtitle",
            "当 OSC 133 Shell 命令执行完成时推送原生桌面通知",
        ),
        ("settings.section.triggers", "触发规则"),
        ("settings.focus_scope.title", "通知时机"),
        (
            "settings.focus_scope.subtitle",
            "选择仅在后台标签页或窗口失焦时提醒，或者始终提醒",
        ),
        ("settings.focus_scope.unfocused_or_tab", "后台标签 / 失焦"),
        ("settings.focus_scope.unfocused_window", "仅窗口失焦"),
        ("settings.focus_scope.always", "始终通知"),
        ("settings.status_filter.title", "退出状态过滤"),
        (
            "settings.status_filter.subtitle",
            "针对全部已结束命令、仅失败命令或仅成功命令触发通知",
        ),
        ("settings.status_filter.all", "全部"),
        ("settings.status_filter.failed", "仅失败"),
        ("settings.status_filter.succeeded", "仅成功"),
        ("settings.min_duration.title", "最短命令耗时阈值"),
        (
            "settings.min_duration.subtitle",
            "跳过执行时间短于此阈值的快速命令（设为 0s 则全部通知）",
        ),
        ("settings.section.content", "通知内容与回退"),
        ("settings.include_cmd.title", "显示命令文本"),
        (
            "settings.include_cmd.subtitle",
            "在通知正文中附带已执行命令的单行预览（敏感场景可关闭）",
        ),
        ("settings.include_exit.title", "显示退出码"),
        (
            "settings.include_exit.subtitle",
            "命令执行失败时在通知标题中显示非零退出码",
        ),
        ("settings.bell.title", "收到终端响铃 (BEL) 时也发送通知"),
        (
            "settings.bell.subtitle",
            "适用于未安装 OSC 133 集成的 Shell 或远程 SSH 主机（1.5 秒冷却防刷屏）",
        ),
        ("settings.section.filters", "忽略的命令"),
        (
            "settings.ignored.subtitle",
            "以逗号分隔的程序名称列表（如交互式编辑器或分页器），退出时不会触发通知",
        ),
        (
            "settings.ignored.placeholder",
            "vim, nvim, less, top, htop, ssh, tmux",
        ),
        (
            "settings.osc133_hint",
            "命令完成检测依赖 OSC 133 Shell 集成，可在「命令块」设置中一键自动配置本地 Shell。",
        ),
        ("settings.open_command_blocks", "配置 Shell 集成"),
        ("settings.test_button", "发送测试通知"),
        ("settings.test_sent", "已发送测试通知"),
        ("settings.sent_count", "已发送 {count} 条"),
        ("settings.reset", "恢复默认"),
    ],
);

pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("notifications.toggle.title", "Toggle Command Notifications"),
        (
            "notifications.toggle.desc",
            "Enable or disable native OS notifications when terminal commands finish",
        ),
        ("notifications.test.title", "Send Test System Notification"),
        (
            "notifications.test.desc",
            "Dispatch a test OS notification to verify notification center delivery",
        ),
        (
            "notifications.open_settings.title",
            "Open Notification Settings",
        ),
        (
            "notifications.open_settings.desc",
            "Configure command completion notification rules, duration threshold, and filters",
        ),
    ],
);

pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("notifications.toggle.title", "切换命令完成通知"),
        (
            "notifications.toggle.desc",
            "启用或禁用终端命令执行完成后的原生操作系统通知",
        ),
        ("notifications.test.title", "发送测试系统通知"),
        (
            "notifications.test.desc",
            "发送一条测试通知以验证桌面通知中心接收状态",
        ),
        ("notifications.open_settings.title", "打开系统通知设置"),
        (
            "notifications.open_settings.desc",
            "配置命令完成通知触发条件、最短耗时阈值及忽略命令列表",
        ),
    ],
);

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];
