//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.notifications`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & notification payload translation keys for `pawsh.notifications` (`notifications.*`).
    pub catalog NotificationsKey (namespace = "notifications") {
        PluginName => "plugin.name" {
            en: "Command Notifications",
            zh_cn: "命令完成通知",
        },
        PluginDescription => "plugin.description" {
            en: "Show native OS system notifications when long-running terminal commands finish or apps send OSC 9/99/777 alerts.",
            zh_cn: "当耗时较长的终端命令执行结束或应用发送 OSC 9/99/777 通知时，推送原生操作系统桌面通知。",
        },
        TabTitle => "tab.title" {
            en: "Notifications",
            zh_cn: "系统通知",
        },
        ToastSucceeded => "toast.succeeded" {
            en: "Command succeeded",
            zh_cn: "命令执行成功",
        },
        ToastSucceededDur => "toast.succeeded_dur" (fn toast_succeeded_dur(duration)) {
            en: "Command succeeded · {duration}",
            zh_cn: "命令执行成功 · {duration}",
        },
        ToastFailed => "toast.failed" {
            en: "Command failed",
            zh_cn: "命令执行失败",
        },
        ToastFailedDur => "toast.failed_dur" (fn toast_failed_dur(duration)) {
            en: "Command failed · {duration}",
            zh_cn: "命令执行失败 · {duration}",
        },
        ToastFailedCode => "toast.failed_code" (fn toast_failed_code(code)) {
            en: "Command failed (exit {code})",
            zh_cn: "命令执行失败 (退出码 {code})",
        },
        ToastFailedCodeDur => "toast.failed_code_dur" (fn toast_failed_code_dur(code, duration)) {
            en: "Command failed (exit {code}) · {duration}",
            zh_cn: "命令执行失败 (退出码 {code}) · {duration}",
        },
        ToastBodyWithCmd => "toast.body_with_cmd" (fn toast_body_with_cmd(command, session)) {
            en: "{command} — {session}",
            zh_cn: "{command} — {session}",
        },
        ToastBodySessionOnly => "toast.body_session_only" (fn toast_body_session_only(session)) {
            en: "Session: {session}",
            zh_cn: "会话：{session}",
        },
        ToastBellTitle => "toast.bell_title" {
            en: "Terminal Bell",
            zh_cn: "终端响铃",
        },
        ToastBellBody => "toast.bell_body" (fn toast_bell_body(session)) {
            en: "Bell received in {session}",
            zh_cn: "{session} 收到响铃信号",
        },
        ToastOscTitle => "toast.osc_title" {
            en: "Terminal Notification",
            zh_cn: "终端通知",
        },
        ToastOscTitleSession => "toast.osc_title_session" (fn toast_osc_title_session(session)) {
            en: "Terminal Notification · {session}",
            zh_cn: "终端通知 · {session}",
        },
        ToastOscCriticalPrefix => "toast.osc_critical_prefix" (fn toast_osc_critical_prefix(title)) {
            en: "[Critical] {title}",
            zh_cn: "[紧急] {title}",
        },
        ToastOscBodyWithSession => "toast.osc_body_with_session" (fn toast_osc_body_with_session(body, session)) {
            en: "{body} — {session}",
            zh_cn: "{body} — {session}",
        },
        ToastTestTitle => "toast.test_title" {
            en: "Pawsh Notifications Ready",
            zh_cn: "Pawsh 系统通知已就绪",
        },
        ToastTestBody => "toast.test_body" {
            en: "System notifications are active and will alert you when commands finish.",
            zh_cn: "系统通知已启用，命令执行完成后将通过桌面通知提醒您。",
        },
        SettingsSectionGeneral => "settings.section.general" {
            en: "COMMAND NOTIFICATIONS",
            zh_cn: "命令完成通知",
        },
        SettingsEnabledTitle => "settings.enabled.title" {
            en: "Enable System Notifications",
            zh_cn: "启用系统通知",
        },
        SettingsSectionTriggers => "settings.section.triggers" {
            en: "TRIGGER RULES",
            zh_cn: "触发规则",
        },
        SettingsFocusScopeTitle => "settings.focus_scope.title" {
            en: "When to Notify",
            zh_cn: "通知时机",
        },
        SettingsFocusScopeUnfocusedOrTab => "settings.focus_scope.unfocused_or_tab" {
            en: "Background / Unfocused",
            zh_cn: "后台标签 / 失焦",
        },
        SettingsFocusScopeUnfocusedWindow => "settings.focus_scope.unfocused_window" {
            en: "Unfocused Window",
            zh_cn: "仅窗口失焦",
        },
        SettingsFocusScopeAlways => "settings.focus_scope.always" {
            en: "Always",
            zh_cn: "始终通知",
        },
        SettingsStatusFilterTitle => "settings.status_filter.title" {
            en: "Exit Status Filter",
            zh_cn: "退出状态过滤",
        },
        SettingsStatusFilterAll => "settings.status_filter.all" {
            en: "All",
            zh_cn: "全部",
        },
        SettingsStatusFilterFailed => "settings.status_filter.failed" {
            en: "Failed Only",
            zh_cn: "仅失败",
        },
        SettingsStatusFilterSucceeded => "settings.status_filter.succeeded" {
            en: "Succeeded Only",
            zh_cn: "仅成功",
        },
        SettingsMinDurationTitle => "settings.min_duration.title" {
            en: "Minimum Command Duration",
            zh_cn: "最短命令耗时阈值",
        },
        SettingsSectionOsc => "settings.section.osc" {
            en: "TERMINAL PROTOCOLS (OSC 9 / 99 / 777)",
            zh_cn: "终端协议通知（OSC 9 / 99 / 777）",
        },
        SettingsOscEnabledTitle => "settings.osc.enabled.title" {
            en: "Allow Terminal App Notifications",
            zh_cn: "允许终端应用发送桌面通知",
        },
        SettingsOscMinUrgencyTitle => "settings.osc.min_urgency.title" {
            en: "Minimum Urgency Level",
            zh_cn: "最低紧急程度",
        },
        SettingsOscUrgencyLow => "settings.osc.urgency.low" {
            en: "Low",
            zh_cn: "低",
        },
        SettingsOscUrgencyNormal => "settings.osc.urgency.normal" {
            en: "Normal",
            zh_cn: "普通",
        },
        SettingsOscUrgencyCritical => "settings.osc.urgency.critical" {
            en: "Critical",
            zh_cn: "紧急",
        },
        SettingsOscCriticalAlwaysTitle => "settings.osc.critical_always.title" {
            en: "Always Deliver Critical Alerts",
            zh_cn: "始终推送紧急通知",
        },
        SettingsOscCriticalAlwaysSubtitle => "settings.osc.critical_always.subtitle" {
            en: "Even when focused",
            zh_cn: "聚焦时也推送",
        },
        SettingsOscCooldownTitle => "settings.osc.cooldown.title" {
            en: "Per-Session Rate-Limit Cooldown",
            zh_cn: "单会话限流冷却时间",
        },
        SettingsSectionContent => "settings.section.content" {
            en: "CONTENT & FALLBACK",
            zh_cn: "通知内容与回退",
        },
        SettingsIncludeCmdTitle => "settings.include_cmd.title" {
            en: "Include Command Text",
            zh_cn: "显示命令文本",
        },
        SettingsIncludeExitTitle => "settings.include_exit.title" {
            en: "Include Exit Code",
            zh_cn: "显示退出码",
        },
        SettingsBellTitle => "settings.bell.title" {
            en: "Also Notify on Terminal Bell (BEL)",
            zh_cn: "收到终端响铃 (BEL) 时也发送通知",
        },
        SettingsBellSubtitle => "settings.bell.subtitle" {
            en: "1.5s cooldown",
            zh_cn: "1.5 秒冷却",
        },
        SettingsSectionFilters => "settings.section.filters" {
            en: "IGNORED COMMANDS",
            zh_cn: "忽略的命令",
        },
        SettingsIgnoredPlaceholder => "settings.ignored.placeholder" {
            en: "vim, nvim, less, top, htop, ssh, tmux",
            zh_cn: "vim, nvim, less, top, htop, ssh, tmux",
        },
        SettingsSectionHistory => "settings.section.history" {
            en: "RECENT NOTIFICATION HISTORY",
            zh_cn: "最近通知历史",
        },
        SettingsHistoryClear => "settings.history.clear" {
            en: "Clear History",
            zh_cn: "清空历史",
        },
        SettingsHistoryCount => "settings.history.count" (fn settings_history_count(count)) {
            en: "{count} recent",
            zh_cn: "最近 {count} 条",
        },
        SettingsHistoryEmptyTitle => "settings.history.empty_title" {
            en: "No notifications yet",
            zh_cn: "暂无通知记录",
        },
        SettingsHistorySourceOsc9 => "settings.history.source.osc9" {
            en: "OSC 9",
            zh_cn: "OSC 9",
        },
        SettingsHistorySourceOsc99 => "settings.history.source.osc99" {
            en: "OSC 99",
            zh_cn: "OSC 99",
        },
        SettingsHistorySourceOsc777 => "settings.history.source.osc777" {
            en: "OSC 777",
            zh_cn: "OSC 777",
        },
        SettingsHistorySourceCmd => "settings.history.source.cmd" {
            en: "OSC 133",
            zh_cn: "OSC 133",
        },
        SettingsHistorySourceBell => "settings.history.source.bell" {
            en: "BEL",
            zh_cn: "响铃",
        },
        SettingsHistorySourceTest => "settings.history.source.test" {
            en: "Test",
            zh_cn: "测试",
        },
        SettingsHistoryFocusTooltip => "settings.history.focus_tooltip" {
            en: "Jump to session",
            zh_cn: "跳转到对应会话",
        },
        SettingsOsc133Hint => "settings.osc133_hint" {
            en: "Requires OSC 133 shell integration (configurable under Command Blocks).",
            zh_cn: "依赖 OSC 133 Shell 集成（可在「命令块」中配置）。",
        },
        SettingsOpenCommandBlocks => "settings.open_command_blocks" {
            en: "Shell Integration",
            zh_cn: "配置 Shell 集成",
        },
        SettingsTestButton => "settings.test_button" {
            en: "Send Test Notification",
            zh_cn: "发送测试通知",
        },
        SettingsTestSent => "settings.test_sent" {
            en: "Test notification dispatched",
            zh_cn: "已发送测试通知",
        },
        SettingsSentCount => "settings.sent_count" (fn settings_sent_count(count)) {
            en: "{count} sent",
            zh_cn: "已发送 {count} 条",
        },
        SettingsReset => "settings.reset" {
            en: "Reset Defaults",
            zh_cn: "恢复默认",
        },
    }
}

pawsh_core::define_catalog! {
    /// Typed command metadata translation keys for `pawsh.notifications` (`cmd.*`).
    pub catalog NotificationsCmdKey (namespace = "cmd") {
        ToggleTitle => "notifications.toggle.title" {
            en: "Toggle Command Notifications",
            zh_cn: "切换命令完成通知",
        },
        ToggleDesc => "notifications.toggle.desc" {
            en: "Enable or disable native OS notifications when terminal commands finish",
            zh_cn: "启用或禁用终端命令执行完成后的原生操作系统通知",
        },
        TestTitle => "notifications.test.title" {
            en: "Send Test System Notification",
            zh_cn: "发送测试系统通知",
        },
        TestDesc => "notifications.test.desc" {
            en: "Dispatch a test OS notification to verify notification center delivery",
            zh_cn: "发送一条测试通知以验证桌面通知中心接收状态",
        },
        OpenSettingsTitle => "notifications.open_settings.title" {
            en: "Open Notification Settings",
            zh_cn: "打开系统通知设置",
        },
        OpenSettingsDesc => "notifications.open_settings.desc" {
            en: "Configure command completion and OSC 9/99/777 notification rules, cooldown, and history",
            zh_cn: "配置命令完成与 OSC 9/99/777 通知规则、限流冷却及通知历史",
        },
    }
}

pub const BUNDLE_EN: TranslationBundle = NotificationsKey::BUNDLE_EN;
pub const BUNDLE_ZH_CN: TranslationBundle = NotificationsKey::BUNDLE_ZH_CN;
pub const CMD_BUNDLE_EN: TranslationBundle = NotificationsCmdKey::BUNDLE_EN;
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = NotificationsCmdKey::BUNDLE_ZH_CN;

pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(NotificationsKey);
        pawsh_core::assert_catalog_valid!(NotificationsCmdKey);
    }
}
