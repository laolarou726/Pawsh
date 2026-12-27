//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.triggers`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.triggers` (`namespace = "triggers"`).
    pub catalog TriggersKey (namespace = "triggers") {
        PluginName => "plugin.name" {
            en: "Output Triggers & Automation",
            zh_cn: "输出触发器与自动化",
        },
        PluginDescription => "plugin.description" {
            en: "Terminal output triggers with auto-responses, notifications, badges, and logging.",
            zh_cn: "终端输出触发器，支持自动应答、通知、角标与日志联动。",
        },
        SyncLabel => "sync.label" {
            en: "Output Triggers",
            zh_cn: "输出触发器",
        },
        TabTitle => "tab.title" {
            en: "Output Triggers",
            zh_cn: "输出触发器",
        },
        MasterTitle => "master.title" {
            en: "Enable Output Triggers",
            zh_cn: "启用输出触发器",
        },
        StatusRulesActive => "status.rules_active" (fn status_rules_active(active, total)) {
            en: "{active} / {total} active",
            zh_cn: "已启用 {active} / {total} 条",
        },
        StatusFiredCount => "status.fired_count" (fn status_fired_count(count)) {
            en: "{count} fired",
            zh_cn: "已触发 {count} 次",
        },
        StatusSuppressedCount => "status.suppressed_count" (fn status_suppressed_count(count)) {
            en: "{count} guarded",
            zh_cn: "已限流 {count} 次",
        },
        StatusErrorsCount => "status.errors_count" (fn status_errors_count(count)) {
            en: "{count, plural, one {# regex error} other {# regex errors}}",
            zh_cn: "{count} 条正则错误",
        },
        ActionAddRule => "action.add_rule" {
            en: "Add Trigger Rule",
            zh_cn: "新建触发规则",
        },
        ActionResetDefaults => "action.reset_defaults" {
            en: "Reset Defaults",
            zh_cn: "恢复默认规则",
        },
        ActionResetGuardrails => "action.reset_guardrails" {
            en: "Reset Rate Limits",
            zh_cn: "重置限流状态",
        },
        ActionClearLog => "action.clear_log" {
            en: "Clear Audit Log",
            zh_cn: "清空审计日志",
        },
        ActionTestRun => "action.test_run" {
            en: "Test Rules",
            zh_cn: "测试匹配",
        },
        ActionMoveUp => "action.move_up" {
            en: "Move Up",
            zh_cn: "上移",
        },
        ActionMoveDown => "action.move_down" {
            en: "Move Down",
            zh_cn: "下移",
        },
        ActionEdit => "action.edit" {
            en: "Edit Rule",
            zh_cn: "编辑规则",
        },
        ActionCollapse => "action.collapse" {
            en: "Collapse",
            zh_cn: "收起",
        },
        ActionDelete => "action.delete" {
            en: "Delete",
            zh_cn: "删除",
        },
        SectionTester => "section.tester" {
            en: "Rule Tester",
            zh_cn: "规则测试",
        },
        TesterLineLabel => "tester.line_label" {
            en: "Sample Output Line",
            zh_cn: "示例输出行",
        },
        TesterLinePlaceholder => "tester.line_placeholder" {
            en: "Paste a sample line…",
            zh_cn: "粘贴示例输出行…",
        },
        TesterHostLabel => "tester.host_label" {
            en: "Host / Profile",
            zh_cn: "主机 / 配置",
        },
        TesterHostPlaceholder => "tester.host_placeholder" {
            en: "e.g. prod-api-01.internal",
            zh_cn: "例如：prod-api-01.internal",
        },
        TesterNoMatch => "tester.no_match" {
            en: "No matching rules.",
            zh_cn: "无匹配规则。",
        },
        TesterMatchedCount => "tester.matched_count" (fn tester_matched_count(count)) {
            en: "{count, plural, one {# rule matched} other {# rules matched}}",
            zh_cn: "命中 {count} 条规则",
        },
        SectionRules => "section.rules" {
            en: "Trigger Rules",
            zh_cn: "触发规则",
        },
        RulesEmpty => "rules.empty" {
            en: "No trigger rules.",
            zh_cn: "暂无触发规则。",
        },
        RuleNewName => "rule.new_name" {
            en: "Custom Trigger",
            zh_cn: "自定义触发器",
        },
        FieldName => "field.name" {
            en: "Rule Name",
            zh_cn: "规则名称",
        },
        FieldPattern => "field.pattern" {
            en: "Match Pattern",
            zh_cn: "匹配模式",
        },
        FieldPrefilter => "field.prefilter" {
            en: "Prefilter Keyword",
            zh_cn: "预过滤关键字",
        },
        FieldMatchMode => "field.match_mode" {
            en: "Match Mode",
            zh_cn: "匹配引擎",
        },
        FieldCaseInsensitive => "field.case_insensitive" {
            en: "Case-Insensitive",
            zh_cn: "忽略大小写",
        },
        FieldScope => "field.scope" {
            en: "Rule Scope",
            zh_cn: "生效范围",
        },
        FieldScopePatterns => "field.scope_patterns" {
            en: "Host / Profile Patterns",
            zh_cn: "主机 / 配置通配符",
        },
        FieldActionType => "field.action_type" {
            en: "Trigger Action",
            zh_cn: "触发动作",
        },
        FieldSendText => "field.send_text" {
            en: "Text / Key Sequence to Send",
            zh_cn: "发送文本 / 按键序列",
        },
        FieldAppendNewline => "field.append_newline" {
            en: "Append Enter",
            zh_cn: "自动追加回车",
        },
        FieldMaskInLog => "field.mask_in_log" {
            en: "Redact payload in audit log",
            zh_cn: "在审计日志中隐藏发送内容",
        },
        FieldNotifyTitle => "field.notify_title" {
            en: "Notification Title Template",
            zh_cn: "通知标题模板",
        },
        FieldNotifyBody => "field.notify_body" {
            en: "Notification Body Template",
            zh_cn: "通知正文模板",
        },
        FieldNotifyUrgency => "field.notify_urgency" {
            en: "Notification Severity",
            zh_cn: "通知级别",
        },
        FieldBadgeText => "field.badge_text" {
            en: "Tab / Pane Badge Text",
            zh_cn: "标签页 / 窗格角标文本",
        },
        FieldBadgeColor => "field.badge_color" {
            en: "Highlight Color",
            zh_cn: "高亮颜色",
        },
        FieldBadgeTtl => "field.badge_ttl" {
            en: "Highlight Duration (TTL)",
            zh_cn: "高亮持续时间 (TTL)",
        },
        FieldEnvPreset => "field.env_preset" {
            en: "Environment Isolation Preset",
            zh_cn: "环境隔离预设",
        },
        FieldLogMode => "field.log_mode" {
            en: "Session Recording Action",
            zh_cn: "会话录制控制",
        },
        FieldGuardrails => "field.guardrails" {
            en: "Rate Limits",
            zh_cn: "限流与防循环",
        },
        FieldCooldownMs => "field.cooldown_ms" {
            en: "Cooldown (ms)",
            zh_cn: "冷却时间 (ms)",
        },
        FieldMaxPerMin => "field.max_per_min" {
            en: "Max Triggers / Minute",
            zh_cn: "每分钟最大次数",
        },
        FieldMaxConsec => "field.max_consec" {
            en: "Max Consecutive Auto-Sends",
            zh_cn: "最大连续自动发送",
        },
        FieldFireOnce => "field.fire_once" {
            en: "Fire once per session",
            zh_cn: "每会话仅触发一次",
        },
        FieldStopOnMatch => "field.stop_on_match" {
            en: "Stop after match",
            zh_cn: "命中后停止匹配",
        },
        MatchKeyword => "match.keyword" {
            en: "Keyword",
            zh_cn: "关键字",
        },
        MatchRegex => "match.regex" {
            en: "Regex",
            zh_cn: "正则",
        },
        ScopeGlobal => "scope.global" {
            en: "All Sessions",
            zh_cn: "所有会话",
        },
        ScopeRemoteOnly => "scope.remote_only" {
            en: "Remote Sessions Only",
            zh_cn: "仅远程会话",
        },
        ScopeScoped => "scope.scoped" {
            en: "Host / Profile",
            zh_cn: "指定主机 / 配置",
        },
        ActionKindSendText => "action_kind.send_text" {
            en: "Send Text",
            zh_cn: "发送文本",
        },
        ActionKindNotify => "action_kind.notify" {
            en: "Notification",
            zh_cn: "桌面通知",
        },
        ActionKindBadge => "action_kind.badge" {
            en: "Highlight / Badge",
            zh_cn: "临时高亮/角标",
        },
        ActionKindEnvPreset => "action_kind.env_preset" {
            en: "Env Preset",
            zh_cn: "环境预设",
        },
        ActionKindLogging => "action_kind.logging" {
            en: "Session Logging",
            zh_cn: "会话录制",
        },
        ActionKindRunScript => "action_kind.run_script" {
            en: "Run Script",
            zh_cn: "运行脚本",
        },
        ActionKindWebhook => "action_kind.webhook" {
            en: "Send Webhook",
            zh_cn: "发送 Webhook",
        },
        ActionKindInlineHighlight => "action_kind.inline_highlight" {
            en: "Inline Highlight",
            zh_cn: "行内高亮",
        },
        ActionKindCaptureOutput => "action_kind.capture_output" {
            en: "Capture Output",
            zh_cn: "捕获输出",
        },
        FieldScriptProgram => "field.script_program" {
            en: "Executable / Script Path",
            zh_cn: "可执行程序 / 脚本路径",
        },
        FieldScriptArgs => "field.script_args" {
            en: "Static Arguments",
            zh_cn: "静态参数列表",
        },
        FieldScriptTimeout => "field.script_timeout" {
            en: "Timeout (ms)",
            zh_cn: "执行超时 (ms)",
        },
        HintScriptSecurity => "hint.script_security" {
            en: "Always asks for confirmation. Matched text & captures are passed via PAWSH_TRIGGER_* env vars (never shell-interpolated).",
            zh_cn: "每次执行前需用户确认；匹配文本与捕获组仅通过 PAWSH_TRIGGER_* 环境变量安全传递（绝不拼入 Shell）。",
        },
        PlaceholderScriptProgram => "placeholder.script_program" {
            en: "e.g. /usr/local/bin/notify.sh",
            zh_cn: "例如：/usr/local/bin/notify.sh",
        },
        PlaceholderScriptArgs => "placeholder.script_args" {
            en: "Optional space-separated static args…",
            zh_cn: "可选静态参数（空格分隔）…",
        },
        ScriptBannerTitle => "script.banner_title" (fn script_banner_title(rule)) {
            en: "Confirm Trigger Script: {rule}",
            zh_cn: "确认运行触发器脚本：{rule}",
        },
        ScriptBannerRun => "script.banner_run" {
            en: "Run Script",
            zh_cn: "确认运行",
        },
        ScriptBannerCancel => "script.banner_cancel" {
            en: "Cancel",
            zh_cn: "取消",
        },
        FieldWebhookUrl => "field.webhook_url" {
            en: "Webhook URL (POST JSON)",
            zh_cn: "Webhook 地址（POST JSON）",
        },
        FieldWebhookAuth => "field.webhook_auth" {
            en: "Authentication",
            zh_cn: "身份认证",
        },
        FieldWebhookHeader => "field.webhook_header" {
            en: "Custom Header Name",
            zh_cn: "自定义请求头名称",
        },
        FieldWebhookSecret => "field.webhook_secret" {
            en: "Auth Secret (OS Keychain Only)",
            zh_cn: "认证密钥（仅存系统钥匙串）",
        },
        FieldWebhookRedact => "field.webhook_redact" {
            en: "Scrub secrets before sending (P1.5)",
            zh_cn: "发送前自动脱敏敏感信息（P1.5）",
        },
        FieldWebhookDebounce => "field.webhook_debounce" {
            en: "Debounce Interval (ms)",
            zh_cn: "防抖间隔 (ms)",
        },
        WebhookAuthNone => "webhook.auth_none" {
            en: "None",
            zh_cn: "无",
        },
        WebhookAuthBearer => "webhook.auth_bearer" {
            en: "Bearer",
            zh_cn: "Bearer",
        },
        WebhookAuthHeader => "webhook.auth_header" {
            en: "Header",
            zh_cn: "自定义头",
        },
        WebhookSecretSaved => "webhook.secret_saved" {
            en: "Saved in Keychain",
            zh_cn: "已存钥匙串",
        },
        WebhookSecretSave => "webhook.secret_save" {
            en: "Save to Keychain",
            zh_cn: "保存至钥匙串",
        },
        WebhookSecretClear => "webhook.secret_clear" {
            en: "Remove",
            zh_cn: "移除",
        },
        PlaceholderWebhookUrl => "placeholder.webhook_url" {
            en: "https://hooks.example.com/pawsh",
            zh_cn: "https://hooks.example.com/pawsh",
        },
        PlaceholderWebhookHeader => "placeholder.webhook_header" {
            en: "X-Webhook-Token",
            zh_cn: "X-Webhook-Token",
        },
        PlaceholderWebhookSecret => "placeholder.webhook_secret" {
            en: "Paste bearer token or header secret…",
            zh_cn: "粘贴 Bearer 令牌或请求头密钥…",
        },
        FieldInlinePreset => "field.inline_preset" {
            en: "Inline Highlight Color Preset",
            zh_cn: "行内高亮配色预设",
        },
        FieldInlineBold => "field.inline_bold" {
            en: "Bold",
            zh_cn: "加粗",
        },
        FieldInlineItalic => "field.inline_italic" {
            en: "Italic",
            zh_cn: "斜体",
        },
        FieldInlineUnderline => "field.inline_underline" {
            en: "Underline",
            zh_cn: "下划线",
        },
        FieldCaptureLabel => "field.capture_label" {
            en: "Captured Tag Label",
            zh_cn: "捕获标签名称",
        },
        PlaceholderCaptureLabel => "placeholder.capture_label" {
            en: "e.g. ERROR or $1",
            zh_cn: "例如：ERROR 或 $1",
        },
        CapturedPanelTitle => "captured.panel_title" {
            en: "Captured Output",
            zh_cn: "捕获输出",
        },
        CapturedTooltipToggle => "captured.tooltip_toggle" {
            en: "Toggle Captured Output Panel",
            zh_cn: "切换捕获输出面板",
        },
        CapturedSearchPlaceholder => "captured.search_placeholder" {
            en: "Filter captured lines…",
            zh_cn: "搜索捕获的输出行…",
        },
        CapturedCurrentSession => "captured.current_session" {
            en: "This Session",
            zh_cn: "仅当前会话",
        },
        CapturedCopyAll => "captured.copy_all" {
            en: "Copy All",
            zh_cn: "复制全部",
        },
        CapturedCopyLine => "captured.copy_line" {
            en: "Copy line",
            zh_cn: "复制此行",
        },
        CapturedClear => "captured.clear" {
            en: "Clear",
            zh_cn: "清空",
        },
        CapturedEmpty => "captured.empty" {
            en: "No captured output lines yet. Add a Capture Output trigger rule to collect matching lines.",
            zh_cn: "暂无捕获输出行。添加“捕获输出”触发规则即可收集匹配行。",
        },
        CapturedJumpTooltip => "captured.jump_tooltip" {
            en: "Click to jump to this line in scrollback",
            zh_cn: "点击跳转到终端回滚中的对应行",
        },
        UrgencyLow => "urgency.low" {
            en: "Low",
            zh_cn: "低",
        },
        UrgencyNormal => "urgency.normal" {
            en: "Normal",
            zh_cn: "普通",
        },
        UrgencyCritical => "urgency.critical" {
            en: "Critical",
            zh_cn: "严重",
        },
        LogModeToggle => "log_mode.toggle" {
            en: "Toggle",
            zh_cn: "切换",
        },
        LogModeStart => "log_mode.start" {
            en: "Start",
            zh_cn: "开始",
        },
        LogModeStop => "log_mode.stop" {
            en: "Stop",
            zh_cn: "停止",
        },
        HintSendEscapes => "hint.send_escapes" (fn hint_send_escapes(named)) {
            en: "Escapes: \\r \\n \\t \\x03 \\e · Captures: $1 {named}",
            zh_cn: "转义：\\r \\n \\t \\x03 \\e · 捕获组：$1 {named}",
        },
        PlaceholderName => "placeholder.name" {
            en: "Rule display name…",
            zh_cn: "规则显示名称…",
        },
        PlaceholderPattern => "placeholder.pattern" {
            en: "Keyword or regex pattern…",
            zh_cn: "关键字或正则表达式…",
        },
        PlaceholderPrefilter => "placeholder.prefilter" {
            en: "Optional keyword prefilter…",
            zh_cn: "可选预过滤关键字…",
        },
        PlaceholderScope => "placeholder.scope" {
            en: "prod-*, *.corp.local",
            zh_cn: "prod-*, *.corp.local",
        },
        PlaceholderSendText => "placeholder.send_text" {
            en: "e.g. yes\\r or $1\\r",
            zh_cn: "例如：yes\\r 或 $1\\r",
        },
        PlaceholderNotifyTitle => "placeholder.notify_title" {
            en: "e.g. Alert on $0",
            zh_cn: "例如：告警 $0",
        },
        PlaceholderNotifyBody => "placeholder.notify_body" {
            en: "e.g. Matched: $0",
            zh_cn: "例如：命中行：$0",
        },
        PlaceholderBadgeText => "placeholder.badge_text" {
            en: "e.g. ALERT or $1",
            zh_cn: "例如：ALERT 或 $1",
        },
        SectionAudit => "section.audit" {
            en: "Audit Log",
            zh_cn: "触发日志",
        },
        AuditEmpty => "audit.empty" {
            en: "No trigger activity yet.",
            zh_cn: "暂无触发记录。",
        },
        AuditFired => "audit.fired" {
            en: "Fired",
            zh_cn: "已触发",
        },
        AuditSuppressed => "audit.suppressed" {
            en: "Guarded",
            zh_cn: "已限流",
        },
        GuardFireOnce => "guard.fire_once" {
            en: "Already fired once",
            zh_cn: "已触发单次规则",
        },
        GuardCooldown => "guard.cooldown" (fn guard_cooldown(ms)) {
            en: "Cooldown ({ms}ms left)",
            zh_cn: "冷却中（剩余 {ms}ms）",
        },
        GuardRateLimit => "guard.rate_limit" (fn guard_rate_limit(limit)) {
            en: "Rate limit ({limit}/min)",
            zh_cn: "超出频率限制（{limit}/分钟）",
        },
        GuardConsecutive => "guard.consecutive" (fn guard_consecutive(limit)) {
            en: "Auto-send cap ({limit})",
            zh_cn: "连续自动发送达上限（{limit} 次）",
        },
        ErrorInvalidRegex => "error.invalid_regex" (fn error_invalid_regex(message)) {
            en: "Invalid regex: {message}",
            zh_cn: "无效正则：{message}",
        },
        ErrorEmptyPattern => "error.empty_pattern" {
            en: "Pattern cannot be empty",
            zh_cn: "匹配模式不能为空",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.triggers` (`namespace = "cmd"`).
    pub catalog TriggersCmdKey (namespace = "cmd") {
        OpenManagerTitle => "pawsh.triggers.open_manager.title" {
            en: "Open Output Triggers Manager",
            zh_cn: "打开输出触发器管理",
        },
        OpenManagerDesc => "pawsh.triggers.open_manager.desc" {
            en: "Manage and test terminal output triggers",
            zh_cn: "管理与测试终端输出触发规则",
        },
        ToggleEnabledTitle => "pawsh.triggers.toggle_enabled.title" {
            en: "Toggle Output Triggers",
            zh_cn: "切换输出触发器开关",
        },
        ToggleEnabledDesc => "pawsh.triggers.toggle_enabled.desc" {
            en: "Enable or pause all output triggers",
            zh_cn: "启用或暂停所有输出触发器",
        },
        ToggleCapturedTitle => "pawsh.triggers.toggle_captured_output.title" {
            en: "Triggers: Toggle Captured Output Panel",
            zh_cn: "触发器：切换捕获输出面板",
        },
        ToggleCapturedDesc => "pawsh.triggers.toggle_captured_output.desc" {
            en: "Show or hide the iTerm2-style Captured Output panel",
            zh_cn: "显示或隐藏捕获输出面板",
        },
    }
}

/// English (`en`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_EN: TranslationBundle = TriggersKey::BUNDLE_EN;
/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_ZH_CN: TranslationBundle = TriggersKey::BUNDLE_ZH_CN;
/// English (`en`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_EN: TranslationBundle = TriggersCmdKey::BUNDLE_EN;
/// Simplified Chinese (`zh-CN`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TriggersCmdKey::BUNDLE_ZH_CN;

/// Complete translation bundle slice registered during `TriggersPlugin::init`.
pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(TriggersKey);
        pawsh_core::assert_catalog_valid!(TriggersCmdKey);

        assert_eq!(
            TriggersKey::status_errors_count(1usize).format_static(Locale::En),
            "1 regex error"
        );
        assert_eq!(
            TriggersKey::status_errors_count(3usize).format_static(Locale::En),
            "3 regex errors"
        );
        assert_eq!(
            TriggersKey::tester_matched_count(1usize).format_static(Locale::En),
            "1 rule matched"
        );
        assert_eq!(
            TriggersKey::tester_matched_count(2usize).format_static(Locale::En),
            "2 rules matched"
        );
        assert_eq!(
            TriggersKey::hint_send_escapes("${name}").format_static(Locale::En),
            "Escapes: \\r \\n \\t \\x03 \\e · Captures: $1 ${name}"
        );
    }
}
