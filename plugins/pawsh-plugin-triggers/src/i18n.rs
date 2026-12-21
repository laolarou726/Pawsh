//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.triggers`.

use pawsh_core::{Locale, TranslationBundle};

/// English (`en`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "triggers",
    Locale::En,
    &[
        ("plugin.name", "Output Triggers & Automation"),
        (
            "plugin.description",
            "High-performance Aho-Corasick + RegexSet output triggers with Expect-style auto-responses, loop guardrails, notifications, badges, env presets, and session logging.",
        ),
        ("sync.label", "Output Triggers"),
        ("tab.title", "Output Triggers"),
        ("master.title", "Enable Output Triggers"),
        (
            "master.desc",
            "Evaluate bounded terminal lines against Aho-Corasick + RegexSet trigger rules without blocking VTE",
        ),
        ("status.rules_active", "{active} / {total} active"),
        ("status.fired_count", "{count} fired"),
        ("status.suppressed_count", "{count} guarded"),
        ("status.errors_count", "{count} regex error(s)"),
        ("action.add_rule", "Add Trigger Rule"),
        ("action.reset_defaults", "Reset Defaults"),
        ("action.reset_guardrails", "Reset Rate Limits"),
        ("action.clear_log", "Clear Audit Log"),
        ("action.test_run", "Test Rules"),
        ("action.move_up", "Move Up"),
        ("action.move_down", "Move Down"),
        ("action.edit", "Edit Rule"),
        ("action.collapse", "Collapse"),
        ("action.delete", "Delete"),
        ("section.tester", "LIVE RULE TESTER"),
        ("tester.line_label", "Sample Output Line"),
        (
            "tester.line_placeholder",
            "Paste a sample terminal line (e.g. [sudo] password for ops:)…",
        ),
        ("tester.host_label", "Sample Host / Profile (optional)"),
        ("tester.host_placeholder", "e.g. prod-api-01.internal"),
        (
            "tester.no_match",
            "No active trigger rule matched this line.",
        ),
        ("tester.matched_count", "{count} rule(s) matched"),
        ("section.rules", "TRIGGER RULES"),
        ("rules.empty", "No output trigger rules configured yet."),
        ("rule.new_name", "Custom Trigger"),
        ("field.name", "Rule Name"),
        ("field.pattern", "Match Pattern"),
        ("field.prefilter", "Literal Prefilter Keyword (optional)"),
        ("field.match_mode", "Match Mode"),
        ("field.case_insensitive", "Case-Insensitive"),
        ("field.scope", "Rule Scope"),
        (
            "field.scope_patterns",
            "Host / Profile Glob Patterns (comma-separated)",
        ),
        ("field.action_type", "Trigger Action"),
        ("field.send_text", "Text / Key Sequence to Send"),
        ("field.append_newline", "Append Enter (\\r)"),
        ("field.mask_in_log", "Redact payload in audit log"),
        ("field.notify_title", "Notification Title Template"),
        ("field.notify_body", "Notification Body Template"),
        ("field.notify_urgency", "Notification Severity"),
        ("field.badge_text", "Tab / Pane Badge Text"),
        ("field.badge_color", "Highlight Color"),
        ("field.badge_ttl", "Highlight Duration (TTL)"),
        ("field.env_preset", "Environment Isolation Preset"),
        ("field.log_mode", "Session Recording Action"),
        ("field.guardrails", "LOOP & RATE-LIMIT GUARDRAILS"),
        ("field.cooldown_ms", "Cooldown (ms)"),
        ("field.max_per_min", "Max Triggers / Minute"),
        ("field.max_consec", "Max Consecutive Auto-Sends"),
        ("field.fire_once", "One-Shot (fire once per session)"),
        (
            "field.stop_on_match",
            "Stop evaluating lower rules after match",
        ),
        ("match.keyword", "Keyword (Aho-Corasick)"),
        ("match.regex", "Regex (RegexSet)"),
        ("scope.global", "Global (All Sessions)"),
        ("scope.scoped", "Scoped (Host / Profile)"),
        ("action_kind.send_text", "Send Text"),
        ("action_kind.notify", "Notification"),
        ("action_kind.badge", "Highlight / Badge"),
        ("action_kind.env_preset", "Env Preset"),
        ("action_kind.logging", "Session Logging"),
        ("urgency.low", "Low"),
        ("urgency.normal", "Normal"),
        ("urgency.critical", "Critical"),
        ("log_mode.toggle", "Toggle"),
        ("log_mode.start", "Start"),
        ("log_mode.stop", "Stop"),
        (
            "hint.send_escapes",
            "Supports escapes (\\r, \\n, \\t, \\x03, \\e) and regex captures ($1, ${name}). Auto-sends are rate-limited and reset on user keystrokes.",
        ),
        (
            "hint.scope_globs",
            "Comma-separated hostnames, profile IDs, or wildcards (e.g. prod-*, *.internal, bastion).",
        ),
        ("placeholder.name", "Rule display name…"),
        ("placeholder.pattern", "Keyword or regex pattern…"),
        (
            "placeholder.prefilter",
            "Fast Aho-Corasick prefilter keyword…",
        ),
        ("placeholder.scope", "prod-*, *.corp.local"),
        ("placeholder.send_text", "e.g. yes\\r or $1\\r"),
        ("placeholder.notify_title", "e.g. Alert on $0"),
        ("placeholder.notify_body", "e.g. Matched: $0"),
        ("placeholder.badge_text", "e.g. ALERT or $1"),
        ("section.audit", "AUDIT LOG & GUARDRAIL STATUS"),
        (
            "audit.empty",
            "No trigger firings recorded in this session yet.",
        ),
        ("audit.fired", "FIRED"),
        ("audit.suppressed", "GUARDED"),
        ("guard.fire_once", "Already fired once"),
        ("guard.cooldown", "Cooldown ({ms}ms left)"),
        ("guard.rate_limit", "Rate limit ({limit}/min)"),
        (
            "guard.consecutive",
            "Auto-send cap ({limit} without user input)",
        ),
        ("error.invalid_regex", "Invalid regex: {message}"),
        ("error.empty_pattern", "Pattern cannot be empty"),
    ],
);

/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "triggers",
    Locale::ZhCn,
    &[
        ("plugin.name", "输出触发器与自动化"),
        (
            "plugin.description",
            "基于 Aho-Corasick 与 RegexSet 的高性能输出触发器，支持 Expect 自动应答、循环防呆限流、桌面通知、高亮角标、环境隔离切换与会话录制联动。",
        ),
        ("sync.label", "输出触发器"),
        ("tab.title", "输出触发器"),
        ("master.title", "启用输出触发器"),
        (
            "master.desc",
            "通过 Aho-Corasick 预过滤与 RegexSet 评估终端输出行，绝不阻塞 VTE 热路径",
        ),
        ("status.rules_active", "已启用 {active} / {total} 条"),
        ("status.fired_count", "已触发 {count} 次"),
        ("status.suppressed_count", "已拦截 {count} 次"),
        ("status.errors_count", "{count} 条正则错误"),
        ("action.add_rule", "新建触发规则"),
        ("action.reset_defaults", "恢复默认规则"),
        ("action.reset_guardrails", "重置限流状态"),
        ("action.clear_log", "清空审计日志"),
        ("action.test_run", "测试匹配"),
        ("action.move_up", "上移"),
        ("action.move_down", "下移"),
        ("action.edit", "编辑规则"),
        ("action.collapse", "收起"),
        ("action.delete", "删除"),
        ("section.tester", "规则实时测试器"),
        ("tester.line_label", "示例终端输出行"),
        (
            "tester.line_placeholder",
            "输入或粘贴示例终端输出行（如 [sudo] password for ops:）…",
        ),
        ("tester.host_label", "示例主机名 / 配置 ID（可选）"),
        ("tester.host_placeholder", "例如：prod-api-01.internal"),
        ("tester.no_match", "当前没有任何已启用的触发规则匹配该行。"),
        ("tester.matched_count", "命中 {count} 条规则"),
        ("section.rules", "触发规则列表"),
        ("rules.empty", "尚未配置任何输出触发规则。"),
        ("rule.new_name", "自定义触发器"),
        ("field.name", "规则名称"),
        ("field.pattern", "匹配模式"),
        ("field.prefilter", "字面量预过滤关键字（可选）"),
        ("field.match_mode", "匹配引擎"),
        ("field.case_insensitive", "忽略大小写"),
        ("field.scope", "生效范围"),
        ("field.scope_patterns", "主机 / 配置通配符（逗号分隔）"),
        ("field.action_type", "触发动作"),
        ("field.send_text", "发送文本 / 按键序列"),
        ("field.append_newline", "自动追加回车 (\\r)"),
        ("field.mask_in_log", "在审计日志中隐藏发送内容"),
        ("field.notify_title", "通知标题模板"),
        ("field.notify_body", "通知正文模板"),
        ("field.notify_urgency", "通知级别"),
        ("field.badge_text", "标签页 / 窗格角标文本"),
        ("field.badge_color", "高亮颜色"),
        ("field.badge_ttl", "高亮持续时间 (TTL)"),
        ("field.env_preset", "环境隔离预设"),
        ("field.log_mode", "会话录制控制"),
        ("field.guardrails", "防循环与限流安全护栏"),
        ("field.cooldown_ms", "冷却时间 (ms)"),
        ("field.max_per_min", "每分钟最大触发次数"),
        ("field.max_consec", "无人工输入最大连续自动发送"),
        ("field.fire_once", "单次触发（每个会话仅触发一次）"),
        ("field.stop_on_match", "命中后停止评估后续规则"),
        ("match.keyword", "关键字 (Aho-Corasick)"),
        ("match.regex", "正则 (RegexSet)"),
        ("scope.global", "全局（所有会话）"),
        ("scope.scoped", "指定主机 / 配置"),
        ("action_kind.send_text", "发送文本"),
        ("action_kind.notify", "桌面通知"),
        ("action_kind.badge", "临时高亮/角标"),
        ("action_kind.env_preset", "环境预设"),
        ("action_kind.logging", "会话录制"),
        ("urgency.low", "低"),
        ("urgency.normal", "普通"),
        ("urgency.critical", "严重"),
        ("log_mode.toggle", "切换"),
        ("log_mode.start", "开始"),
        ("log_mode.stop", "停止"),
        (
            "hint.send_escapes",
            "支持转义序列（\\r、\\n、\\t、\\x03、\\e）及捕获组（$1、${name}）。自动发送受防循环限流保护，用户手动输入后自动重置计数。",
        ),
        (
            "hint.scope_globs",
            "使用逗号分隔主机名、配置 ID 或通配符（例如：prod-*, *.internal, bastion）。",
        ),
        ("placeholder.name", "规则显示名称…"),
        ("placeholder.pattern", "关键字或正则表达式…"),
        (
            "placeholder.prefilter",
            "用于 Aho-Corasick 快速预过滤的关键字…",
        ),
        ("placeholder.scope", "prod-*, *.corp.local"),
        ("placeholder.send_text", "例如：yes\\r 或 $1\\r"),
        ("placeholder.notify_title", "例如：告警 $0"),
        ("placeholder.notify_body", "例如：命中行：$0"),
        ("placeholder.badge_text", "例如：ALERT 或 $1"),
        ("section.audit", "触发审计日志与限流状态"),
        ("audit.empty", "当前会话暂无触发器执行记录。"),
        ("audit.fired", "已触发"),
        ("audit.suppressed", "已限流"),
        ("guard.fire_once", "已触发单次规则"),
        ("guard.cooldown", "冷却中（剩余 {ms}ms）"),
        ("guard.rate_limit", "超出频率限制（{limit}/分钟）"),
        (
            "guard.consecutive",
            "连续自动发送达上限（无用户输入 {limit} 次）",
        ),
        ("error.invalid_regex", "无效正则：{message}"),
        ("error.empty_pattern", "匹配模式不能为空"),
    ],
);

/// English (`en`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        (
            "pawsh.triggers.open_manager.title",
            "Open Output Triggers Manager",
        ),
        (
            "pawsh.triggers.open_manager.desc",
            "Create, test, reorder, and audit terminal output trigger rules and Expect automation",
        ),
        (
            "pawsh.triggers.toggle_enabled.title",
            "Toggle Output Triggers",
        ),
        (
            "pawsh.triggers.toggle_enabled.desc",
            "Enable or pause all terminal output triggers and auto-response rules",
        ),
    ],
);

/// Simplified Chinese (`zh-CN`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("pawsh.triggers.open_manager.title", "打开输出触发器管理"),
        (
            "pawsh.triggers.open_manager.desc",
            "创建、测试、排序并审计终端输出触发规则与 Expect 自动应答",
        ),
        ("pawsh.triggers.toggle_enabled.title", "切换输出触发器开关"),
        (
            "pawsh.triggers.toggle_enabled.desc",
            "全局启用或暂停所有终端输出触发器与自动应答规则",
        ),
    ],
);

/// Complete translation bundle slice registered during `TriggersPlugin::init`.
pub const BUNDLES: &[TranslationBundle] =
    &[BUNDLE_EN, BUNDLE_ZH_CN, CMD_BUNDLE_EN, CMD_BUNDLE_ZH_CN];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn en_and_zh_cn_bundles_have_exact_key_parity() {
        let pairs = [
            ("triggers", &BUNDLE_EN, &BUNDLE_ZH_CN),
            ("cmd", &CMD_BUNDLE_EN, &CMD_BUNDLE_ZH_CN),
        ];
        for (name, en, zh) in pairs {
            let en_keys: HashSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
            let zh_keys: HashSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();
            assert_eq!(
                en_keys.len(),
                en.entries.len(),
                "duplicate keys in {name} EN"
            );
            assert_eq!(
                zh_keys.len(),
                zh.entries.len(),
                "duplicate keys in {name} zh-CN"
            );
            assert_eq!(en_keys, zh_keys, "key mismatch in {name} bundle");
            for (k, v) in en.entries.iter().chain(zh.entries.iter()) {
                assert!(!v.trim().is_empty(), "empty translation for {name}.{k}");
            }
        }
    }
}
