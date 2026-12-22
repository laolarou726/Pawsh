//! Bilingual `en` + `zh-CN` typed translation catalogs for `pawsh.recorder`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.recorder` UI & feedback (`namespace = "recorder"`).
    pub catalog RecorderKey (namespace = "recorder") {
        TabLabel => "tab.label" {
            en: "Recorder",
            zh_cn: "录制与日志",
        },
        SettingsTitle => "settings.title" {
            en: "Session Logging & Recording",
            zh_cn: "会话日志与终端录制",
        },
        SectionExport => "section.export" {
            en: "Transcript Export",
            zh_cn: "会话记录导出",
        },
        SectionAutolog => "section.autolog" {
            en: "Real-Time Auto-Logging",
            zh_cn: "实时自动日志",
        },
        SectionHostPolicies => "section.host_policies" {
            en: "Per-Host Logging Policies",
            zh_cn: "按主机日志策略",
        },
        SectionRedaction => "section.redaction" {
            en: "Secret Redaction",
            zh_cn: "敏感信息脱敏",
        },
        SectionRecording => "section.recording" {
            en: "Asciinema v2 Recording",
            zh_cn: "Asciinema v2 录制",
        },
        FieldExportDir => "field.export_dir" {
            en: "Export & Recording Directory",
            zh_cn: "导出与录制目录",
        },
        PlaceholderExportDir => "placeholder.export_dir" {
            en: "e.g. ~/Pawsh/recordings",
            zh_cn: "例如 ~/Pawsh/recordings",
        },
        FieldExportTemplate => "field.export_template" {
            en: "Export Filename Template",
            zh_cn: "导出文件名模板",
        },
        FieldCastTemplate => "field.cast_template" {
            en: "Recording (.cast) Template",
            zh_cn: "录制文件（.cast）模板",
        },
        FieldLogTemplate => "field.log_template" {
            en: "Auto-Log Filename Template",
            zh_cn: "自动日志文件名模板",
        },
        HintTemplateVars => "hint.template_vars" (fn hint_template_vars(vars)) {
            en: "Placeholders: {vars}",
            zh_cn: "可用占位符：{vars}",
        },
        HintTemplatePreview => "hint.template_preview" (fn hint_template_preview(preview)) {
            en: "Preview: {preview}",
            zh_cn: "预览：{preview}",
        },
        FieldDefaultScope => "field.default_scope" {
            en: "Default Export Scope",
            zh_cn: "默认导出范围",
        },
        ScopeAll => "scope.all" {
            en: "Full Scrollback",
            zh_cn: "全部回滚缓冲",
        },
        ScopeViewport => "scope.viewport" {
            en: "Visible Viewport",
            zh_cn: "当前可见视口",
        },
        ActionExportText => "action.export_text" {
            en: "Export .txt",
            zh_cn: "导出 .txt",
        },
        ActionExportAnsi => "action.export_ansi" {
            en: "Export .ans",
            zh_cn: "导出 .ans",
        },
        ActionExportHtml => "action.export_html" {
            en: "Export .html",
            zh_cn: "导出 .html",
        },
        ActionOpenReplay => "action.open_replay" {
            en: "Open Replay Viewer",
            zh_cn: "打开回放查看器",
        },
        ActionStartRec => "action.start_rec" {
            en: "Start Recording",
            zh_cn: "开始录制",
        },
        ActionStopRec => "action.stop_rec" {
            en: "Stop Recording",
            zh_cn: "停止录制",
        },
        ActionPauseRec => "action.pause_rec" {
            en: "Pause",
            zh_cn: "暂停",
        },
        ActionResumeRec => "action.resume_rec" {
            en: "Resume",
            zh_cn: "继续",
        },
        ActionAddPolicy => "action.add_policy" {
            en: "Add Policy",
            zh_cn: "添加策略",
        },
        ActionRemove => "action.remove" {
            en: "Remove",
            zh_cn: "移除",
        },
        ActionAddPattern => "action.add_pattern" {
            en: "Add Pattern",
            zh_cn: "添加规则",
        },
        ActionRefresh => "action.refresh" {
            en: "Refresh",
            zh_cn: "刷新",
        },
        ActionLoadFile => "action.load_file" {
            en: "Load File",
            zh_cn: "加载文件",
        },
        ActionPlay => "action.play" {
            en: "Play",
            zh_cn: "播放",
        },
        ActionPause => "action.pause" {
            en: "Pause",
            zh_cn: "暂停",
        },
        ActionRestart => "action.restart" {
            en: "Restart",
            zh_cn: "重播",
        },
        ActionClose => "action.close" {
            en: "Close",
            zh_cn: "关闭",
        },
        ActionResetDefaults => "action.reset_defaults" {
            en: "Reset to Defaults",
            zh_cn: "恢复默认设置",
        },
        ToggleAutoLogAll => "toggle.auto_log_all" {
            en: "Auto-log all sessions",
            zh_cn: "自动记录所有会话",
        },
        ToggleTimestamps => "toggle.timestamps" {
            en: "Prefix lines with timestamps",
            zh_cn: "每行附加时间戳",
        },
        ToggleTimestampsDesc => "toggle.timestamps_desc" {
            en: "Plain-text logs only",
            zh_cn: "仅用于纯文本日志",
        },
        FieldLogFormat => "field.log_format" {
            en: "Auto-Log Format",
            zh_cn: "自动日志格式",
        },
        FormatPlain => "format.plain" {
            en: "Plain Text",
            zh_cn: "纯文本",
        },
        FormatAnsi => "format.ansi" {
            en: "Raw ANSI",
            zh_cn: "原始 ANSI",
        },
        PlaceholderHostPattern => "placeholder.host_pattern" {
            en: "Host pattern (e.g. prod-*, db.internal)",
            zh_cn: "主机匹配模式（如 prod-*、db.internal）",
        },
        PolicyEnabled => "policy.enabled" {
            en: "Log",
            zh_cn: "记录",
        },
        PolicyDisabled => "policy.disabled" {
            en: "Skip",
            zh_cn: "跳过",
        },
        PolicyEmpty => "policy.empty" {
            en: "No per-host policies.",
            zh_cn: "暂无主机策略。",
        },
        ToggleRedactSecrets => "toggle.redact_secrets" {
            en: "Redact secrets before writing to disk",
            zh_cn: "写入磁盘前自动脱敏密钥",
        },
        ToggleRedactSecretsDesc => "toggle.redact_secrets_desc" {
            en: "AWS, Bearer/JWT, GitHub/GitLab PAT, password/secret/api_key, PEM keys",
            zh_cn: "AWS、Bearer/JWT、GitHub/GitLab PAT、password/secret/api_key、PEM 私钥",
        },
        PlaceholderCustomRegex => "placeholder.custom_regex" {
            en: "Custom regex pattern (e.g. MYAPP_TOKEN=[A-Za-z0-9]+)",
            zh_cn: "自定义正则脱敏规则（例如 MYAPP_TOKEN=[A-Za-z0-9]+）",
        },
        RedactionCustomEmpty => "redaction.custom_empty" {
            en: "No custom redaction patterns configured.",
            zh_cn: "尚未配置自定义脱敏正则规则。",
        },
        RedactionInvalidRegex => "redaction.invalid_regex" (fn redaction_invalid_regex(error)) {
            en: "Invalid regex: {error}",
            zh_cn: "无效正则表达式：{error}",
        },
        FieldIdleLimit => "field.idle_limit" {
            en: "Idle Time Limit",
            zh_cn: "空闲时长上限",
        },
        IdleOff => "idle.off" {
            en: "Off",
            zh_cn: "关闭",
        },
        Idle1s => "idle.1s" {
            en: "1s",
            zh_cn: "1 秒",
        },
        Idle2s => "idle.2s" {
            en: "2s",
            zh_cn: "2 秒",
        },
        Idle5s => "idle.5s" {
            en: "5s",
            zh_cn: "5 秒",
        },
        ToggleRecordInput => "toggle.record_input" {
            en: "Record keyboard input events",
            zh_cn: "录制键盘输入事件",
        },
        ToggleRecordInputDesc => "toggle.record_input_desc" {
            en: "May capture passwords typed at prompts.",
            zh_cn: "可能误录输入的密码。",
        },
        StatusRecording => "status.recording" (fn status_recording(time)) {
            en: "REC {time}",
            zh_cn: "录制中 {time}",
        },
        StatusPaused => "status.paused" (fn status_paused(time)) {
            en: "PAUSED {time}",
            zh_cn: "已暂停 {time}",
        },
        StatusAutolog => "status.autolog" {
            en: "LOG",
            zh_cn: "日志",
        },
        StatusTooltipRec => "status.tooltip_rec" {
            en: "Click to stop recording or open Replay Viewer",
            zh_cn: "点击停止录制或打开回放查看器",
        },
        StatusTooltipLog => "status.tooltip_log" {
            en: "Real-time session auto-logging active",
            zh_cn: "实时会话自动日志记录中",
        },
        ReplayTitle => "replay.title" {
            en: "Asciinema Replay Viewer",
            zh_cn: "Asciinema 回放查看器",
        },
        ReplayRecent => "replay.recent" {
            en: "Recent Recordings",
            zh_cn: "最近录制",
        },
        ReplayNoRecordings => "replay.no_recordings" {
            en: "No .cast recordings found",
            zh_cn: "未找到 .cast 录制文件",
        },
        ReplayEmptyStage => "replay.empty_stage" {
            en: "Select a recording to replay",
            zh_cn: "选择要回放的录制文件",
        },
        ReplayPlaceholderPath => "replay.placeholder_path" {
            en: "Path to .cast file…",
            zh_cn: "输入 .cast 文件路径…",
        },
        ReplaySpeed => "replay.speed" {
            en: "Speed",
            zh_cn: "倍速",
        },
        ReplayMarkers => "replay.markers" {
            en: "Markers",
            zh_cn: "书签标记",
        },
        ReplayEventsCount => "replay.events_count" (fn replay_events_count(n)) {
            en: "{n, plural, one {# event} other {# events}}",
            zh_cn: "{n} 条事件",
        },
        ReplayDims => "replay.dims" (fn replay_dims(cols, rows)) {
            en: "{cols}×{rows}",
            zh_cn: "{cols}×{rows}",
        },
        FeedbackExported => "feedback.exported" (fn feedback_exported(path)) {
            en: "Exported transcript to {path}",
            zh_cn: "已导出会话记录至 {path}",
        },
        FeedbackRecStarted => "feedback.rec_started" (fn feedback_rec_started(path)) {
            en: "Recording started: {path}",
            zh_cn: "已开始录制：{path}",
        },
        FeedbackRecStopped => "feedback.rec_stopped" (fn feedback_rec_stopped(events, path)) {
            en: "Recording saved ({events, plural, one {# event} other {# events}}): {path}",
            zh_cn: "已保存录制（{events} 条事件）：{path}",
        },
        FeedbackRecPaused => "feedback.rec_paused" {
            en: "Recording paused",
            zh_cn: "录制已暂停",
        },
        FeedbackRecResumed => "feedback.rec_resumed" {
            en: "Recording resumed",
            zh_cn: "录制已恢复",
        },
        FeedbackNoSession => "feedback.no_session" {
            en: "No active terminal session to export or record.",
            zh_cn: "当前没有活动的终端会话可供导出或录制。",
        },
        FeedbackError => "feedback.error" (fn feedback_error(error)) {
            en: "Recorder error: {error}",
            zh_cn: "录制插件错误：{error}",
        },
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.recorder` (`namespace = "cmd"`).
    pub catalog RecorderCmdKey (namespace = "cmd") {
        ToggleRecordingTitle => "pawsh.recorder.toggle_recording.title" {
            en: "Recorder: Start / Stop Asciinema (.cast) Recording",
            zh_cn: "录制器：开始 / 停止 Asciinema (.cast) 录制",
        },
        ToggleRecordingDesc => "pawsh.recorder.toggle_recording.desc" {
            en: "Start or stop recording the active terminal session as an asciinema v2 .cast file",
            zh_cn: "开始或停止将当前终端会话录制为 asciinema v2 .cast 文件",
        },
        StartRecordingTitle => "pawsh.recorder.start.title" {
            en: "Recorder: Start Asciinema (.cast) Recording",
            zh_cn: "录制器：开始 Asciinema (.cast) 录制",
        },
        StartRecordingDesc => "pawsh.recorder.start.desc" {
            en: "Start recording the active terminal session as an asciinema v2 .cast file",
            zh_cn: "开始将当前终端会话录制为 asciinema v2 .cast 文件",
        },
        StopRecordingTitle => "pawsh.recorder.stop.title" {
            en: "Recorder: Stop Asciinema (.cast) Recording",
            zh_cn: "录制器：停止 Asciinema (.cast) 录制",
        },
        StopRecordingDesc => "pawsh.recorder.stop.desc" {
            en: "Stop and save the active terminal session's asciinema v2 .cast recording",
            zh_cn: "停止并保存当前终端会话的 asciinema v2 .cast 录制文件",
        },
        PauseResumeRecordingTitle => "pawsh.recorder.pause_resume_recording.title" {
            en: "Recorder: Pause / Resume Active Recording",
            zh_cn: "录制器：暂停 / 恢复当前录制",
        },
        PauseResumeRecordingDesc => "pawsh.recorder.pause_resume_recording.desc" {
            en: "Pause or resume the active asciinema v2 recording without dead-air gaps",
            zh_cn: "暂停或恢复当前 asciinema v2 录制且不产生空闲停顿",
        },
        ExportTextTitle => "pawsh.recorder.export_text.title" {
            en: "Recorder: Export Transcript as Plain Text (.txt)",
            zh_cn: "录制器：导出会话记录为纯文本 (.txt)",
        },
        ExportTextDesc => "pawsh.recorder.export_text.desc" {
            en: "Export active terminal scrollback/viewport as clean UTF-8 plain text",
            zh_cn: "将当前终端回滚缓冲或视口导出为纯 UTF-8 文本",
        },
        ExportAnsiTitle => "pawsh.recorder.export_ansi.title" {
            en: "Recorder: Export Transcript as Raw ANSI (.ans)",
            zh_cn: "录制器：导出会话记录为原始 ANSI (.ans)",
        },
        ExportAnsiDesc => "pawsh.recorder.export_ansi.desc" {
            en: "Export active terminal scrollback/viewport preserving ANSI colors and OSC 8 links",
            zh_cn: "导出保留 ANSI 色彩与 OSC 8 链接的终端会话记录",
        },
        ExportHtmlTitle => "pawsh.recorder.export_html.title" {
            en: "Recorder: Export Transcript as Styled HTML (.html)",
            zh_cn: "录制器：导出会话记录为样式化 HTML (.html)",
        },
        ExportHtmlDesc => "pawsh.recorder.export_html.desc" {
            en: "Export active terminal scrollback/viewport as a self-contained styled HTML5 page",
            zh_cn: "将当前终端会话记录导出为独立的样式化 HTML5 页面",
        },
        OpenReplayTitle => "pawsh.recorder.open_replay.title" {
            en: "Recorder: Open Asciinema Replay Viewer",
            zh_cn: "录制器：打开 Asciinema 回放查看器",
        },
        OpenReplayDesc => "pawsh.recorder.open_replay.desc" {
            en: "Open the built-in asciinema v2 (.cast) player with scrub bar and speed controls",
            zh_cn: "打开内置 asciinema v2 (.cast) 播放器，支持进度拖动与倍速控制",
        },
        OpenSettingsTitle => "pawsh.recorder.open_settings.title" {
            en: "Recorder: Open Logging & Recording Settings",
            zh_cn: "录制器：打开日志与录制设置",
        },
        OpenSettingsDesc => "pawsh.recorder.open_settings.desc" {
            en: "Configure export directory, filename templates, auto-log policies, and secret redaction",
            zh_cn: "配置导出目录、文件名模板、自动日志策略与敏感信息脱敏",
        },
    }
}

/// All static translation bundles registered by `pawsh.recorder`.
pub const BUNDLES: &[TranslationBundle] = &[
    RecorderKey::BUNDLE_EN,
    RecorderKey::BUNDLE_ZH_CN,
    RecorderCmdKey::BUNDLE_EN,
    RecorderCmdKey::BUNDLE_ZH_CN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(RecorderKey);
        pawsh_core::assert_catalog_valid!(RecorderCmdKey);

        assert_eq!(
            RecorderKey::replay_events_count(1usize).format_static(Locale::En),
            "1 event"
        );
        assert_eq!(
            RecorderKey::replay_events_count(5usize).format_static(Locale::En),
            "5 events"
        );
        assert_eq!(
            RecorderKey::replay_events_count(5usize).format_static(Locale::ZhCn),
            "5 条事件"
        );
    }
}
