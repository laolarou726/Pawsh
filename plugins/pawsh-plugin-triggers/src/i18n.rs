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
            en: "High-performance Aho-Corasick + RegexSet output triggers with Expect-style auto-responses, loop guardrails, notifications, badges, env presets, and session logging.",
            zh_cn: "基于 Aho-Corasick 与 RegexSet 的高性能输出触发器，支持 Expect 自动应答、循环防呆限流、桌面通知、高亮角标、环境隔离切换与会话录制联动。",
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
            zh_cn: "已拦截 {count} 次",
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
            en: "LIVE RULE TESTER",
            zh_cn: "规则实时测试器",
        },
        TesterLineLabel => "tester.line_label" {
            en: "Sample Output Line",
            zh_cn: "示例终端输出行",
        },
        TesterLinePlaceholder => "tester.line_placeholder" {
            en: "Paste a sample terminal line (e.g. [sudo] password for ops:)…",
            zh_cn: "输入或粘贴示例终端输出行（如 [sudo] password for ops:）…",
        },
        TesterHostLabel => "tester.host_label" {
            en: "Sample Host / Profile (optional)",
            zh_cn: "示例主机名 / 配置 ID（可选）",
        },
        TesterHostPlaceholder => "tester.host_placeholder" {
            en: "e.g. prod-api-01.internal",
            zh_cn: "例如：prod-api-01.internal",
        },
        TesterNoMatch => "tester.no_match" {
            en: "No active trigger rule matched this line.",
            zh_cn: "当前没有任何已启用的触发规则匹配该行。",
        },
        TesterMatchedCount => "tester.matched_count" (fn tester_matched_count(count)) {
            en: "{count, plural, one {# rule matched} other {# rules matched}}",
            zh_cn: "命中 {count} 条规则",
        },
        SectionRules => "section.rules" {
            en: "TRIGGER RULES",
            zh_cn: "触发规则列表",
        },
        RulesEmpty => "rules.empty" {
            en: "No output trigger rules configured yet.",
            zh_cn: "尚未配置任何输出触发规则。",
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
            en: "Literal Prefilter Keyword (optional)",
            zh_cn: "字面量预过滤关键字（可选）",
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
            en: "Host / Profile Glob Patterns (comma-separated)",
            zh_cn: "主机 / 配置通配符（逗号分隔）",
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
            en: "Append Enter (\\r)",
            zh_cn: "自动追加回车 (\\r)",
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
            en: "LOOP & RATE-LIMIT GUARDRAILS",
            zh_cn: "防循环与限流安全护栏",
        },
        FieldCooldownMs => "field.cooldown_ms" {
            en: "Cooldown (ms)",
            zh_cn: "冷却时间 (ms)",
        },
        FieldMaxPerMin => "field.max_per_min" {
            en: "Max Triggers / Minute",
            zh_cn: "每分钟最大触发次数",
        },
        FieldMaxConsec => "field.max_consec" {
            en: "Max Consecutive Auto-Sends",
            zh_cn: "无人工输入最大连续自动发送",
        },
        FieldFireOnce => "field.fire_once" {
            en: "One-Shot (fire once per session)",
            zh_cn: "单次触发（每个会话仅触发一次）",
        },
        FieldStopOnMatch => "field.stop_on_match" {
            en: "Stop evaluating lower rules after match",
            zh_cn: "命中后停止评估后续规则",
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
            en: "Global (All Sessions)",
            zh_cn: "全局（所有会话）",
        },
        ScopeScoped => "scope.scoped" {
            en: "Scoped (Host / Profile)",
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
            en: "AUDIT LOG & GUARDRAIL STATUS",
            zh_cn: "触发审计日志与限流状态",
        },
        AuditEmpty => "audit.empty" {
            en: "No trigger firings recorded in this session yet.",
            zh_cn: "当前会话暂无触发器执行记录。",
        },
        AuditFired => "audit.fired" {
            en: "FIRED",
            zh_cn: "已触发",
        },
        AuditSuppressed => "audit.suppressed" {
            en: "GUARDED",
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
            en: "Auto-send cap ({limit} without user input)",
            zh_cn: "连续自动发送达上限（无用户输入 {limit} 次）",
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
            en: "Create, test, reorder, and audit terminal output trigger rules and Expect automation",
            zh_cn: "创建、测试、排序并审计终端输出触发规则与 Expect 自动应答",
        },
        ToggleEnabledTitle => "pawsh.triggers.toggle_enabled.title" {
            en: "Toggle Output Triggers",
            zh_cn: "切换输出触发器开关",
        },
        ToggleEnabledDesc => "pawsh.triggers.toggle_enabled.desc" {
            en: "Enable or pause all terminal output triggers and auto-response rules",
            zh_cn: "全局启用或暂停所有终端输出触发器与自动应答规则",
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
