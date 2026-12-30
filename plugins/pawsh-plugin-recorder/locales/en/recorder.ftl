# Fluent translation catalog `RecorderKey` (`recorder.*`) — English (`en`)
recorder-tab-label = Recorder
recorder-settings-title = Session Logging & Recording
recorder-settings-tab_desc = Export terminal transcripts, auto-log sessions, redact secrets, and record asciinema casts.
recorder-sub-export-title = Export & Templates
recorder-sub-export-desc = Output directory, filename templates, and default export scope
recorder-sub-auto_logging-title = Auto-Logging & Host Policies
recorder-sub-auto_logging-desc = Real-time disk logging, log format, timestamps, and host filters
recorder-sub-redaction-title = Redaction & Asciinema
recorder-sub-redaction-desc = Secret redaction patterns, idle time limit, and input capture
recorder-overview-state-recording = Recording
recorder-overview-state-paused = Paused
recorder-overview-state-idle = Idle
recorder-overview-autolog-all = Auto-log: All
recorder-overview-autolog-hosts =
    { $count ->
        [one] Auto-log: { $count } host
       *[other] Auto-log: { $count } hosts
    }
recorder-overview-autolog-off = Auto-log: Off
recorder-overview-redaction-on = Redaction: On
recorder-overview-redaction-off = Redaction: Off
recorder-section-export = Transcript Export
recorder-section-autolog = Auto-Logging
recorder-section-host_policies = Per-Host Logging Policies
recorder-section-redaction = Secret Redaction
recorder-section-recording = Session Recording
recorder-field-export_dir = Export & Recording Directory
recorder-placeholder-export_dir = e.g. ~/Pawsh/recordings
recorder-field-export_template = Export Filename Template
recorder-field-cast_template = Recording Template
recorder-field-log_template = Auto-Log Filename Template
recorder-hint-template_vars = Placeholders: { $vars }
recorder-hint-template_preview = Preview: { $preview }
recorder-field-default_scope = Default Export Scope
recorder-scope-all = Full Scrollback
recorder-scope-viewport = Visible Viewport
recorder-action-export_text = Export .txt
recorder-action-export_ansi = Export .ans
recorder-action-export_html = Export .html
recorder-action-open_replay = Open Replay Viewer
recorder-action-start_rec = Start Recording
recorder-action-stop_rec = Stop Recording
recorder-action-pause_rec = Pause
recorder-action-resume_rec = Resume
recorder-action-add_policy = Add Policy
recorder-action-remove = Remove
recorder-action-add_pattern = Add Pattern
recorder-action-refresh = Refresh
recorder-action-load_file = Load File
recorder-action-play = Play
recorder-action-pause = Pause
recorder-action-restart = Restart
recorder-action-close = Close
recorder-action-reset_defaults = Reset to Defaults
recorder-toggle-auto_log_all = Auto-log all sessions
recorder-toggle-timestamps = Prefix lines with timestamps
recorder-toggle-timestamps_desc = Plain-text logs only
recorder-field-log_format = Auto-Log Format
recorder-format-plain = Plain Text
recorder-format-ansi = Raw ANSI
recorder-placeholder-host_pattern = Host pattern (e.g. prod-*, db.internal)
recorder-policy-enabled = Log
recorder-policy-disabled = Skip
recorder-policy-empty = No per-host policies.
recorder-toggle-redact_secrets = Redact secrets
recorder-toggle-redact_secrets_desc = AWS, Bearer/JWT, GitHub/GitLab tokens, passwords, PEM keys
recorder-placeholder-custom_regex = Custom regex pattern
recorder-redaction-custom_empty = No custom patterns.
recorder-redaction-invalid_regex = Invalid regex: { $error }
recorder-field-idle_limit = Idle Time Limit
recorder-idle-off = Off
recorder-idle-1s = 1s
recorder-idle-2s = 2s
recorder-idle-5s = 5s
recorder-toggle-record_input = Record keyboard input events
recorder-toggle-record_input_desc = May capture passwords typed at prompts.
recorder-status-recording = REC { $time }
recorder-status-paused = PAUSED { $time }
recorder-status-autolog = LOG
recorder-status-rec_error = REC ERR
recorder-status-log_error = LOG ERR
recorder-status-tooltip_rec = Click to stop recording or open Replay Viewer
recorder-status-tooltip_log = Session auto-logging active
recorder-toast-rec_error_title = Recording Stopped
recorder-toast-log_error_title = Auto-Logging Stopped
recorder-toast-rec_error_body = Disk write error stopped recording: { $detail }
recorder-toast-log_error_body = Disk write error stopped auto-logging: { $detail }
recorder-toast-dismiss = Dismiss
recorder-replay-title = Asciinema Replay Viewer
recorder-replay-recent = Recent Recordings
recorder-replay-no_recordings = No .cast recordings found
recorder-replay-empty_stage = Select a recording to replay
recorder-replay-placeholder_path = Path to .cast file…
recorder-replay-speed = Speed
recorder-replay-markers = Markers
recorder-replay-events_count =
    { $n ->
        [one] { $n } event
       *[other] { $n } events
    }
recorder-replay-dims = { $cols }×{ $rows }
recorder-feedback-exported = Exported transcript to { $path }
recorder-feedback-rec_started = Recording started: { $path }
recorder-feedback-rec_stopped =
    Recording saved ({ $events ->
        [one] { $events } event
       *[other] { $events } events
    }): { $path }
recorder-feedback-rec_paused = Recording paused
recorder-feedback-rec_resumed = Recording resumed
recorder-feedback-no_session = No active terminal session.
recorder-feedback-error = Recorder error: { $error }
