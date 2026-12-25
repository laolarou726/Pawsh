//! Session Logging, Secret Redaction, Transcript Export & Asciinema v2 Recording/Replay plugin
//! (`pawsh.recorder`) for Pawsh.
//!
//! Features:
//! - **One-Click Transcript Export** (`.txt` Plain Text, `.ans` Raw ANSI, `.html` Styled HTML5)
//!   backed by Wave 1 `pawsh-term` (`export_engine_transcript`) with configurable directory and
//!   filename templates (`{host}`, `{user}`, `{session}`, `{date}`, `{time}`, `{timestamp}`).
//! - **Real-Time Auto-Logging & Per-Host Policy** with non-blocking streaming disk writes and
//!   built-in + custom regex **Secret Redaction** before writing to disk.
//! - **Asciinema v2 (`.cast`) Recording & Built-In GPUI Replay Viewer** with Start/Pause/Stop,
//!   status bar recording indicator, Play/Pause, deterministic Seek Bar, Speed Control
//!   (`0.5x`, `1x`, `1.5x`, `2x`, `4x`), elapsed/total duration, and recent recordings browser.

use pawsh_ui::ui_rem;
pub mod config;
pub mod i18n;
pub mod logger;
pub mod redaction;
pub mod replay;
pub mod replay_ui;
pub mod session_recorder;
pub mod settings_tab;
pub mod state;
pub mod template;

pub use config::{
    AutoLogFormat, DEFAULT_CAST_FILENAME_TEMPLATE, DEFAULT_EXPORT_FILENAME_TEMPLATE,
    DEFAULT_LOG_FILENAME_TEMPLATE, EffectiveLogPolicy, ExportScopeConfig, HostLogPolicy,
    RecorderConfig, expand_tilde_path, glob_match_ci,
};
pub use logger::{
    HubSubscriptionHandle, RecorderIoError, SessionCaptureBuffer, StreamingDiskLogger,
    export_captured_session_to_file, export_engine_to_file, export_format_extension,
};
pub use redaction::{
    REDACTED_PEM_PLACEHOLDER, REDACTED_PLACEHOLDER, SecretRedactor, StreamingRedactor,
    validate_custom_pattern,
};
pub use replay::{
    RecordingFileEntry, ReplayMarker, ReplayPlayer, ReplaySpeed, discover_recent_recordings,
    format_duration_mmss, parse_resize_dims,
};
pub use session_recorder::{ActiveCastRecorder, CompletedRecording, RecordingPhase};
pub use state::{
    RecorderFeedback, RecorderInputFocus, RecorderMessage, RecorderOutputObserver, RecorderService,
    RecorderState, SessionRecordingBadge,
};
pub use template::{
    TemplateContext, extract_host_and_user, render_filename_template,
    render_filename_template_in_tz, sanitize_segment, unique_output_path,
};

use crate::i18n::RecorderKey;
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionTarget, TerminalSize, ThemePalette, global_i18n};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, StatusAlign,
};
use pawsh_term::ExportFormat;
use pawsh_ui::components::{StatusDot, Tone};
use pawsh_ui::{HostActionSink, IconName, TextEditOutcome, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PLUGIN_ID: &str = "pawsh.recorder";
pub const TAB_RECORDER: &str = "recorder";
pub const OVERLAY_REPLAY: &str = "pawsh.recorder.replay";

pub const CMD_TOGGLE_RECORDING: &str = "pawsh.recorder.toggle_recording";
pub const CMD_START_RECORDING: &str = "pawsh.recorder.start";
pub const CMD_STOP_RECORDING: &str = "pawsh.recorder.stop";
pub const CMD_PAUSE_RESUME_RECORDING: &str = "pawsh.recorder.pause_resume_recording";
pub const CMD_EXPORT_TEXT: &str = "pawsh.recorder.export_text";
pub const CMD_EXPORT_ANSI: &str = "pawsh.recorder.export_ansi";
pub const CMD_EXPORT_HTML: &str = "pawsh.recorder.export_html";
pub const CMD_OPEN_REPLAY: &str = "pawsh.recorder.open_replay";
pub const CMD_OPEN_SETTINGS: &str = "pawsh.recorder.open_settings";

pub const ICON_RECORDER_PATH: &str = "icons/pawsh-recorder.svg";

const ICON_RECORDER_SVG: &[u8] = IconName::CircleDot.svg_bytes();

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::FILESYSTEM_READ)
    .union(PluginCapabilities::SERVICES);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_RESIZE)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI 0.3 UI (`UiPlugin`) instances for
/// `pawsh.recorder` sharing synchronized session logging, recording, and replay state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(RecorderState::default()));
    let service = Arc::new(RecorderService::new(Arc::clone(&shared)));
    (
        Box::new(RecorderPlugin {
            shared: Arc::clone(&shared),
            service: Arc::clone(&service),
        }),
        Box::new(RecorderUiPlugin {
            shared,
            service,
            playback_task: None,
            last_active_session: None,
            last_palette: ThemePalette::core_default(),
        }),
    )
}

/// Zero-UI lifecycle plugin registering commands, shortcuts, output observer, service, and i18n.
pub struct RecorderPlugin {
    shared: Arc<RwLock<RecorderState>>,
    service: Arc<RecorderService>,
}

impl PawshPlugin for RecorderPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Session Recorder & Transcript Export",
            version: env!("CARGO_PKG_VERSION"),
            description: "Export transcripts (TXT/ANSI/HTML), stream redacted session logs to disk, and record or replay asciinema v2 (.cast) sessions.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_RECORDER_PATH, ICON_RECORDER_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared
            .write()
            .activate_with(ctx.raw_config(), ctx.config_root());
        self.service.sync_services(ctx.services());

        ctx.register_service(Arc::clone(&self.service))?;
        ctx.register_output_observer(Arc::new(RecorderOutputObserver::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_RECORDING,
                PLUGIN_ID,
                "Recorder: Start / Stop Asciinema (.cast) Recording",
            )
            .with_description(
                "Start or stop recording the active terminal session as an asciinema v2 .cast file",
            )
            .with_category("Tools")
            .with_icon(IconName::CircleDot.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-r", "ctrl-alt-r"))
            .with_shortcut_hints("⌘⌥R", "Ctrl+Alt+R"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_START_RECORDING,
                PLUGIN_ID,
                "Recorder: Start Asciinema (.cast) Recording",
            )
            .with_description(
                "Start recording the active terminal session as an asciinema v2 .cast file",
            )
            .with_category("Tools")
            .with_icon(IconName::CircleDot.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_STOP_RECORDING,
                PLUGIN_ID,
                "Recorder: Stop Asciinema (.cast) Recording",
            )
            .with_description(
                "Stop and save the active terminal session's asciinema v2 .cast recording",
            )
            .with_category("Tools")
            .with_icon(IconName::Square.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_PAUSE_RESUME_RECORDING,
                PLUGIN_ID,
                "Recorder: Pause / Resume Active Recording",
            )
            .with_description(
                "Pause or resume the active asciinema v2 recording without dead-air gaps",
            )
            .with_category("Tools")
            .with_icon(IconName::Pause.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_EXPORT_TEXT,
                PLUGIN_ID,
                "Recorder: Export Transcript as Plain Text (.txt)",
            )
            .with_description(
                "Export active terminal scrollback/viewport as clean UTF-8 plain text",
            )
            .with_category("Tools")
            .with_icon(IconName::FileText.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_EXPORT_ANSI,
                PLUGIN_ID,
                "Recorder: Export Transcript as Raw ANSI (.ans)",
            )
            .with_description(
                "Export active terminal scrollback/viewport preserving ANSI colors and OSC 8 links",
            )
            .with_category("Tools")
            .with_icon(IconName::Terminal.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_EXPORT_HTML,
                PLUGIN_ID,
                "Recorder: Export Transcript as Styled HTML (.html)",
            )
            .with_description(
                "Export active terminal scrollback/viewport as a self-contained styled HTML5 page",
            )
            .with_category("Tools")
            .with_icon(IconName::FileCode.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_REPLAY,
                PLUGIN_ID,
                "Recorder: Open Asciinema Replay Viewer",
            )
            .with_description(
                "Open the built-in asciinema v2 (.cast) player with scrub bar and speed controls",
            )
            .with_category("Tools")
            .with_icon(IconName::Play.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-shift-r", "ctrl-alt-shift-r"))
            .with_shortcut_hints("⌘⌥⇧R", "Ctrl+Alt+Shift+R"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "Recorder: Open Logging & Recording Settings",
            )
            .with_description("Configure export directory, filename templates, auto-log policies, and secret redaction")
            .with_category("Preferences")
            .with_icon(IconName::CircleDot.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = RecorderConfig::from_toml(Some(config));
        let mut st = self.shared.write();
        st.config = parsed.clone();
        if st.inputs.focused.is_none() {
            st.inputs.sync_from_config(&parsed);
        }
        st.sync_observer_interest();
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                if self.shared.write().on_session_opened(*session_id, target) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionClosed { session_id } => {
                if self.shared.write().on_session_closed(*session_id) {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionResized { session_id, size } => {
                self.shared.write().on_session_resized(*session_id, *size);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin rendering status bar recording badges, Replay Viewer modal,
/// and Preferences -> Recorder tab.
pub struct RecorderUiPlugin {
    shared: Arc<RwLock<RecorderState>>,
    service: Arc<RecorderService>,
    playback_task: Option<Task<()>>,
    last_active_session: Option<(pawsh_core::SessionId, SessionTarget, TerminalSize)>,
    last_palette: ThemePalette,
}

impl RecorderUiPlugin {
    fn save_config_action(cfg: &RecorderConfig) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg.to_toml(),
        }
    }

    fn capture_view_context(&mut self, view: &WorkspaceRenderView<'_>) {
        self.last_palette = view.theme.palette.clone();
        self.last_active_session = view
            .active_session
            .map(|s| (s.id, s.target.clone(), s.size));
    }

    fn is_replay_open(view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.map(OverlayId::as_str) == Some(OVERLAY_REPLAY)
    }

    fn is_settings_active(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_RECORDER)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn sync_playback_ticker(&mut self, window: &mut Window, cx: &mut App) {
        let should_tick = self
            .shared
            .read()
            .replay_player
            .as_ref()
            .is_some_and(ReplayPlayer::is_playing);
        if !should_tick {
            self.playback_task = None;
            return;
        }
        if self.playback_task.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        self.playback_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let mut last = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let now = Instant::now();
                let dt = now.saturating_duration_since(last).as_secs_f64();
                last = now;

                let (still_playing, dirty) = {
                    let mut st = shared.write();
                    if !st.active {
                        break;
                    }
                    match st.replay_player.as_mut() {
                        Some(player) if player.is_playing() => {
                            let changed = player.advance(dt);
                            (player.is_playing(), changed)
                        }
                        _ => (false, false),
                    }
                };
                if dirty {
                    let _ = cx.update(|_, app| app.refresh_windows());
                }
                if !still_playing {
                    break;
                }
            }
        }));
    }

    fn toggle_recording_for_active(&self) -> Vec<HostAction> {
        let i18n = global_i18n().snapshot();
        let Some((sid, target, size)) = self.last_active_session.clone() else {
            self.shared.write().feedback = Some(RecorderFeedback::Error(
                i18n.msg(RecorderKey::FeedbackNoSession).into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };

        let mut st = self.shared.write();
        if st.cast_recorders.contains_key(&sid) {
            if let Some(done) = st.stop_cast_recording(sid) {
                let path_str = done.path.display().to_string();
                st.feedback = Some(RecorderFeedback::Success(i18n.fmt(
                    RecorderKey::feedback_rec_stopped(done.event_count, &path_str),
                )));
            }
        } else {
            match st.start_cast_recording(sid, &target, size, Some(&self.last_palette)) {
                Ok(path) => {
                    let path_str = path.display().to_string();
                    st.feedback = Some(RecorderFeedback::Success(
                        i18n.fmt(RecorderKey::feedback_rec_started(&path_str)),
                    ));
                }
                Err(err) => {
                    st.feedback = Some(RecorderFeedback::Error(
                        i18n.fmt(RecorderKey::feedback_error(&err)),
                    ));
                }
            }
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn export_for_active(&self, format: ExportFormat) -> Vec<HostAction> {
        let i18n = global_i18n().snapshot();
        let Some((sid, target, size)) = self.last_active_session.clone() else {
            self.shared.write().feedback = Some(RecorderFeedback::Error(
                i18n.msg(RecorderKey::FeedbackNoSession).into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };

        // Ensure a capture buffer exists even for a quiet session so export still succeeds cleanly.
        {
            let mut st = self.shared.write();
            let max_bytes = st.config.max_capture_bytes_per_session;
            st.sessions
                .entry(sid)
                .or_insert_with(|| SessionCaptureBuffer::new(sid, target.clone(), size, max_bytes));
        }

        let res = self
            .service
            .export_session(sid, format, None, &self.last_palette);
        let mut st = self.shared.write();
        match res {
            Ok(path) => {
                let path_str = path.display().to_string();
                st.feedback = Some(RecorderFeedback::Success(
                    i18n.fmt(RecorderKey::feedback_exported(&path_str)),
                ));
            }
            Err(err) => {
                let err_str = err.to_string();
                st.feedback = Some(RecorderFeedback::Error(
                    i18n.fmt(RecorderKey::feedback_error(&err_str)),
                ));
            }
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn set_recording_for_active(&self, start: bool) -> Vec<HostAction> {
        let i18n = global_i18n().snapshot();
        let Some((sid, target, size)) = self.last_active_session.clone() else {
            self.shared.write().feedback = Some(RecorderFeedback::Error(
                i18n.msg(RecorderKey::FeedbackNoSession).into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };

        let mut st = self.shared.write();
        if start {
            if !st.cast_recorders.contains_key(&sid) {
                match st.start_cast_recording(sid, &target, size, Some(&self.last_palette)) {
                    Ok(path) => {
                        let path_str = path.display().to_string();
                        st.feedback = Some(RecorderFeedback::Success(
                            i18n.fmt(RecorderKey::feedback_rec_started(&path_str)),
                        ));
                    }
                    Err(err) => {
                        st.feedback = Some(RecorderFeedback::Error(
                            i18n.fmt(RecorderKey::feedback_error(&err)),
                        ));
                    }
                }
            }
        } else if let Some(done) = st.stop_cast_recording(sid) {
            let path_str = done.path.display().to_string();
            st.feedback = Some(RecorderFeedback::Success(i18n.fmt(
                RecorderKey::feedback_rec_stopped(done.event_count, &path_str),
            )));
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn load_recording_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match ReplayPlayer::from_file(path) {
            Ok(player) => {
                let mut st = self.shared.write();
                st.inputs.replay_file_path =
                    pawsh_ui::TextEditState::new(path.to_string_lossy().to_string());
                st.replay_player = Some(player);
                st.feedback = None;
            }
            Err(err) => {
                self.shared.write().feedback = Some(RecorderFeedback::Error(err.to_string()));
            }
        }
        self.sync_playback_ticker(window, cx);
        vec![HostAction::NotifyPluginUi]
    }

    fn process_message(
        &mut self,
        msg: RecorderMessage,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match msg {
            RecorderMessage::FocusInput(focus) => {
                self.shared.write().inputs.focused = focus;
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::SetSelection {
                focus,
                anchor,
                cursor,
            } => {
                let mut st = self.shared.write();
                st.inputs.focused = Some(focus);
                st.inputs.field_mut(focus).set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ToggleRecordingActive => self.toggle_recording_for_active(),
            RecorderMessage::TogglePauseRecordingActive => {
                if let Some((sid, _, _)) = self.last_active_session {
                    let mut st = self.shared.write();
                    if let Some(phase) = st.toggle_pause_recording(sid) {
                        let i18n = global_i18n().snapshot();
                        st.feedback = Some(RecorderFeedback::Success(
                            match phase {
                                RecordingPhase::Paused => i18n.msg(RecorderKey::FeedbackRecPaused),
                                RecordingPhase::Recording => {
                                    i18n.msg(RecorderKey::FeedbackRecResumed)
                                }
                            }
                            .into_owned(),
                        ));
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ExportActive(fmt) => self.export_for_active(fmt),
            RecorderMessage::SetDefaultScope(scope) => {
                let mut st = self.shared.write();
                st.config.default_export_scope = scope;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::ToggleAutoLogAll => {
                let mut st = self.shared.write();
                st.config.auto_log_all = !st.config.auto_log_all;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::ToggleAutoLogTimestamps => {
                let mut st = self.shared.write();
                st.config.auto_log_timestamps = !st.config.auto_log_timestamps;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::SetAutoLogFormat(fmt) => {
                let mut st = self.shared.write();
                st.config.auto_log_format = fmt;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::ToggleRedactSecrets => {
                let mut st = self.shared.write();
                st.config.redact_secrets = !st.config.redact_secrets;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::ToggleRecordInput => {
                let mut st = self.shared.write();
                st.config.record_input = !st.config.record_input;
                st.sync_observer_interest();
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::SetIdleTimeLimit(limit) => {
                let mut st = self.shared.write();
                st.config.idle_time_limit_secs = limit;
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::AddHostPolicy => {
                let mut st = self.shared.write();
                if st.add_host_policy_from_input() {
                    vec![
                        Self::save_config_action(&st.config),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    Vec::new()
                }
            }
            RecorderMessage::ToggleHostPolicy(idx) => {
                let mut st = self.shared.write();
                if let Some(p) = st.config.per_host_policies.get_mut(idx) {
                    p.enabled = !p.enabled;
                    return vec![
                        Self::save_config_action(&st.config),
                        HostAction::NotifyPluginUi,
                    ];
                }
                Vec::new()
            }
            RecorderMessage::RemoveHostPolicy(idx) => {
                let mut st = self.shared.write();
                if idx < st.config.per_host_policies.len() {
                    st.config.per_host_policies.remove(idx);
                    return vec![
                        Self::save_config_action(&st.config),
                        HostAction::NotifyPluginUi,
                    ];
                }
                Vec::new()
            }
            RecorderMessage::AddCustomRegex => {
                let mut st = self.shared.write();
                match st.add_custom_regex_from_input() {
                    Ok(true) => {
                        st.feedback = None;
                        vec![
                            Self::save_config_action(&st.config),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Ok(false) => Vec::new(),
                    Err(err) => {
                        let i18n = global_i18n().snapshot();
                        st.feedback = Some(RecorderFeedback::Error(
                            i18n.fmt(RecorderKey::redaction_invalid_regex(&err)),
                        ));
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            RecorderMessage::RemoveCustomRegex(idx) => {
                let mut st = self.shared.write();
                if idx < st.config.custom_redaction_patterns.len() {
                    st.config.custom_redaction_patterns.remove(idx);
                    return vec![
                        Self::save_config_action(&st.config),
                        HostAction::NotifyPluginUi,
                    ];
                }
                Vec::new()
            }
            RecorderMessage::ResetDefaults => {
                let mut st = self.shared.write();
                st.config = RecorderConfig::default();
                let cfg = st.config.clone();
                st.inputs.sync_from_config(&cfg);
                st.feedback = None;
                st.sync_observer_interest();
                vec![
                    Self::save_config_action(&st.config),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::OpenReplayOverlay => {
                self.shared.write().refresh_recent_recordings();
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_REPLAY)),
                    HostAction::NotifyPluginUi,
                ]
            }
            RecorderMessage::CloseReplayOverlay => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.pause();
                }
                self.shared.write().inputs.focused = None;
                self.playback_task = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            RecorderMessage::RefreshRecentRecordings => {
                self.shared.write().refresh_recent_recordings();
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::LoadRecordingFile(path) => self.load_recording_file(&path, window, cx),
            RecorderMessage::LoadReplayFromPathInput => {
                let raw = self
                    .shared
                    .read()
                    .inputs
                    .replay_file_path
                    .text()
                    .trim()
                    .to_string();
                if raw.is_empty() {
                    return Vec::new();
                }
                let path = expand_tilde_path(&raw);
                self.load_recording_file(&path, window, cx)
            }
            RecorderMessage::ReplayTogglePlay => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.toggle_play();
                }
                self.sync_playback_ticker(window, cx);
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ReplayRestart => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.restart();
                }
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ReplaySeekNormalized(norm) => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.seek_normalized(norm);
                }
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ReplaySeekSecs(secs) => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.seek(secs);
                }
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::ReplaySetSpeed(speed) => {
                if let Some(player) = self.shared.write().replay_player.as_mut() {
                    player.set_speed(speed);
                }
                vec![HostAction::NotifyPluginUi]
            }
            RecorderMessage::DismissFeedback => {
                self.shared.write().feedback = None;
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn flush_focused_config_input(&self) -> Vec<HostAction> {
        let mut st = self.shared.write();
        let mut next = st.config.clone();
        if st.inputs.flush_config_fields(&mut next) {
            next.sanitize();
            st.config = next;
            vec![
                Self::save_config_action(&st.config),
                HostAction::NotifyPluginUi,
            ]
        } else {
            vec![HostAction::NotifyPluginUi]
        }
    }
}

impl UiPlugin for RecorderUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        72
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::is_replay_open(view) || Self::is_settings_active(view)
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut st = self.shared.write();
        if !st.active {
            st.activate_with(config, config_root);
        }
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.playback_task = None;
        self.last_active_session = None;
        self.shared.write().deactivate();
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(m) = msg.downcast::<RecorderMessage>() {
            return self.process_message(*m, window, cx);
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.service.sync_services(view.services);
        self.capture_view_context(view);
        match command_id.as_str() {
            CMD_TOGGLE_RECORDING => self.toggle_recording_for_active(),
            CMD_START_RECORDING => self.set_recording_for_active(true),
            CMD_STOP_RECORDING => self.set_recording_for_active(false),
            CMD_PAUSE_RESUME_RECORDING => {
                self.process_message(RecorderMessage::TogglePauseRecordingActive, window, cx)
            }
            CMD_EXPORT_TEXT => self.export_for_active(ExportFormat::PlainText),
            CMD_EXPORT_ANSI => self.export_for_active(ExportFormat::RawAnsi),
            CMD_EXPORT_HTML => self.export_for_active(ExportFormat::StyledHtml),
            CMD_OPEN_REPLAY => self.process_message(RecorderMessage::OpenReplayOverlay, window, cx),
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_RECORDER.to_string())],
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let replay_open = Self::is_replay_open(view);
        let settings_open = Self::is_settings_active(view);
        if !replay_open && !settings_open {
            return None;
        }

        let focused = self.shared.read().inputs.focused;
        if let Some(focus) = focused {
            if keystroke.key == "escape" {
                self.shared.write().inputs.focused = None;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.key == "enter" {
                return Some(match focus {
                    RecorderInputFocus::NewHostPattern => {
                        self.process_message(RecorderMessage::AddHostPolicy, window, cx)
                    }
                    RecorderInputFocus::NewCustomRegex => {
                        self.process_message(RecorderMessage::AddCustomRegex, window, cx)
                    }
                    RecorderInputFocus::ReplayFilePath => {
                        self.process_message(RecorderMessage::LoadReplayFromPathInput, window, cx)
                    }
                    _ => self.flush_focused_config_input(),
                });
            }
            let outcome = self
                .shared
                .write()
                .inputs
                .field_mut(focus)
                .handle_keystroke(keystroke, cx, false);
            if outcome.is_handled() {
                return Some(if outcome == TextEditOutcome::TextChanged {
                    self.flush_focused_config_input()
                } else {
                    vec![HostAction::NotifyPluginUi]
                });
            }
        }

        if replay_open {
            match keystroke.key.as_str() {
                "escape" => {
                    return Some(self.process_message(
                        RecorderMessage::CloseReplayOverlay,
                        window,
                        cx,
                    ));
                }
                "space" => {
                    return Some(self.process_message(
                        RecorderMessage::ReplayTogglePlay,
                        window,
                        cx,
                    ));
                }
                _ => {}
            }
        }
        None
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::is_replay_open(view) && !Self::is_settings_active(view) {
            return None;
        }
        let st = self.shared.read();
        let focus = st.inputs.focused?;
        Some(
            st.inputs
                .field(focus)
                .selected_text()
                .unwrap_or("")
                .to_string(),
        )
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::is_replay_open(view) && !Self::is_settings_active(view) {
            return None;
        }
        let focus = self.shared.read().inputs.focused?;
        self.shared.write().inputs.field_mut(focus).insert_str(text);
        Some(self.flush_focused_config_input())
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right {
            return Vec::new();
        }
        let Some(active) = view.active_session else {
            return Vec::new();
        };
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let (badge, is_logging) = {
            let st = self.shared.read();
            (
                st.recording_badge(active.id),
                st.disk_loggers.contains_key(&active.id),
            )
        };

        let mut segments = Vec::new();
        if let Some(rec) = badge {
            let time_str = format_duration_mmss(rec.elapsed_secs);
            let (label, tone) = match rec.phase {
                RecordingPhase::Recording => (
                    view.fmt(RecorderKey::status_recording(&time_str)),
                    Tone::Danger,
                ),
                RecordingPhase::Paused => (
                    view.fmt(RecorderKey::status_paused(&time_str)),
                    Tone::Warning,
                ),
            };
            let (bg, fg, border) = ct.tone_colors(tone);
            let sink_click = Rc::clone(sink);
            segments.push(
                div()
                    .id("recorder-status-rec-badge")
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        sink_click(
                            HostAction::InvokeCommand(CommandId::from(CMD_TOGGLE_RECORDING)),
                            window,
                            cx,
                        );
                    })
                    .child(
                        StatusDot::from_tone(tone, ct)
                            .pulsing("recorder-rec-dot", rec.phase == RecordingPhase::Recording)
                            .motion(motion),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(10.5))
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .into_any_element(),
            );
        }

        if is_logging {
            let (bg, fg, border) = ct.tone_colors(Tone::Accent);
            let sink_open = Rc::clone(sink);
            segments.push(
                div()
                    .id("recorder-status-autolog-badge")
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        sink_open(
                            HostAction::OpenSettingsTab(TAB_RECORDER.to_string()),
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .text_size(ui_rem(10.0))
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(view.msg(RecorderKey::StatusAutolog)),
                    )
                    .into_any_element(),
            );
        }

        segments
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_REPLAY {
            return None;
        }
        let snap = replay_ui::ReplayRenderSnapshot::capture(&self.shared.read());
        Some(replay_ui::render_replay_overlay(&snap, view, sink))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_RECORDER.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: RecorderKey::TabLabel.key().to_string(),
            icon_path: Some(IconName::CircleDot.asset_path().to_string()),
            priority: 64,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_RECORDER, RecorderKey::SectionRecording.key())
                .with_keywords([
                    RecorderKey::FieldIdleLimit.key(),
                    RecorderKey::ToggleRecordInput.key(),
                    RecorderKey::FieldCastTemplate.key(),
                    "asciinema",
                    ".cast",
                    "session record",
                ]),
            SettingsSearchItem::new(TAB_RECORDER, RecorderKey::SectionExport.key()).with_keywords(
                [
                    RecorderKey::FieldExportDir.key(),
                    RecorderKey::FieldExportTemplate.key(),
                    RecorderKey::ActionExportText.key(),
                    RecorderKey::ActionExportAnsi.key(),
                    RecorderKey::ActionExportHtml.key(),
                ],
            ),
            SettingsSearchItem::new(TAB_RECORDER, RecorderKey::SectionAutolog.key()).with_keywords(
                [
                    RecorderKey::ToggleAutoLogAll.key(),
                    RecorderKey::ToggleTimestamps.key(),
                    RecorderKey::FieldLogFormat.key(),
                    RecorderKey::FieldLogTemplate.key(),
                ],
            ),
            SettingsSearchItem::new(TAB_RECORDER, RecorderKey::SectionRedaction.key())
                .with_keywords([
                    RecorderKey::ToggleRedactSecrets.key(),
                    RecorderKey::ToggleRedactSecretsDesc.key(),
                    RecorderKey::ActionAddPattern.key(),
                    "redact",
                    "secret",
                    "mask",
                ]),
            SettingsSearchItem::new(TAB_RECORDER, RecorderKey::SectionHostPolicies.key())
                .with_keyword(RecorderKey::ActionAddPolicy.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_RECORDER {
            return None;
        }
        let snap = settings_tab::SettingsRenderSnapshot::capture(&self.shared.read(), view);
        Some(settings_tab::render_settings_tab(&snap, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{Locale, SessionId};
    use pawsh_plugin_api::{
        ObserverInterest, PluginHost, PluginsConfig, TerminalLineEvent, TerminalRawChunkEvent,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn plugin_host_lifecycle_registers_commands_observer_service_and_purges_on_deactivate() {
        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin();
        let id = host.register(domain).expect("register recorder");
        assert_eq!(id.as_str(), PLUGIN_ID);

        let dir = std::env::temp_dir().join(format!(
            "pawsh-recorder-host-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let cfg = PluginsConfig::default();
        host.activate_configured(&cfg, &dir);

        assert!(host.is_active(&id));
        assert!(host.services().contains::<RecorderService>());
        assert_eq!(host.output_observers().len(), 1);
        // Idle recorder must report EMPTY observer interest (0 PTY chunk/line overhead).
        assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
        assert!(!host.wants_line_output());

        for cmd in [
            CMD_TOGGLE_RECORDING,
            CMD_PAUSE_RESUME_RECORDING,
            CMD_EXPORT_TEXT,
            CMD_EXPORT_ANSI,
            CMD_EXPORT_HTML,
            CMD_OPEN_REPLAY,
            CMD_OPEN_SETTINGS,
        ] {
            assert!(
                host.commands().get(&CommandId::from(cmd)).is_some(),
                "missing command {cmd}"
            );
        }

        // Verify bilingual i18n registration
        assert_eq!(host.i18n().t("recorder.tab.label"), "Recorder");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("recorder.tab.label"), "录制与日志");

        // Record & export end-to-end through PluginHost observer dispatch!
        let sid = SessionId::new();
        let target = SessionTarget::local_default();
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: sid,
            target: target.clone(),
        });

        let svc = host.services().get::<RecorderService>().expect("service");
        let cast_path = svc
            .start_recording(sid, &target, TerminalSize::new(80, 24), None)
            .expect("start rec");
        assert!(svc.is_recording(sid));
        assert!(
            host.output_observers()
                .has_interest(ObserverInterest::RAW_OUTPUT)
        );

        host.dispatch_raw_chunk(&TerminalRawChunkEvent {
            session_id: sid,
            is_output: true,
            bytes: b"\x1b[32mhello\x1b[0m password=TopSecret42\r\n".to_vec(),
            timestamp_ms: 100,
        });
        host.dispatch_line_output(&TerminalLineEvent::new_bounded(
            sid,
            None,
            1,
            "hello password=TopSecret42",
            None,
            100,
        ));

        let completed = svc.stop_recording(sid).expect("stop recording");
        assert_eq!(completed.path, cast_path);
        assert!(completed.event_count >= 1);
        assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);

        // Replay the recorded cast file
        let mut player = ReplayPlayer::from_file(&cast_path).expect("replay recorded file");
        player.seek(player.total_duration() + 1.0);
        let vp = player.plain_text_viewport();
        assert!(vp.contains("hello password=[REDACTED]"));
        assert!(!vp.contains("TopSecret42"));

        // Export captured session to HTML
        let html_path = svc
            .export_session(
                sid,
                ExportFormat::StyledHtml,
                None,
                &ThemePalette::core_default(),
            )
            .expect("export html");
        let html = std::fs::read_to_string(&html_path).expect("read html");
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(!html.contains("TopSecret42"));

        // Deactivate purges 100% of commands, services, observers, and hooks!
        host.deactivate_plugin(&id).expect("deactivate");
        assert!(!host.is_active(&id));
        assert!(!host.services().contains::<RecorderService>());
        assert!(host.output_observers().is_empty());
        assert!(host.hook_mask().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_host_auto_logging_writes_redacted_log_only_for_matching_hosts() {
        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin();
        host.register(domain).unwrap();

        let dir = std::env::temp_dir().join(format!(
            "pawsh-recorder-autolog-host-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let rec_cfg = RecorderConfig {
            auto_log_all: false,
            per_host_policies: vec![HostLogPolicy::new("prod-*", true)],
            redact_secrets: true,
            ..RecorderConfig::default()
        };
        let mut pcfg = PluginsConfig::default();
        pcfg.set_raw(PLUGIN_ID, rec_cfg.to_toml());
        host.activate_configured(&pcfg, &dir);

        let svc = host.services().get::<RecorderService>().unwrap();
        let prod_sid = SessionId::new();
        let dev_sid = SessionId::new();
        let prod_target = SessionTarget {
            transport_id: "ssh".to_string(),
            label: "prod-api-01".to_string(),
            subtitle: Some("deploy@prod-api-01".to_string()),
            icon_path: None,
            color_tag: None,
            env_tag: Some("prod".to_string()),
            payload: serde_json::json!({ "host": "prod-api-01", "username": "deploy" }),
        };
        let dev_target = SessionTarget {
            transport_id: "ssh".to_string(),
            label: "dev-box".to_string(),
            subtitle: Some("dev@dev-box".to_string()),
            icon_path: None,
            color_tag: None,
            env_tag: Some("dev".to_string()),
            payload: serde_json::json!({ "host": "dev-box", "username": "dev" }),
        };

        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: prod_sid,
            target: prod_target,
        });
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: dev_sid,
            target: dev_target,
        });

        assert!(svc.is_auto_logging(prod_sid));
        assert!(!svc.is_auto_logging(dev_sid));
        assert!(host.output_observers().has_interest(ObserverInterest::LINE));
        assert!(host.wants_line_output());

        host.dispatch_line_output(&TerminalLineEvent::new_bounded(
            prod_sid,
            None,
            1,
            "Authorization: Bearer super_secret_token_value",
            None,
            1_700_000_000_000,
        ));
        host.dispatch_host_event(&HostEvent::SessionClosed {
            session_id: prod_sid,
        });
        assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
        assert!(!host.wants_line_output());

        let rec_dir = dir.join("recordings");
        let log_files: Vec<_> = std::fs::read_dir(&rec_dir)
            .expect("recordings dir")
            .flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("log"))
            .collect();
        assert_eq!(log_files.len(), 1);
        let content = std::fs::read_to_string(log_files[0].path()).unwrap();
        assert!(content.contains("Bearer [REDACTED_TOKEN]"));
        assert!(!content.contains("super_secret_token_value"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn observer_hub_attachment_streams_raw_output_to_cast_recorder() {
        let mut host = PluginHost::new();
        host.services()
            .register_core(Arc::new(pawsh_plugin_api::AsyncRuntimeService(
                tokio::runtime::Handle::current(),
            )));
        let (domain, _ui) = create_plugin();
        host.register(domain).unwrap();

        let dir = std::env::temp_dir().join(format!(
            "pawsh-recorder-hub-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        host.activate_configured(&PluginsConfig::default(), &dir);

        let sid = SessionId::new();
        let target = SessionTarget::local_default();
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: sid,
            target: target.clone(),
        });

        let svc = host.services().get::<RecorderService>().unwrap();
        let hub = Arc::new(pawsh_term::ObserverHub::new(sid));
        assert!(svc.attach_observer_hub(sid, &hub));

        let cast_path = svc
            .start_recording(sid, &target, TerminalSize::new(80, 24), None)
            .unwrap();
        hub.observe_bytes(b"hello from ObserverHub\r\n", TerminalSize::new(80, 24), 0);
        tokio::time::sleep(Duration::from_millis(50)).await;

        let done = svc.stop_recording(sid).unwrap();
        assert!(done.event_count >= 1);
        let raw = std::fs::read_to_string(&cast_path).unwrap();
        assert!(raw.contains("hello from ObserverHub"));

        let discovered = discover_recent_recordings(&dir.join("recordings"), 10);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].path, cast_path);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
