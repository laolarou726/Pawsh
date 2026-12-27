//! English (`en`) and Simplified Chinese (`zh-CN`) translation catalogs for `pawsh.notifications`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Typed UI & notification payload translation keys for `pawsh.notifications` (`notifications.*`).
    pub catalog NotificationsKey (namespace = "notifications") {
        PluginName => "plugin.name" {
            en: "Command Notifications",
            zh_cn: "命令与远程通知",
        },
        PluginDescription => "plugin.description" {
            en: "Show native OS notifications, silence/activity alerts, and keychain-backed remote push channels (ntfy, Webhook, Slack, Telegram).",
            zh_cn: "支持原生系统通知、终端静默与后台活动提醒，以及基于系统钥匙串的远程推送（ntfy、Webhook、Slack、Telegram）。",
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
        ToastSilenceTitle => "toast.silence_title" (fn toast_silence_title(session)) {
            en: "Silence Alert · {session}",
            zh_cn: "静默提醒 · {session}",
        },
        ToastSilenceBody => "toast.silence_body" (fn toast_silence_body(seconds, session)) {
            en: "No terminal output for {seconds}s in {session}",
            zh_cn: "{session} 已连续 {seconds} 秒无输出",
        },
        ToastActivityTitle => "toast.activity_title" (fn toast_activity_title(session)) {
            en: "Background Activity · {session}",
            zh_cn: "后台活动提醒 · {session}",
        },
        ToastActivityBody => "toast.activity_body" (fn toast_activity_body(session)) {
            en: "New output appeared in background tab {session}",
            zh_cn: "后台标签页 {session} 出现新输出",
        },
        ToastWatchArmedSilence => "toast.watch_armed_silence" (fn toast_watch_armed_silence(seconds)) {
            en: "Silence alert armed ({seconds}s)",
            zh_cn: "已开启静默提醒（{seconds} 秒）",
        },
        ToastWatchDisarmedSilence => "toast.watch_disarmed_silence" {
            en: "Silence alert turned off",
            zh_cn: "已关闭静默提醒",
        },
        ToastWatchArmedActivity => "toast.watch_armed_activity" {
            en: "Background activity alert armed",
            zh_cn: "已开启后台活动提醒",
        },
        ToastWatchDisarmedActivity => "toast.watch_disarmed_activity" {
            en: "Background activity alert turned off",
            zh_cn: "已关闭后台活动提醒",
        },
        ToastJumpAction => "toast.jump_action" {
            en: "Switch Tab",
            zh_cn: "切换标签",
        },
        ToastTestTitle => "toast.test_title" {
            en: "Pawsh Notifications Ready",
            zh_cn: "Pawsh 系统通知已就绪",
        },
        ToastTestBody => "toast.test_body" {
            en: "System notifications are active and will alert you when commands finish.",
            zh_cn: "系统通知已启用，命令执行完成后将通过桌面通知提醒您。",
        },
        TabBadgeSilent => "tab.badge.silent" {
            en: "Silent",
            zh_cn: "静默",
        },
        TabBadgeActivity => "tab.badge.activity" {
            en: "New",
            zh_cn: "新输出",
        },
        TabBadgeWatching => "tab.badge.watching" {
            en: "Watch",
            zh_cn: "监控",
        },
        StatusSilenceLabel => "status.silence" (fn status_silence(seconds)) {
            en: "Silence {seconds}s",
            zh_cn: "静默 {seconds}s",
        },
        StatusActivityLabel => "status.activity" {
            en: "Activity",
            zh_cn: "活动监控",
        },
        StatusBothLabel => "status.both" (fn status_both(seconds)) {
            en: "Silence {seconds}s + Activity",
            zh_cn: "静默 {seconds}s + 活动",
        },
        StatusTooltip => "status.tooltip" {
            en: "Open notification & alert settings",
            zh_cn: "打开通知与提醒设置",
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
        SettingsSectionAlerts => "settings.section.alerts" {
            en: "SILENCE & ACTIVITY ALERTS",
            zh_cn: "静默与后台活动提醒",
        },
        SettingsSilenceThresholdTitle => "settings.alerts.silence_threshold.title" {
            en: "Silence Alert Threshold",
            zh_cn: "静默判定时长",
        },
        SettingsSilenceThresholdSubtitle => "settings.alerts.silence_threshold.subtitle" {
            en: "Alert once when a watched tab emits zero output for this long (10–3600s)",
            zh_cn: "监控中的标签页连续无输出达到该时长后提醒一次（10–3600 秒）",
        },
        SettingsActivityGlobalTitle => "settings.alerts.activity_global.title" {
            en: "Watch All Background Tabs for Activity",
            zh_cn: "监控全部后台标签页的新输出",
        },
        SettingsActivityGlobalSubtitle => "settings.alerts.activity_global.subtitle" {
            en: "Opt-in global watch; clears automatically when you switch back to the tab",
            zh_cn: "全局可选监控；切回该标签页后自动清除提醒状态",
        },
        SettingsActivityCooldownTitle => "settings.alerts.activity_cooldown.title" {
            en: "Activity Alert Cooldown",
            zh_cn: "活动提醒防抖冷却",
        },
        SettingsInAppToastTitle => "settings.alerts.in_app_toast.title" {
            en: "Show In-App Toast Banner",
            zh_cn: "显示应用内浮层提醒",
        },
        SettingsAlertsActiveCount => "settings.alerts.active_count" (fn settings_alerts_active_count(count)) {
            en: "{count} watched",
            zh_cn: "{count} 个监控中",
        },
        SettingsAlertsToggleCurrentSilence => "settings.alerts.toggle_current_silence" {
            en: "Toggle Current Tab Silence",
            zh_cn: "切换当前标签静默监控",
        },
        SettingsAlertsToggleCurrentActivity => "settings.alerts.toggle_current_activity" {
            en: "Toggle Current Tab Activity",
            zh_cn: "切换当前标签活动监控",
        },
        SettingsSectionPush => "settings.section.push" {
            en: "REMOTE PUSH CHANNELS",
            zh_cn: "远程推送渠道",
        },
        SettingsPushSecurityBadge => "settings.push.security_badge" {
            en: "OS Keychain Only · P1.5 Redacted",
            zh_cn: "仅存系统钥匙串 · P1.5 自动脱敏",
        },
        SettingsPushRoutingTitle => "settings.push.routing.title" {
            en: "Events Forwarded to Remote Push",
            zh_cn: "远程推送触发事件",
        },
        SettingsPushOnCommandTitle => "settings.push.on_command.title" {
            en: "Long-Command Completion",
            zh_cn: "长耗时命令完成",
        },
        SettingsPushOnTriggerTitle => "settings.push.on_trigger.title" {
            en: "Trigger Matches & Terminal Alerts",
            zh_cn: "触发器匹配与终端应用通知",
        },
        SettingsPushOnSilenceTitle => "settings.push.on_silence.title" {
            en: "Silence Alerts",
            zh_cn: "静默提醒",
        },
        SettingsPushOnActivityTitle => "settings.push.on_activity.title" {
            en: "Background Activity Alerts",
            zh_cn: "后台活动提醒",
        },
        SettingsPushChannelNtfy => "settings.push.channel.ntfy" {
            en: "ntfy",
            zh_cn: "ntfy",
        },
        SettingsPushChannelWebhook => "settings.push.channel.webhook" {
            en: "Webhook",
            zh_cn: "Webhook",
        },
        SettingsPushChannelSlack => "settings.push.channel.slack" {
            en: "Slack",
            zh_cn: "Slack",
        },
        SettingsPushChannelTelegram => "settings.push.channel.telegram" {
            en: "Telegram",
            zh_cn: "Telegram",
        },
        SettingsPushChannelEnable => "settings.push.channel.enable" (fn settings_push_channel_enable(channel)) {
            en: "Enable {channel} Push",
            zh_cn: "启用 {channel} 推送",
        },
        SettingsPushNtfyServer => "settings.push.ntfy.server" {
            en: "Server URL",
            zh_cn: "服务器地址",
        },
        SettingsPushNtfyServerPlaceholder => "settings.push.ntfy.server_placeholder" {
            en: "https://ntfy.sh",
            zh_cn: "https://ntfy.sh",
        },
        SettingsPushNtfyTopic => "settings.push.ntfy.topic" {
            en: "Topic",
            zh_cn: "订阅主题 (Topic)",
        },
        SettingsPushNtfyTopicPlaceholder => "settings.push.ntfy.topic_placeholder" {
            en: "my-pawsh-alerts",
            zh_cn: "my-pawsh-alerts",
        },
        SettingsPushNtfyPriority => "settings.push.ntfy.priority" {
            en: "Priority",
            zh_cn: "优先级",
        },
        SettingsPushNtfyPriorityMin => "settings.push.ntfy.priority.min" {
            en: "Min",
            zh_cn: "最低",
        },
        SettingsPushNtfyPriorityLow => "settings.push.ntfy.priority.low" {
            en: "Low",
            zh_cn: "低",
        },
        SettingsPushNtfyPriorityDefault => "settings.push.ntfy.priority.default" {
            en: "Default",
            zh_cn: "默认",
        },
        SettingsPushNtfyPriorityHigh => "settings.push.ntfy.priority.high" {
            en: "High",
            zh_cn: "高",
        },
        SettingsPushNtfyPriorityUrgent => "settings.push.ntfy.priority.urgent" {
            en: "Urgent",
            zh_cn: "紧急",
        },
        SettingsPushNtfyTags => "settings.push.ntfy.tags" {
            en: "Tags (comma-separated)",
            zh_cn: "标签（逗号分隔）",
        },
        SettingsPushNtfyTagsPlaceholder => "settings.push.ntfy.tags_placeholder" {
            en: "pawsh,terminal",
            zh_cn: "pawsh,terminal",
        },
        SettingsPushNtfyToken => "settings.push.ntfy.token" {
            en: "Access Token (Optional, OS Keychain)",
            zh_cn: "访问令牌（可选，仅存钥匙串）",
        },
        SettingsPushNtfyTokenPlaceholder => "settings.push.ntfy.token_placeholder" {
            en: "tk_...",
            zh_cn: "tk_...",
        },
        SettingsPushWebhookUrl => "settings.push.webhook.url" {
            en: "Webhook URL",
            zh_cn: "Webhook 地址",
        },
        SettingsPushWebhookUrlPlaceholder => "settings.push.webhook.url_placeholder" {
            en: "https://hooks.example.com/pawsh",
            zh_cn: "https://hooks.example.com/pawsh",
        },
        SettingsPushWebhookHeader => "settings.push.webhook.header" {
            en: "Auth Header Name",
            zh_cn: "认证请求头名称",
        },
        SettingsPushWebhookHeaderPlaceholder => "settings.push.webhook.header_placeholder" {
            en: "Authorization",
            zh_cn: "Authorization",
        },
        SettingsPushWebhookBearer => "settings.push.webhook.bearer" {
            en: "Prefix with Bearer",
            zh_cn: "自动添加 Bearer 前缀",
        },
        SettingsPushWebhookSecret => "settings.push.webhook.secret" {
            en: "Auth Token / Secret (Optional, OS Keychain)",
            zh_cn: "认证令牌 / 密钥（可选，仅存钥匙串）",
        },
        SettingsPushWebhookSecretPlaceholder => "settings.push.webhook.secret_placeholder" {
            en: "Enter auth token (never written to config.toml)",
            zh_cn: "输入认证密钥（绝不写入 config.toml）",
        },
        SettingsPushSlackUrl => "settings.push.slack.url" {
            en: "Incoming Webhook URL (OS Keychain Only)",
            zh_cn: "Incoming Webhook 地址（仅存钥匙串）",
        },
        SettingsPushSlackUrlPlaceholder => "settings.push.slack.url_placeholder" {
            en: "https://hooks.slack.com/services/T.../B.../...",
            zh_cn: "https://hooks.slack.com/services/T.../B.../...",
        },
        SettingsPushSlackHint => "settings.push.slack.hint" {
            en: "Slack webhook URLs contain embedded credentials and are stored exclusively in the OS keychain.",
            zh_cn: "Slack Webhook URL 包含内嵌密钥，将仅加密保存于操作系统钥匙串中。",
        },
        SettingsPushTelegramChatId => "settings.push.telegram.chat_id" {
            en: "Chat ID",
            zh_cn: "聊天 ID (Chat ID)",
        },
        SettingsPushTelegramChatIdPlaceholder => "settings.push.telegram.chat_id_placeholder" {
            en: "123456789 or -1001234567890",
            zh_cn: "123456789 或 -1001234567890",
        },
        SettingsPushTelegramToken => "settings.push.telegram.token" {
            en: "Bot Token (OS Keychain Only)",
            zh_cn: "机器人令牌 Bot Token（仅存钥匙串）",
        },
        SettingsPushTelegramTokenPlaceholder => "settings.push.telegram.token_placeholder" {
            en: "123456:ABC-DEF...",
            zh_cn: "123456:ABC-DEF...",
        },
        SettingsPushKeychainStored => "settings.push.keychain.stored" {
            en: "Saved in Keychain",
            zh_cn: "已存入系统钥匙串",
        },
        SettingsPushKeychainMissing => "settings.push.keychain.missing" {
            en: "Not Set",
            zh_cn: "未配置",
        },
        SettingsPushSaveSecret => "settings.push.action.save_secret" {
            en: "Save to Keychain",
            zh_cn: "保存到钥匙串",
        },
        SettingsPushClearSecret => "settings.push.action.clear_secret" {
            en: "Clear Secret",
            zh_cn: "清除密钥",
        },
        SettingsPushSendTest => "settings.push.action.send_test" {
            en: "Send Test Notification",
            zh_cn: "发送测试推送",
        },
        SettingsPushSendingTest => "settings.push.action.sending_test" {
            en: "Sending…",
            zh_cn: "发送中…",
        },
        SettingsPushTestOk => "settings.push.feedback.test_ok" (fn settings_push_test_ok(channel, status)) {
            en: "{channel}: test notification delivered (HTTP {status})",
            zh_cn: "{channel}：测试推送已送达（HTTP {status}）",
        },
        SettingsPushTestErr => "settings.push.feedback.test_err" (fn settings_push_test_err(channel, error)) {
            en: "{channel} failed: {error}",
            zh_cn: "{channel} 发送失败：{error}",
        },
        SettingsPushSecretSaved => "settings.push.feedback.secret_saved" (fn settings_push_secret_saved(channel)) {
            en: "{channel} credential saved securely to OS keychain",
            zh_cn: "{channel} 凭据已安全保存至系统钥匙串",
        },
        SettingsPushSecretCleared => "settings.push.feedback.secret_cleared" (fn settings_push_secret_cleared(channel)) {
            en: "{channel} credential removed from OS keychain",
            zh_cn: "{channel} 凭据已从系统钥匙串移除",
        },
        SettingsPushSecretError => "settings.push.feedback.secret_error" (fn settings_push_secret_error(error)) {
            en: "OS keychain error: {error}",
            zh_cn: "系统钥匙串错误：{error}",
        },
        SettingsSectionOsc => "settings.section.osc" {
            en: "Terminal App Alerts",
            zh_cn: "终端应用通知",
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
            en: "Cooldown",
            zh_cn: "冷却时间",
        },
        SettingsSectionContent => "settings.section.content" {
            en: "Content",
            zh_cn: "通知内容",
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
            en: "Notify on Terminal Bell",
            zh_cn: "终端响铃时发送通知",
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
            en: "History",
            zh_cn: "通知历史",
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
        SettingsHistorySourceSilence => "settings.history.source.silence" {
            en: "Silence",
            zh_cn: "静默",
        },
        SettingsHistorySourceActivity => "settings.history.source.activity" {
            en: "Activity",
            zh_cn: "活动",
        },
        SettingsHistorySourceTrigger => "settings.history.source.trigger" {
            en: "Trigger",
            zh_cn: "触发器",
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
            en: "Requires shell integration.",
            zh_cn: "需要配置 Shell 集成。",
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
            en: "Test notification sent",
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
            en: "Enable or disable command notifications",
            zh_cn: "启用或禁用命令完成通知",
        },
        TestTitle => "notifications.test.title" {
            en: "Send Test System Notification",
            zh_cn: "发送测试系统通知",
        },
        TestDesc => "notifications.test.desc" {
            en: "Send a test notification",
            zh_cn: "发送一条测试通知",
        },
        OpenSettingsTitle => "notifications.open_settings.title" {
            en: "Open Notification Settings",
            zh_cn: "打开系统通知设置",
        },
        OpenSettingsDesc => "notifications.open_settings.desc" {
            en: "Configure notifications, alerts, remote push channels, and history",
            zh_cn: "配置系统通知、静默/活动提醒、远程推送与历史记录",
        },
        ToggleSilenceTitle => "notifications.toggle_silence.title" {
            en: "Toggle Silence Alert for Current Tab",
            zh_cn: "切换当前标签页的静默提醒",
        },
        ToggleSilenceDesc => "notifications.toggle_silence.desc" {
            en: "Alert once when the active tab emits zero output for the configured duration",
            zh_cn: "当当前标签页在设定时间内无输出时发送静默提醒",
        },
        ToggleActivityTitle => "notifications.toggle_activity.title" {
            en: "Toggle Activity Alert for Current Tab",
            zh_cn: "切换当前标签页的后台活动提醒",
        },
        ToggleActivityDesc => "notifications.toggle_activity.desc" {
            en: "Alert when new output appears while this tab is in the background",
            zh_cn: "当该标签页位于后台且出现新输出时发送提醒",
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
