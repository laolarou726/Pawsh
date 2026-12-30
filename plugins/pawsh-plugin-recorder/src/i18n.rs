//! Bilingual `en` + `zh-CN` typed translation catalogs for `pawsh.recorder`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.recorder` UI & feedback (`namespace = "recorder"`).
    pub catalog RecorderKey (namespace = "recorder", catalog = "recorder") {
        TabLabel => "tab.label",
        SettingsTitle => "settings.title",
        SettingsTabDesc => "settings.tab_desc",
        SubExportTitle => "sub.export.title",
        SubExportDesc => "sub.export.desc",
        SubAutoLoggingTitle => "sub.auto_logging.title",
        SubAutoLoggingDesc => "sub.auto_logging.desc",
        SubRedactionTitle => "sub.redaction.title",
        SubRedactionDesc => "sub.redaction.desc",
        OverviewStateRecording => "overview.state.recording",
        OverviewStatePaused => "overview.state.paused",
        OverviewStateIdle => "overview.state.idle",
        OverviewAutologAll => "overview.autolog.all",
        OverviewAutologHosts => "overview.autolog.hosts" (fn overview_autolog_hosts(count)),
        OverviewAutologOff => "overview.autolog.off",
        OverviewRedactionOn => "overview.redaction.on",
        OverviewRedactionOff => "overview.redaction.off",
        SectionExport => "section.export",
        SectionAutolog => "section.autolog",
        SectionHostPolicies => "section.host_policies",
        SectionRedaction => "section.redaction",
        SectionRecording => "section.recording",
        FieldExportDir => "field.export_dir",
        PlaceholderExportDir => "placeholder.export_dir",
        FieldExportTemplate => "field.export_template",
        FieldCastTemplate => "field.cast_template",
        FieldLogTemplate => "field.log_template",
        HintTemplateVars => "hint.template_vars" (fn hint_template_vars(vars)),
        HintTemplatePreview => "hint.template_preview" (fn hint_template_preview(preview)),
        FieldDefaultScope => "field.default_scope",
        ScopeAll => "scope.all",
        ScopeViewport => "scope.viewport",
        ActionExportText => "action.export_text",
        ActionExportAnsi => "action.export_ansi",
        ActionExportHtml => "action.export_html",
        ActionOpenReplay => "action.open_replay",
        ActionStartRec => "action.start_rec",
        ActionStopRec => "action.stop_rec",
        ActionPauseRec => "action.pause_rec",
        ActionResumeRec => "action.resume_rec",
        ActionAddPolicy => "action.add_policy",
        ActionRemove => "action.remove",
        ActionAddPattern => "action.add_pattern",
        ActionRefresh => "action.refresh",
        ActionLoadFile => "action.load_file",
        ActionPlay => "action.play",
        ActionPause => "action.pause",
        ActionRestart => "action.restart",
        ActionClose => "action.close",
        ActionResetDefaults => "action.reset_defaults",
        ToggleAutoLogAll => "toggle.auto_log_all",
        ToggleTimestamps => "toggle.timestamps",
        ToggleTimestampsDesc => "toggle.timestamps_desc",
        FieldLogFormat => "field.log_format",
        FormatPlain => "format.plain",
        FormatAnsi => "format.ansi",
        PlaceholderHostPattern => "placeholder.host_pattern",
        PolicyEnabled => "policy.enabled",
        PolicyDisabled => "policy.disabled",
        PolicyEmpty => "policy.empty",
        ToggleRedactSecrets => "toggle.redact_secrets",
        ToggleRedactSecretsDesc => "toggle.redact_secrets_desc",
        PlaceholderCustomRegex => "placeholder.custom_regex",
        RedactionCustomEmpty => "redaction.custom_empty",
        RedactionInvalidRegex => "redaction.invalid_regex" (fn redaction_invalid_regex(error)),
        FieldIdleLimit => "field.idle_limit",
        IdleOff => "idle.off",
        Idle1s => "idle.1s",
        Idle2s => "idle.2s",
        Idle5s => "idle.5s",
        ToggleRecordInput => "toggle.record_input",
        ToggleRecordInputDesc => "toggle.record_input_desc",
        StatusRecording => "status.recording" (fn status_recording(time)),
        StatusPaused => "status.paused" (fn status_paused(time)),
        StatusAutolog => "status.autolog",
        StatusRecError => "status.rec_error",
        StatusLogError => "status.log_error",
        StatusTooltipRec => "status.tooltip_rec",
        StatusTooltipLog => "status.tooltip_log",
        ToastRecErrorTitle => "toast.rec_error_title",
        ToastLogErrorTitle => "toast.log_error_title",
        ToastRecErrorBody => "toast.rec_error_body" (fn toast_rec_error_body(detail)),
        ToastLogErrorBody => "toast.log_error_body" (fn toast_log_error_body(detail)),
        ToastDismiss => "toast.dismiss",
        ReplayTitle => "replay.title",
        ReplayRecent => "replay.recent",
        ReplayNoRecordings => "replay.no_recordings",
        ReplayEmptyStage => "replay.empty_stage",
        ReplayPlaceholderPath => "replay.placeholder_path",
        ReplaySpeed => "replay.speed",
        ReplayMarkers => "replay.markers",
        ReplayEventsCount => "replay.events_count" (fn replay_events_count(n)),
        ReplayDims => "replay.dims" (fn replay_dims(cols, rows)),
        FeedbackExported => "feedback.exported" (fn feedback_exported(path)),
        FeedbackRecStarted => "feedback.rec_started" (fn feedback_rec_started(path)),
        FeedbackRecStopped => "feedback.rec_stopped" (fn feedback_rec_stopped(events, path)),
        FeedbackRecPaused => "feedback.rec_paused",
        FeedbackRecResumed => "feedback.rec_resumed",
        FeedbackNoSession => "feedback.no_session",
        FeedbackError => "feedback.error" (fn feedback_error(error)),
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.recorder` (`namespace = "cmd"`).
    pub catalog RecorderCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleRecordingTitle => "pawsh.recorder.toggle_recording.title",
        ToggleRecordingDesc => "pawsh.recorder.toggle_recording.desc",
        StartRecordingTitle => "pawsh.recorder.start.title",
        StartRecordingDesc => "pawsh.recorder.start.desc",
        StopRecordingTitle => "pawsh.recorder.stop.title",
        StopRecordingDesc => "pawsh.recorder.stop.desc",
        PauseResumeRecordingTitle => "pawsh.recorder.pause_resume_recording.title",
        PauseResumeRecordingDesc => "pawsh.recorder.pause_resume_recording.desc",
        ExportTextTitle => "pawsh.recorder.export_text.title",
        ExportTextDesc => "pawsh.recorder.export_text.desc",
        ExportAnsiTitle => "pawsh.recorder.export_ansi.title",
        ExportAnsiDesc => "pawsh.recorder.export_ansi.desc",
        ExportHtmlTitle => "pawsh.recorder.export_html.title",
        ExportHtmlDesc => "pawsh.recorder.export_html.desc",
        OpenReplayTitle => "pawsh.recorder.open_replay.title",
        OpenReplayDesc => "pawsh.recorder.open_replay.desc",
        OpenSettingsTitle => "pawsh.recorder.open_settings.title",
        OpenSettingsDesc => "pawsh.recorder.open_settings.desc",
    }
}

/// All static translation bundles registered by `pawsh.recorder`.
pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(RecorderKey::BUNDLES, RecorderCmdKey::BUNDLES);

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
