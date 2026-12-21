//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.recorder`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("recorder.tab.label", "Recorder"),
    ("recorder.settings.title", "Session Logging & Recording"),
    (
        "recorder.settings.subtitle",
        "Export transcripts (TXT/ANSI/HTML), stream redacted session logs to disk, and record or replay asciinema v2 (.cast) sessions.",
    ),
    ("recorder.section.export", "Transcript Export"),
    ("recorder.section.autolog", "Real-Time Auto-Logging"),
    (
        "recorder.section.host_policies",
        "Per-Host Logging Policies",
    ),
    ("recorder.section.redaction", "Secret Redaction"),
    ("recorder.section.recording", "Asciinema v2 Recording"),
    ("recorder.field.export_dir", "Export & Recording Directory"),
    ("recorder.placeholder.export_dir", "e.g. ~/Pawsh/recordings"),
    ("recorder.field.export_template", "Export Filename Template"),
    ("recorder.field.cast_template", "Recording (.cast) Template"),
    ("recorder.field.log_template", "Auto-Log Filename Template"),
    (
        "recorder.hint.template_vars",
        "Placeholders: {host}, {user}, {session}, {date}, {time}, {timestamp}",
    ),
    ("recorder.hint.template_preview", "Preview: {preview}"),
    ("recorder.field.default_scope", "Default Export Scope"),
    ("recorder.scope.all", "Full Scrollback"),
    ("recorder.scope.viewport", "Visible Viewport"),
    ("recorder.action.export_text", "Export .txt"),
    ("recorder.action.export_ansi", "Export .ans"),
    ("recorder.action.export_html", "Export .html"),
    ("recorder.action.open_replay", "Open Replay Viewer"),
    ("recorder.action.start_rec", "Start Recording"),
    ("recorder.action.stop_rec", "Stop Recording"),
    ("recorder.action.pause_rec", "Pause"),
    ("recorder.action.resume_rec", "Resume"),
    ("recorder.action.add_policy", "Add Policy"),
    ("recorder.action.remove", "Remove"),
    ("recorder.action.add_pattern", "Add Pattern"),
    ("recorder.action.refresh", "Refresh"),
    ("recorder.action.load_file", "Load File"),
    ("recorder.action.play", "Play"),
    ("recorder.action.pause", "Pause"),
    ("recorder.action.restart", "Restart"),
    ("recorder.action.close", "Close"),
    ("recorder.action.reset_defaults", "Reset to Defaults"),
    ("recorder.toggle.auto_log_all", "Auto-log all sessions"),
    (
        "recorder.toggle.auto_log_all_desc",
        "Automatically stream every terminal session's output to disk using the configured log template.",
    ),
    ("recorder.toggle.timestamps", "Prefix lines with timestamps"),
    (
        "recorder.toggle.timestamps_desc",
        "Prepend [HH:MM:SS] to each logged line when writing plain-text session logs.",
    ),
    ("recorder.field.log_format", "Auto-Log Format"),
    ("recorder.format.plain", "Plain Text"),
    ("recorder.format.ansi", "Raw ANSI"),
    (
        "recorder.placeholder.host_pattern",
        "Host pattern (e.g. prod-*, db.internal)",
    ),
    ("recorder.policy.enabled", "Log"),
    ("recorder.policy.disabled", "Skip"),
    (
        "recorder.policy.empty",
        "No per-host overrides configured. Add a glob pattern to enable or exclude specific hosts.",
    ),
    (
        "recorder.toggle.redact_secrets",
        "Redact secrets before writing to disk",
    ),
    (
        "recorder.toggle.redact_secrets_desc",
        "Scrubs AWS keys, Bearer/JWT tokens, GitHub/GitLab PATs, password=/secret=/api_key= values, and PEM private keys.",
    ),
    (
        "recorder.badge.builtin_rules",
        "Built-in rules active: AWS, JWT/Bearer, GitHub/GitLab PAT, password/secret/api_key, PEM keys",
    ),
    (
        "recorder.placeholder.custom_regex",
        "Custom regex pattern (e.g. MYAPP_TOKEN=[A-Za-z0-9]+)",
    ),
    (
        "recorder.redaction.custom_empty",
        "No custom redaction patterns configured.",
    ),
    ("recorder.redaction.invalid_regex", "Invalid regex: {error}"),
    ("recorder.field.idle_limit", "Idle Time Limit"),
    ("recorder.idle.off", "Off"),
    ("recorder.idle.1s", "1s"),
    ("recorder.idle.2s", "2s"),
    ("recorder.idle.5s", "5s"),
    (
        "recorder.toggle.record_input",
        "Record keyboard input events",
    ),
    (
        "recorder.toggle.record_input_desc",
        "Include 'i' input events in .cast files. Keep disabled to avoid capturing password prompts.",
    ),
    ("recorder.status.recording", "REC {time}"),
    ("recorder.status.paused", "PAUSED {time}"),
    ("recorder.status.autolog", "LOG"),
    (
        "recorder.status.tooltip_rec",
        "Click to stop recording or open Replay Viewer",
    ),
    (
        "recorder.status.tooltip_log",
        "Real-time session auto-logging active",
    ),
    ("recorder.replay.title", "Asciinema Replay Viewer"),
    (
        "recorder.replay.subtitle",
        "Play, pause, scrub, and inspect asciinema v2 (.cast) session recordings.",
    ),
    ("recorder.replay.recent", "Recent Recordings"),
    ("recorder.replay.no_recordings", "No .cast recordings found"),
    (
        "recorder.replay.no_recordings_desc",
        "Start recording a session with the toggle command or load any .cast file path below.",
    ),
    (
        "recorder.replay.empty_stage",
        "Select a recording to replay",
    ),
    (
        "recorder.replay.empty_stage_desc",
        "Choose a .cast file from the list or paste a file path to inspect frames inside an isolated terminal engine.",
    ),
    ("recorder.replay.placeholder_path", "Path to .cast file…"),
    ("recorder.replay.speed", "Speed"),
    ("recorder.replay.markers", "Markers"),
    ("recorder.replay.events_count", "{n} events"),
    ("recorder.replay.dims", "{cols}×{rows}"),
    (
        "recorder.feedback.exported",
        "Exported transcript to {path}",
    ),
    ("recorder.feedback.rec_started", "Recording started: {path}"),
    (
        "recorder.feedback.rec_stopped",
        "Recording saved ({events} events): {path}",
    ),
    ("recorder.feedback.rec_paused", "Recording paused"),
    ("recorder.feedback.rec_resumed", "Recording resumed"),
    (
        "recorder.feedback.no_session",
        "No active terminal session to export or record.",
    ),
    ("recorder.feedback.error", "Recorder error: {error}"),
];

const ZH_CN: &[(&str, &str)] = &[
    ("recorder.tab.label", "录制与日志"),
    ("recorder.settings.title", "会话日志与终端录制"),
    (
        "recorder.settings.subtitle",
        "一键导出会话记录（TXT/ANSI/HTML），自动写入脱敏会话日志，并录制或回放 asciinema v2（.cast）会话。",
    ),
    ("recorder.section.export", "会话记录导出"),
    ("recorder.section.autolog", "实时自动日志"),
    ("recorder.section.host_policies", "按主机日志策略"),
    ("recorder.section.redaction", "敏感信息脱敏"),
    ("recorder.section.recording", "Asciinema v2 录制"),
    ("recorder.field.export_dir", "导出与录制目录"),
    ("recorder.placeholder.export_dir", "例如 ~/Pawsh/recordings"),
    ("recorder.field.export_template", "导出文件名模板"),
    ("recorder.field.cast_template", "录制文件（.cast）模板"),
    ("recorder.field.log_template", "自动日志文件名模板"),
    (
        "recorder.hint.template_vars",
        "可用占位符：{host}、{user}、{session}、{date}、{time}、{timestamp}",
    ),
    ("recorder.hint.template_preview", "预览：{preview}"),
    ("recorder.field.default_scope", "默认导出范围"),
    ("recorder.scope.all", "全部回滚缓冲"),
    ("recorder.scope.viewport", "当前可见视口"),
    ("recorder.action.export_text", "导出 .txt"),
    ("recorder.action.export_ansi", "导出 .ans"),
    ("recorder.action.export_html", "导出 .html"),
    ("recorder.action.open_replay", "打开回放查看器"),
    ("recorder.action.start_rec", "开始录制"),
    ("recorder.action.stop_rec", "停止录制"),
    ("recorder.action.pause_rec", "暂停"),
    ("recorder.action.resume_rec", "继续"),
    ("recorder.action.add_policy", "添加策略"),
    ("recorder.action.remove", "移除"),
    ("recorder.action.add_pattern", "添加规则"),
    ("recorder.action.refresh", "刷新"),
    ("recorder.action.load_file", "加载文件"),
    ("recorder.action.play", "播放"),
    ("recorder.action.pause", "暂停"),
    ("recorder.action.restart", "重播"),
    ("recorder.action.close", "关闭"),
    ("recorder.action.reset_defaults", "恢复默认设置"),
    ("recorder.toggle.auto_log_all", "自动记录所有会话"),
    (
        "recorder.toggle.auto_log_all_desc",
        "按配置的日志模板自动将每个终端会话的输出流式写入磁盘。",
    ),
    ("recorder.toggle.timestamps", "每行附加时间戳"),
    (
        "recorder.toggle.timestamps_desc",
        "写入纯文本会话日志时，在每行前添加 [HH:MM:SS] 时间戳。",
    ),
    ("recorder.field.log_format", "自动日志格式"),
    ("recorder.format.plain", "纯文本"),
    ("recorder.format.ansi", "原始 ANSI"),
    (
        "recorder.placeholder.host_pattern",
        "主机匹配模式（如 prod-*、db.internal）",
    ),
    ("recorder.policy.enabled", "记录"),
    ("recorder.policy.disabled", "跳过"),
    (
        "recorder.policy.empty",
        "尚未配置主机覆盖策略。添加通配符规则以针对特定主机开启或排除日志。",
    ),
    ("recorder.toggle.redact_secrets", "写入磁盘前自动脱敏密钥"),
    (
        "recorder.toggle.redact_secrets_desc",
        "自动过滤 AWS 密钥、Bearer/JWT 令牌、GitHub/GitLab PAT、password=/secret=/api_key= 赋值及 PEM 私钥。",
    ),
    (
        "recorder.badge.builtin_rules",
        "内置脱敏规则已启用：AWS、JWT/Bearer、GitHub/GitLab PAT、password/secret/api_key、PEM 私钥",
    ),
    (
        "recorder.placeholder.custom_regex",
        "自定义正则脱敏规则（例如 MYAPP_TOKEN=[A-Za-z0-9]+）",
    ),
    (
        "recorder.redaction.custom_empty",
        "尚未配置自定义脱敏正则规则。",
    ),
    (
        "recorder.redaction.invalid_regex",
        "无效正则表达式：{error}",
    ),
    ("recorder.field.idle_limit", "空闲时长上限"),
    ("recorder.idle.off", "关闭"),
    ("recorder.idle.1s", "1 秒"),
    ("recorder.idle.2s", "2 秒"),
    ("recorder.idle.5s", "5 秒"),
    ("recorder.toggle.record_input", "录制键盘输入事件"),
    (
        "recorder.toggle.record_input_desc",
        "在 .cast 文件中包含 'i' 输入事件。建议保持关闭以免误录密码输入。",
    ),
    ("recorder.status.recording", "录制中 {time}"),
    ("recorder.status.paused", "已暂停 {time}"),
    ("recorder.status.autolog", "日志"),
    (
        "recorder.status.tooltip_rec",
        "点击停止录制或打开回放查看器",
    ),
    ("recorder.status.tooltip_log", "实时会话自动日志记录中"),
    ("recorder.replay.title", "Asciinema 回放查看器"),
    (
        "recorder.replay.subtitle",
        "播放、暂停、拖动进度条并查看 asciinema v2（.cast）会话录像。",
    ),
    ("recorder.replay.recent", "最近录制"),
    ("recorder.replay.no_recordings", "未找到 .cast 录制文件"),
    (
        "recorder.replay.no_recordings_desc",
        "使用录制命令开始录制会话，或在下方输入任意 .cast 文件路径加载。",
    ),
    ("recorder.replay.empty_stage", "选择要回放的录制文件"),
    (
        "recorder.replay.empty_stage_desc",
        "从左侧列表选择 .cast 文件或粘贴路径，在独立终端引擎中精准回放每一帧。",
    ),
    ("recorder.replay.placeholder_path", "输入 .cast 文件路径…"),
    ("recorder.replay.speed", "倍速"),
    ("recorder.replay.markers", "书签标记"),
    ("recorder.replay.events_count", "{n} 条事件"),
    ("recorder.replay.dims", "{cols}×{rows}"),
    ("recorder.feedback.exported", "已导出会话记录至 {path}"),
    ("recorder.feedback.rec_started", "已开始录制：{path}"),
    (
        "recorder.feedback.rec_stopped",
        "已保存录制（{events} 条事件）：{path}",
    ),
    ("recorder.feedback.rec_paused", "录制已暂停"),
    ("recorder.feedback.rec_resumed", "录制已恢复"),
    (
        "recorder.feedback.no_session",
        "当前没有活动的终端会话可供导出或录制。",
    ),
    ("recorder.feedback.error", "录制插件错误：{error}"),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("", Locale::En, EN),
    TranslationBundle::new("", Locale::ZhCn, ZH_CN),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_translations_have_strict_key_parity_and_no_empty_values() {
        let en_keys: Vec<&str> = EN.iter().map(|(k, _)| *k).collect();
        let zh_keys: Vec<&str> = ZH_CN.iter().map(|(k, _)| *k).collect();

        let en_set: BTreeSet<&str> = en_keys.iter().copied().collect();
        let zh_set: BTreeSet<&str> = zh_keys.iter().copied().collect();

        assert_eq!(en_set.len(), en_keys.len(), "duplicate EN i18n keys");
        assert_eq!(zh_set.len(), zh_keys.len(), "duplicate zh-CN i18n keys");
        assert_eq!(en_set, zh_set, "EN and zh-CN i18n keys must match exactly");

        for (k, v) in EN.iter().chain(ZH_CN.iter()) {
            assert!(!k.trim().is_empty(), "empty i18n key");
            assert!(!v.trim().is_empty(), "empty i18n value for key '{k}'");
        }

        // Verify placeholder parity between EN and zh-CN
        let zh_map: std::collections::HashMap<&str, &str> = ZH_CN.iter().copied().collect();
        for &(k, en_val) in EN {
            let zh_val = zh_map[k];
            let en_ph = extract_placeholders(en_val);
            let zh_ph = extract_placeholders(zh_val);
            assert_eq!(
                en_ph, zh_ph,
                "placeholder mismatch for key '{k}': EN={en_ph:?} vs ZH={zh_ph:?}"
            );
        }
    }

    fn extract_placeholders(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '{' {
                let mut name = String::new();
                for c in chars.by_ref() {
                    if c == '}' {
                        if !name.is_empty() {
                            out.insert(name);
                        }
                        break;
                    }
                    name.push(c);
                }
            }
        }
        out
    }
}
