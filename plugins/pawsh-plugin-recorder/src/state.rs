//! Shared synchronized domain/UI state, public [`RecorderService`], and non-blocking
//! [`RecorderOutputObserver`] for `pawsh.recorder`.

use crate::config::{AutoLogFormat, ExportScopeConfig, HostLogPolicy, RecorderConfig};
use crate::logger::{
    RecorderIoError, SessionCaptureBuffer, StreamingDiskLogger, export_captured_session_to_file,
    export_engine_to_file,
};
use crate::redaction::{SecretRedactor, validate_custom_pattern};
use crate::replay::{RecordingFileEntry, ReplayPlayer, ReplaySpeed, discover_recent_recordings};
use crate::session_recorder::{ActiveCastRecorder, CompletedRecording, RecordingPhase};
use crate::template::{
    TemplateContext, extract_host_and_user, render_filename_template, unique_output_path,
};
use parking_lot::RwLock;
use pawsh_core::{SessionId, SessionTarget, TerminalSize, ThemePalette};
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, ObserverInterest, ServiceRegistry, TerminalLineEvent,
    TerminalOutputObserver, TerminalOutputObserverRegistry, TerminalRawChunkEvent,
};
use pawsh_term::{ExportFormat, ExportScope, ObserverHub, TerminalEngine};
use pawsh_ui::TextEditState;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// Focused text input inside Recorder settings or the Replay Viewer overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecorderInputFocus {
    ExportDir,
    ExportTemplate,
    CastTemplate,
    LogTemplate,
    NewHostPattern,
    NewCustomRegex,
    ReplayFilePath,
}

/// Non-fatal user-facing status feedback banner in Settings or Replay Viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecorderFeedback {
    Success(String),
    Error(String),
}

/// Snapshot of a session's active recording status for status bar & UI rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRecordingBadge {
    pub phase: RecordingPhase,
    pub elapsed_secs: f64,
    pub event_count: u64,
    pub path: PathBuf,
}

/// Private messages dispatched to `RecorderUiPlugin` via `HostAction::PluginMessage`.
#[derive(Clone, Debug)]
pub enum RecorderMessage {
    FocusInput(Option<RecorderInputFocus>),
    SetSelection {
        focus: RecorderInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleRecordingActive,
    TogglePauseRecordingActive,
    ExportActive(ExportFormat),
    SetDefaultScope(ExportScopeConfig),
    ToggleAutoLogAll,
    ToggleAutoLogTimestamps,
    SetAutoLogFormat(AutoLogFormat),
    ToggleRedactSecrets,
    ToggleRecordInput,
    SetIdleTimeLimit(Option<f64>),
    AddHostPolicy,
    ToggleHostPolicy(usize),
    RemoveHostPolicy(usize),
    AddCustomRegex,
    RemoveCustomRegex(usize),
    ResetDefaults,
    // Replay viewer controls
    OpenReplayOverlay,
    CloseReplayOverlay,
    RefreshRecentRecordings,
    LoadRecordingFile(PathBuf),
    LoadReplayFromPathInput,
    ReplayTogglePlay,
    ReplayRestart,
    ReplaySeekNormalized(f32),
    ReplaySeekSecs(f64),
    ReplaySetSpeed(ReplaySpeed),
    DismissFeedback,
}

/// Editable text buffers for Settings tab & Replay Viewer path input.
#[derive(Clone, Default)]
pub struct RecorderInputs {
    pub focused: Option<RecorderInputFocus>,
    pub export_dir: TextEditState,
    pub export_template: TextEditState,
    pub cast_template: TextEditState,
    pub log_template: TextEditState,
    pub new_host_pattern: TextEditState,
    pub new_custom_regex: TextEditState,
    pub replay_file_path: TextEditState,
}

impl RecorderInputs {
    pub fn sync_from_config(&mut self, cfg: &RecorderConfig) {
        self.export_dir = TextEditState::new(cfg.export_dir.clone());
        self.export_template = TextEditState::new(cfg.export_filename_template.clone());
        self.cast_template = TextEditState::new(cfg.cast_filename_template.clone());
        self.log_template = TextEditState::new(cfg.log_filename_template.clone());
    }

    pub fn field(&self, focus: RecorderInputFocus) -> &TextEditState {
        match focus {
            RecorderInputFocus::ExportDir => &self.export_dir,
            RecorderInputFocus::ExportTemplate => &self.export_template,
            RecorderInputFocus::CastTemplate => &self.cast_template,
            RecorderInputFocus::LogTemplate => &self.log_template,
            RecorderInputFocus::NewHostPattern => &self.new_host_pattern,
            RecorderInputFocus::NewCustomRegex => &self.new_custom_regex,
            RecorderInputFocus::ReplayFilePath => &self.replay_file_path,
        }
    }

    pub fn field_mut(&mut self, focus: RecorderInputFocus) -> &mut TextEditState {
        match focus {
            RecorderInputFocus::ExportDir => &mut self.export_dir,
            RecorderInputFocus::ExportTemplate => &mut self.export_template,
            RecorderInputFocus::CastTemplate => &mut self.cast_template,
            RecorderInputFocus::LogTemplate => &mut self.log_template,
            RecorderInputFocus::NewHostPattern => &mut self.new_host_pattern,
            RecorderInputFocus::NewCustomRegex => &mut self.new_custom_regex,
            RecorderInputFocus::ReplayFilePath => &mut self.replay_file_path,
        }
    }

    /// Commits text edits for config-backed fields back into `cfg`. Returns `true` if `cfg` changed.
    pub fn flush_config_fields(&self, cfg: &mut RecorderConfig) -> bool {
        let mut changed = false;
        let dir = self.export_dir.text().trim().to_string();
        if cfg.export_dir != dir {
            cfg.export_dir = dir;
            changed = true;
        }
        let exp = self.export_template.text().trim().to_string();
        if !exp.is_empty() && cfg.export_filename_template != exp {
            cfg.export_filename_template = exp;
            changed = true;
        }
        let cast = self.cast_template.text().trim().to_string();
        if !cast.is_empty() && cfg.cast_filename_template != cast {
            cfg.cast_filename_template = cast;
            changed = true;
        }
        let log = self.log_template.text().trim().to_string();
        if !log.is_empty() && cfg.log_filename_template != log {
            cfg.log_filename_template = log;
            changed = true;
        }
        changed
    }
}

/// Core mutable state protected by an [`RwLock`] and shared between domain, observer, service, and UI.
pub struct RecorderState {
    pub active: bool,
    pub config: RecorderConfig,
    pub config_root: PathBuf,
    pub inputs: RecorderInputs,
    pub sessions: HashMap<SessionId, SessionCaptureBuffer>,
    pub disk_loggers: HashMap<SessionId, StreamingDiskLogger>,
    pub cast_recorders: HashMap<SessionId, ActiveCastRecorder>,
    pub replay_player: Option<ReplayPlayer>,
    pub recent_recordings: Vec<RecordingFileEntry>,
    pub feedback: Option<RecorderFeedback>,
    pub runtime: Option<tokio::runtime::Handle>,
    observers: Option<Arc<TerminalOutputObserverRegistry>>,
    interest_bits: Arc<AtomicU8>,
}

impl Default for RecorderState {
    fn default() -> Self {
        let cfg = RecorderConfig::default();
        let mut inputs = RecorderInputs::default();
        inputs.sync_from_config(&cfg);
        Self {
            active: false,
            config: cfg,
            config_root: PathBuf::new(),
            inputs,
            sessions: HashMap::new(),
            disk_loggers: HashMap::new(),
            cast_recorders: HashMap::new(),
            replay_player: None,
            recent_recordings: Vec::new(),
            feedback: None,
            runtime: None,
            observers: None,
            interest_bits: Arc::new(AtomicU8::new(ObserverInterest::EMPTY.bits())),
        }
    }
}

impl RecorderState {
    /// Returns the shared lock-free [`ObserverInterest`] bitmask atomic read by [`RecorderOutputObserver`].
    pub(crate) fn interest_bits_handle(&self) -> Arc<AtomicU8> {
        Arc::clone(&self.interest_bits)
    }

    /// Computes the exact [`ObserverInterest`] currently required by active `.cast` recorders
    /// and streaming auto-loggers (`ObserverInterest::EMPTY` when idle -> 0 PTY overhead!).
    pub fn compute_observer_interest(&self) -> ObserverInterest {
        if !self.active {
            return ObserverInterest::EMPTY;
        }
        let mut interest = ObserverInterest::EMPTY;
        if self.cast_recorders.values().any(|rec| !rec.is_paused()) {
            interest |= ObserverInterest::RAW_OUTPUT;
            if self.config.record_input {
                interest |= ObserverInterest::RAW_INPUT;
            }
        }
        for logger in self.disk_loggers.values() {
            match logger.format() {
                AutoLogFormat::PlainText => interest |= ObserverInterest::LINE,
                AutoLogFormat::RawAnsi => interest |= ObserverInterest::RAW_OUTPUT,
            }
        }
        interest
    }

    /// Updates the lock-free observer interest mask and notifies [`TerminalOutputObserverRegistry`]
    /// only when the effective mask changed.
    ///
    /// Safe to invoke while holding the `RecorderState` write lock because
    /// [`RecorderOutputObserver::interest`] is 100% lock-free (reads only `AtomicU8`).
    pub fn sync_observer_interest(&self) {
        let next = self.compute_observer_interest().bits();
        let prev = self.interest_bits.swap(next, Ordering::AcqRel);
        if prev != next
            && let Some(obs) = self.observers.as_ref()
        {
            obs.refresh_interest();
        }
    }

    pub fn activate_with(&mut self, raw: Option<&toml::Value>, config_root: &Path) {
        self.active = true;
        self.config_root = config_root.to_path_buf();
        self.config = RecorderConfig::from_toml(raw);
        self.inputs.sync_from_config(&self.config);
        self.feedback = None;
        self.sync_observer_interest();
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.inputs.focused = None;
        self.replay_player = None;
        for (_, logger) in self.disk_loggers.drain() {
            logger.stop();
        }
        for (_, rec) in self.cast_recorders.drain() {
            let _ = rec.stop();
        }
        self.sessions.clear();
        self.runtime = None;
        self.sync_observer_interest();
        self.observers = None;
    }

    pub fn refresh_recent_recordings(&mut self) {
        let dir = self.config.resolved_export_dir(&self.config_root);
        self.recent_recordings = discover_recent_recordings(&dir, 40);
    }

    /// Evaluates auto-logging policy for a newly opened session without eagerly allocating an
    /// 8 MiB capture buffer for idle sessions. Returns `true` if real-time auto-logging started.
    pub fn on_session_opened(&mut self, session_id: SessionId, target: &SessionTarget) -> bool {
        let (host, _user) = extract_host_and_user(target);
        let policy = self
            .config
            .resolve_log_policy(Some(&host), &target.display_label());
        if !policy.enabled {
            return false;
        }

        let base_dir = policy.directory.as_deref().map_or_else(
            || self.config.resolved_export_dir(&self.config_root),
            crate::config::expand_tilde_path,
        );
        let ctx = TemplateContext::from_target(target);
        let filename = render_filename_template(&policy.filename_template, &ctx, None);
        let path = base_dir.join(filename);
        let redactor = SecretRedactor::new(
            policy.redact_secrets,
            &self.config.custom_redaction_patterns,
        );

        match StreamingDiskLogger::start(
            path.clone(),
            self.config.auto_log_format,
            self.config.auto_log_timestamps,
            redactor,
        ) {
            Ok(logger) => {
                tracing::info!(
                    %session_id,
                    path = %path.display(),
                    format = ?self.config.auto_log_format,
                    "started session auto-logger"
                );
                self.disk_loggers.insert(session_id, logger);
                self.sync_observer_interest();
                true
            }
            Err(err) => {
                tracing::error!(%session_id, path = %path.display(), %err, "failed to start real-time auto-logger for session");
                false
            }
        }
    }

    /// Cleans up any active logger, `.cast` recorder, or capture buffer for `session_id`.
    /// Returns `true` if a visible recording/auto-log badge was active for this session.
    pub fn on_session_closed(&mut self, session_id: SessionId) -> bool {
        let had_logger = if let Some(logger) = self.disk_loggers.remove(&session_id) {
            logger.stop();
            true
        } else {
            false
        };
        let had_recorder = if let Some(rec) = self.cast_recorders.remove(&session_id) {
            let _ = rec.stop();
            true
        } else {
            false
        };
        self.sessions.remove(&session_id);
        if had_logger || had_recorder {
            self.sync_observer_interest();
        }
        had_logger || had_recorder
    }

    pub fn on_session_resized(&mut self, session_id: SessionId, size: TerminalSize) {
        if let Some(buf) = self.sessions.get_mut(&session_id) {
            buf.update_size(size);
        }
        if let Some(rec) = self.cast_recorders.get(&session_id) {
            rec.record_resize(size);
        }
    }

    pub fn start_cast_recording(
        &mut self,
        session_id: SessionId,
        target: &SessionTarget,
        size: TerminalSize,
        palette: Option<&ThemePalette>,
    ) -> Result<PathBuf, String> {
        if let Some(existing) = self.cast_recorders.get(&session_id) {
            return Ok(existing.path().to_path_buf());
        }
        let dir = self.config.resolved_export_dir(&self.config_root);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ctx = TemplateContext::from_target(target);
        let filename =
            render_filename_template(&self.config.cast_filename_template, &ctx, Some("cast"));
        let path = unique_output_path(&dir, &filename);
        let redactor = SecretRedactor::new(
            self.config.redact_secrets,
            &self.config.custom_redaction_patterns,
        );
        let recorder = ActiveCastRecorder::start(
            session_id,
            path.clone(),
            size,
            Some(target.display_label()),
            self.config.idle_time_limit_secs,
            palette,
            self.config.record_input,
            redactor,
        )
        .map_err(|e| e.to_string())?;
        let max_bytes = self.config.max_capture_bytes_per_session;
        self.sessions
            .entry(session_id)
            .or_insert_with(|| {
                SessionCaptureBuffer::new(session_id, target.clone(), size, max_bytes)
            })
            .update_size(size);
        self.cast_recorders.insert(session_id, recorder);
        self.sync_observer_interest();
        Ok(path)
    }

    pub fn stop_cast_recording(&mut self, session_id: SessionId) -> Option<CompletedRecording> {
        let rec = self.cast_recorders.remove(&session_id)?;
        let done = rec.stop();
        self.sync_observer_interest();
        self.refresh_recent_recordings();
        Some(done)
    }

    pub fn toggle_pause_recording(&mut self, session_id: SessionId) -> Option<RecordingPhase> {
        let phase = {
            let rec = self.cast_recorders.get_mut(&session_id)?;
            if rec.is_paused() {
                rec.resume();
            } else {
                rec.pause();
            }
            rec.phase()
        };
        self.sync_observer_interest();
        Some(phase)
    }

    pub fn recording_badge(&self, session_id: SessionId) -> Option<SessionRecordingBadge> {
        let rec = self.cast_recorders.get(&session_id)?;
        Some(SessionRecordingBadge {
            phase: rec.phase(),
            elapsed_secs: rec.elapsed_secs(),
            event_count: rec.event_count(),
            path: rec.path().to_path_buf(),
        })
    }

    pub fn add_host_policy_from_input(&mut self) -> bool {
        let pattern = self.inputs.new_host_pattern.text().trim().to_string();
        if pattern.is_empty() {
            return false;
        }
        self.config
            .per_host_policies
            .push(HostLogPolicy::new(pattern, true));
        self.inputs.new_host_pattern = TextEditState::default();
        true
    }

    pub fn add_custom_regex_from_input(&mut self) -> Result<bool, String> {
        let pattern = self.inputs.new_custom_regex.text().trim().to_string();
        if pattern.is_empty() {
            return Ok(false);
        }
        validate_custom_pattern(&pattern)?;
        self.config.custom_redaction_patterns.push(pattern);
        self.inputs.new_custom_regex = TextEditState::default();
        Ok(true)
    }
}

/// Public runtime service registered by `pawsh.recorder` in [`ServiceRegistry`].
///
/// Enables Core (`pawsh-app`) or integration tests to export directly from a live
/// [`TerminalEngine`], attach a session's Wave 1 [`ObserverHub`], or control `.cast` recordings
/// programmatically.
#[derive(Clone)]
pub struct RecorderService {
    shared: Arc<RwLock<RecorderState>>,
}

impl RecorderService {
    pub fn new(shared: Arc<RwLock<RecorderState>>) -> Self {
        Self { shared }
    }

    /// Syncs Core's shared Tokio runtime handle and [`TerminalOutputObserverRegistry`] from
    /// [`ServiceRegistry`] with a fast read-only check.
    pub fn sync_services(&self, services: &ServiceRegistry) {
        let (need_rt, need_obs) = {
            let guard = self.shared.read();
            (guard.runtime.is_none(), guard.observers.is_none())
        };
        if !need_rt && !need_obs {
            return;
        }
        let rt = if need_rt {
            services
                .get::<AsyncRuntimeService>()
                .map(|r| r.handle().clone())
        } else {
            None
        };
        let obs = if need_obs {
            services.get::<TerminalOutputObserverRegistry>()
        } else {
            None
        };
        if rt.is_some() || obs.is_some() {
            let mut guard = self.shared.write();
            if let Some(handle) = rt {
                guard.runtime = Some(handle);
            }
            if let Some(registry) = obs {
                guard.observers = Some(registry);
            }
        }
    }

    /// Exports directly from a live [`TerminalEngine`] using Wave 1 [`pawsh_term::export_engine_transcript`].
    pub fn export_engine(
        &self,
        engine: &TerminalEngine,
        format: ExportFormat,
        scope: Option<ExportScope>,
        palette: &ThemePalette,
        target: &SessionTarget,
    ) -> Result<PathBuf, RecorderIoError> {
        let guard = self.shared.read();
        let resolved_scope = scope.unwrap_or_else(|| guard.config.default_export_scope.into());
        export_engine_to_file(
            engine,
            format,
            resolved_scope,
            palette,
            target,
            &guard.config,
            &guard.config_root,
        )
    }

    /// Exports a session's captured output buffer to disk (`.txt`, `.ans`, or `.html`).
    pub fn export_session(
        &self,
        session_id: SessionId,
        format: ExportFormat,
        scope: Option<ExportScope>,
        palette: &ThemePalette,
    ) -> Result<PathBuf, RecorderIoError> {
        let guard = self.shared.read();
        let capture = guard
            .sessions
            .get(&session_id)
            .ok_or(RecorderIoError::NoCapturedOutput)?;
        let resolved_scope = scope.unwrap_or_else(|| guard.config.default_export_scope.into());
        export_captured_session_to_file(
            capture,
            format,
            resolved_scope,
            palette,
            &guard.config,
            &guard.config_root,
        )
    }

    /// Starts asciinema `.cast` recording for `session_id`.
    pub fn start_recording(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
        size: TerminalSize,
        palette: Option<&ThemePalette>,
    ) -> Result<PathBuf, String> {
        self.shared
            .write()
            .start_cast_recording(session_id, target, size, palette)
    }

    /// Stops an active `.cast` recording for `session_id`, flushing all frames cleanly.
    pub fn stop_recording(&self, session_id: SessionId) -> Option<CompletedRecording> {
        self.shared.write().stop_cast_recording(session_id)
    }

    /// Pauses or resumes an active `.cast` recording for `session_id`.
    pub fn toggle_pause(&self, session_id: SessionId) -> Option<RecordingPhase> {
        self.shared.write().toggle_pause_recording(session_id)
    }

    /// Appends a named timeline marker (`"m"`) into an active `.cast` recording.
    pub fn add_marker(&self, session_id: SessionId, label: impl Into<String>) -> bool {
        let guard = self.shared.read();
        if let Some(rec) = guard.cast_recorders.get(&session_id) {
            rec.record_marker(label);
            true
        } else {
            false
        }
    }

    pub fn is_recording(&self, session_id: SessionId) -> bool {
        self.shared.read().cast_recorders.contains_key(&session_id)
    }

    pub fn is_auto_logging(&self, session_id: SessionId) -> bool {
        self.shared.read().disk_loggers.contains_key(&session_id)
    }

    /// Attaches a Wave 1 [`ObserverHub`] directly to this recorder on the shared Tokio runtime,
    /// forwarding bounded raw output chunks into active capture buffers, disk auto-loggers, and
    /// `.cast` recorders without ever blocking the VTE hot path.
    pub fn attach_observer_hub(&self, session_id: SessionId, hub: &ObserverHub) -> bool {
        let Some(handle) = self.shared.read().runtime.clone() else {
            return false;
        };
        let mut sub = hub.subscribe_raw_output(pawsh_term::DEFAULT_OBSERVER_CAPACITY);
        let shared = Arc::clone(&self.shared);
        handle.spawn(async move {
            while let Some(chunk) = sub.rx.recv().await {
                let mut guard = shared.write();
                if !guard.active {
                    break;
                }
                if let Some(buf) = guard.sessions.get_mut(&session_id) {
                    buf.update_size(chunk.size);
                    buf.push_raw_output(&chunk.data);
                }
                if let Some(logger) = guard.disk_loggers.get(&session_id) {
                    logger.enqueue_raw_bytes(&chunk.data);
                }
                if let Some(rec) = guard.cast_recorders.get(&session_id) {
                    rec.record_output(&chunk.data);
                }
            }
        });
        true
    }
}

/// Non-blocking [`TerminalOutputObserver`] registered in `PluginHost` during `activate()`.
pub struct RecorderOutputObserver {
    shared: Arc<RwLock<RecorderState>>,
    interest_bits: Arc<AtomicU8>,
}

impl RecorderOutputObserver {
    pub fn new(shared: Arc<RwLock<RecorderState>>) -> Self {
        let interest_bits = shared.read().interest_bits_handle();
        Self {
            shared,
            interest_bits,
        }
    }
}

impl TerminalOutputObserver for RecorderOutputObserver {
    #[inline]
    fn interest(&self) -> ObserverInterest {
        ObserverInterest::from_bits_truncate(self.interest_bits.load(Ordering::Acquire))
    }

    fn on_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        if !self.interest().contains(ObserverInterest::LINE) {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        if let Some(logger) = guard.disk_loggers.get(&event.session_id) {
            logger.enqueue_line(&event.text, event.timestamp_ms);
        }
        Vec::new()
    }

    fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
        if event.bytes.is_empty() {
            return;
        }
        let interest = self.interest();
        if event.is_output {
            if !interest.contains(ObserverInterest::RAW_OUTPUT) {
                return;
            }
            let mut guard = self.shared.write();
            if !guard.active {
                return;
            }
            let recording_active = guard
                .cast_recorders
                .get(&event.session_id)
                .is_some_and(|rec| {
                    rec.record_output(&event.bytes);
                    !rec.is_paused()
                });
            if recording_active && let Some(buf) = guard.sessions.get_mut(&event.session_id) {
                buf.push_raw_output(&event.bytes);
            }
            if let Some(logger) = guard.disk_loggers.get(&event.session_id) {
                logger.enqueue_raw_bytes(&event.bytes);
            }
        } else {
            if !interest.contains(ObserverInterest::RAW_INPUT) {
                return;
            }
            let guard = self.shared.read();
            if !guard.active {
                return;
            }
            if let Some(rec) = guard.cast_recorders.get(&event.session_id) {
                rec.record_input(&event.bytes);
            }
        }
    }

    fn on_session_resize(&self, session_id: SessionId, size: TerminalSize) {
        if self.interest().is_empty() {
            return;
        }
        let mut guard = self.shared.write();
        if !guard.active {
            return;
        }
        guard.on_session_resized(session_id, size);
    }
}
