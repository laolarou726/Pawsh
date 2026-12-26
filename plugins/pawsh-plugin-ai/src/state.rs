//! Synchronized domain/UI state, per-session failed OSC 133 command tracking, bounded output
//! tail capture, and zero-polling async Tokio wakeup coordinator for `pawsh.ai`.

use crate::config::{AiConfig, AiProviderKind, EnvironmentTier, ShellKind, TargetOs};
use crate::i18n::AiKey;
use crate::providers::{FailedCommandDiagnosis, OutputSummary, is_loopback_host};
use crate::safety::{
    AiCommandProposal, PreparedCommandAction, UserCommandIntent, evaluate_command_action,
};
use crate::service::{
    AiAssistantService, CommandSynthesisRequest, ExplainFailedRequest, RedactedAiPayload,
    prepare_explain_failed_payload, prepare_summarize_payload, prepare_synthesis_payload,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{PaneId, RedactionResult, SessionId, validate_redaction_pattern};
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, ObserverInterest, ServiceRegistry, TerminalLineEvent,
    TerminalOutputObserver, TerminalOutputObserverRegistry,
};
use pawsh_ui::TextEditState;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use tokio::sync::Notify;
use zeroize::Zeroizing;

/// Default logical width of the right-docked AI Assistant drawer.
pub const DEFAULT_AI_DRAWER_WIDTH_PX: f32 = 380.0;

/// Maximum completed output lines retained per session for "Explain & Fix" & "Summarize Output".
const MAX_OUTPUT_TAIL_LINES: usize = 80;

/// Active workflow tab inside the AI Assistant overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AiOverlayMode {
    #[default]
    GenerateCommand,
    ExplainFailed,
    SummarizeOutput,
}

/// Focused text/secret input inside the AI Assistant overlay or Preferences tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiInputFocus {
    Prompt,
    OutputText,
    SettingsModel,
    SettingsBaseUrl,
    SettingsApiKey,
    SettingsRedactionDenylist,
    SettingsRedactionAllowlist,
}

impl AiInputFocus {
    #[inline]
    pub const fn is_secret(self) -> bool {
        matches!(self, Self::SettingsApiKey)
    }

    #[inline]
    pub const fn is_redaction_pattern(self) -> bool {
        matches!(
            self,
            Self::SettingsRedactionDenylist | Self::SettingsRedactionAllowlist
        )
    }
}

/// Non-fatal feedback banner displayed in Settings or AI Assistant modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiFeedback {
    Info(String),
    Success(String),
    Error(String),
}

/// Captured metadata for the most recent failed OSC 133 command block in a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedCommandRecord {
    pub session_id: SessionId,
    pub block_id: u64,
    pub command: String,
    pub exit_code: i32,
    pub cwd: Option<String>,
    pub output_tail: String,
}

/// Active terminal session context snapshotted when rendering or invoking the AI assistant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSessionContext {
    pub pane_id: Option<PaneId>,
    pub session_id: Option<SessionId>,
    pub shell: ShellKind,
    pub os: TargetOs,
    pub cwd: Option<String>,
    pub env_tier: EnvironmentTier,
}

impl Default for ActiveSessionContext {
    fn default() -> Self {
        Self {
            pane_id: None,
            session_id: None,
            shell: ShellKind::default_for_host_os(),
            os: TargetOs::current(),
            cwd: None,
            env_tier: EnvironmentTier::Local,
        }
    }
}

/// Private UI messages dispatched via `HostAction::PluginMessage` to `AiUiPlugin`.
#[derive(Clone, Debug)]
pub enum AiMessage {
    FocusInput(Option<AiInputFocus>),
    SetSelection {
        focus: AiInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleRevealApiKey,
    SetProvider(AiProviderKind),
    ToggleAllowHttp,
    ToggleRequireOsVerification,
    ToggleIncludeCwd,
    ToggleFailedCommandBadge,
    AddDenylistPattern,
    RemoveDenylistPattern(usize),
    AddAllowlistPattern,
    RemoveAllowlistPattern(usize),
    SaveApiKeyToKeychain,
    ClearApiKeyFromKeychain,
    TestConnection,
    ResetDefaults,
    // Docked drawer / overlay workflow messages
    ToggleDrawer,
    OpenDrawer(AiOverlayMode),
    CloseDrawer,
    OpenOverlay(AiOverlayMode),
    CloseOverlay,
    OpenSettings,
    SetMode(AiOverlayMode),
    TogglePayloadPreview,
    UseExamplePrompt(String),
    SubmitGenerate,
    SubmitExplainFailed,
    SubmitSummarize,
    ToggleElevatedConfirmed,
    ArmRunConfirmation,
    CancelRunConfirmation,
    ExecuteIntent(UserCommandIntent),
    DismissFeedback,
}

/// Editable text inputs for AI Assistant modal and Preferences tab.
#[derive(Clone, Default)]
pub struct AiInputs {
    pub focused: Option<AiInputFocus>,
    pub prompt: TextEditState,
    pub output_text: TextEditState,
    pub settings_model: TextEditState,
    pub settings_base_url: TextEditState,
    pub settings_api_key: TextEditState,
    pub settings_denylist_pattern: TextEditState,
    pub settings_allowlist_pattern: TextEditState,
    pub denylist_error: Option<String>,
    pub allowlist_error: Option<String>,
    pub reveal_api_key: bool,
}

impl AiInputs {
    pub fn sync_from_config(&mut self, cfg: &AiConfig) {
        let profile = cfg.active_profile();
        self.settings_model = TextEditState::new(profile.model);
        self.settings_base_url = TextEditState::new(profile.base_url);
    }

    pub fn clear_secret_input(&mut self) {
        self.settings_api_key = TextEditState::default();
        self.reveal_api_key = false;
    }

    pub fn clear_redaction_inputs(&mut self) {
        self.settings_denylist_pattern = TextEditState::default();
        self.settings_allowlist_pattern = TextEditState::default();
        self.denylist_error = None;
        self.allowlist_error = None;
    }

    pub fn clear_error_for(&mut self, focus: AiInputFocus) {
        match focus {
            AiInputFocus::SettingsRedactionDenylist => self.denylist_error = None,
            AiInputFocus::SettingsRedactionAllowlist => self.allowlist_error = None,
            _ => {}
        }
    }

    pub fn field(&self, focus: AiInputFocus) -> &TextEditState {
        match focus {
            AiInputFocus::Prompt => &self.prompt,
            AiInputFocus::OutputText => &self.output_text,
            AiInputFocus::SettingsModel => &self.settings_model,
            AiInputFocus::SettingsBaseUrl => &self.settings_base_url,
            AiInputFocus::SettingsApiKey => &self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &self.settings_allowlist_pattern,
        }
    }

    pub fn field_mut(&mut self, focus: AiInputFocus) -> &mut TextEditState {
        match focus {
            AiInputFocus::Prompt => &mut self.prompt,
            AiInputFocus::OutputText => &mut self.output_text,
            AiInputFocus::SettingsModel => &mut self.settings_model,
            AiInputFocus::SettingsBaseUrl => &mut self.settings_base_url,
            AiInputFocus::SettingsApiKey => &mut self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &mut self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &mut self.settings_allowlist_pattern,
        }
    }

    /// Commits non-secret model & URL text fields back into `cfg`. NEVER touches API keys.
    pub fn flush_non_secret_config(&self, cfg: &mut AiConfig) -> bool {
        let profile = cfg.profile_mut(cfg.provider);
        let mut changed = false;
        let model = self.settings_model.text().trim().to_string();
        if !model.is_empty() && profile.model != model {
            profile.model = model;
            changed = true;
        }
        let base_url = self.settings_base_url.text().trim().to_string();
        if !base_url.is_empty() && profile.base_url != base_url {
            profile.base_url = base_url;
            changed = true;
        }
        changed
    }
}

/// Shared UI & workflow state synchronized across domain plugin, background Tokio tasks, and GPUI.
pub struct AiUiState {
    pub drawer_open: bool,
    pub drawer_width_px: f32,
    pub mode: AiOverlayMode,
    pub busy: bool,
    pub testing_connection: bool,
    pub inputs: AiInputs,
    pub keychain_has_key: HashMap<AiProviderKind, bool>,
    pub vault_backend_name: String,
    pub session_cwds: HashMap<SessionId, String>,
    pub session_output_tails: HashMap<SessionId, VecDeque<Zeroizing<String>>>,
    pub failed_commands: HashMap<SessionId, FailedCommandRecord>,
    pub active_context: ActiveSessionContext,
    pub proposal: Option<AiCommandProposal>,
    pub diagnosis: Option<FailedCommandDiagnosis>,
    pub summary: Option<OutputSummary>,
    pub preview_payload_open: bool,
    pub last_sent_payload: Option<RedactedAiPayload>,
    pub elevated_confirmed: bool,
    pub run_confirmation_armed: bool,
    pub feedback: Option<AiFeedback>,
}

impl Default for AiUiState {
    fn default() -> Self {
        Self {
            drawer_open: false,
            drawer_width_px: DEFAULT_AI_DRAWER_WIDTH_PX,
            mode: AiOverlayMode::GenerateCommand,
            busy: false,
            testing_connection: false,
            inputs: AiInputs::default(),
            keychain_has_key: HashMap::new(),
            vault_backend_name: String::new(),
            session_cwds: HashMap::new(),
            session_output_tails: HashMap::new(),
            failed_commands: HashMap::new(),
            active_context: ActiveSessionContext::default(),
            proposal: None,
            diagnosis: None,
            summary: None,
            preview_payload_open: false,
            last_sent_payload: None,
            elevated_confirmed: false,
            run_confirmation_armed: false,
            feedback: None,
        }
    }
}

impl AiUiState {
    pub fn record_output_line(&mut self, session_id: SessionId, line: &str) {
        let queue = self.session_output_tails.entry(session_id).or_default();
        while queue.len() >= MAX_OUTPUT_TAIL_LINES {
            queue.pop_front();
        }
        queue.push_back(Zeroizing::new(line.to_string()));
    }

    pub fn recent_output_for(&self, session_id: SessionId) -> String {
        self.session_output_tails
            .get(&session_id)
            .map_or_default(|q| {
                q.iter()
                    .map(|line| line.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
    }

    /// Returns the redacted recent terminal output tail for `session_id` using `cfg`'s active
    /// built-in + denylist + allowlist redactor, zeroizing the intermediate joined buffer.
    pub fn recent_output_redacted(&self, session_id: SessionId, cfg: &AiConfig) -> RedactionResult {
        let raw = Zeroizing::new(self.recent_output_for(session_id));
        cfg.build_redactor().redact_detailed(&raw)
    }

    /// Computes the exact live redacted payload that will be sent to the AI provider for the
    /// active overlay mode, driving both the redaction counter badge and the collapsible
    /// **"Preview what will be sent"** disclosure.
    pub fn preview_outbound_payload(&self, cfg: &AiConfig) -> Option<RedactedAiPayload> {
        match self.mode {
            AiOverlayMode::GenerateCommand => {
                let prompt = self.inputs.prompt.text().trim();
                if prompt.is_empty() {
                    return None;
                }
                let req = CommandSynthesisRequest {
                    prompt: prompt.to_string(),
                    selection: None,
                    shell: self.active_context.shell.clone(),
                    os: self.active_context.os,
                    cwd: self.active_context.cwd.clone(),
                    env_tier: self.active_context.env_tier,
                };
                prepare_synthesis_payload(cfg, &req).ok()
            }
            AiOverlayMode::ExplainFailed => {
                let rec = self
                    .active_context
                    .session_id
                    .and_then(|sid| self.failed_commands.get(&sid))?;
                let req = ExplainFailedRequest {
                    command: rec.command.clone(),
                    exit_code: rec.exit_code,
                    output_tail: rec.output_tail.clone(),
                    env_tier: self.active_context.env_tier,
                    shell: self.active_context.shell.clone(),
                    os: self.active_context.os,
                    cwd: rec.cwd.clone().or_else(|| self.active_context.cwd.clone()),
                };
                prepare_explain_failed_payload(cfg, &req)
                    .ok()
                    .map(|(payload, _)| payload)
            }
            AiOverlayMode::SummarizeOutput => {
                let manual = self.inputs.output_text.text().trim();
                let source = Zeroizing::new(if !manual.is_empty() {
                    manual.to_string()
                } else if let Some(sid) = self.active_context.session_id {
                    self.recent_output_for(sid)
                } else {
                    String::new()
                });
                if source.trim().is_empty() {
                    return None;
                }
                let hint = format!("Environment: {}", self.active_context.env_tier.label());
                prepare_summarize_payload(cfg, &source, Some(&hint)).ok()
            }
        }
    }

    pub fn recent_output_line_count(&self, session_id: SessionId) -> usize {
        self.session_output_tails
            .get(&session_id)
            .map_or(0, VecDeque::len)
    }

    /// Returns `true` when the active provider expects an API key and none is stored yet.
    pub fn needs_api_key_setup(&self, cfg: &AiConfig) -> bool {
        if !cfg.provider.supports_api_key() {
            return false;
        }
        if self
            .keychain_has_key
            .get(&cfg.provider)
            .copied()
            .unwrap_or(false)
        {
            return false;
        }
        if cfg.provider.requires_api_key() {
            return true;
        }
        // For OpenAI-Compatible endpoints, remote (non-loopback) endpoints normally require a key.
        let base_url = cfg.active_profile().base_url;
        let is_local = reqwest::Url::parse(base_url.trim())
            .ok()
            .and_then(|u| u.host_str().map(is_loopback_host))
            .unwrap_or(false);
        !is_local
    }

    pub fn clear_proposal_confirmations(&mut self) {
        self.elevated_confirmed = false;
        self.run_confirmation_armed = false;
    }

    pub fn active_proposal(&self) -> Option<&AiCommandProposal> {
        match self.mode {
            AiOverlayMode::GenerateCommand => self.proposal.as_ref(),
            AiOverlayMode::ExplainFailed => self
                .diagnosis
                .as_ref()
                .and_then(|d| d.suggested_fix.as_ref()),
            AiOverlayMode::SummarizeOutput => None,
        }
    }
}

/// Thread-safe action queued by background Tokio tasks and drained on the GPUI thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingAiAction {
    NotifyPluginUi,
}

impl PendingAiAction {
    fn into_host_action(self) -> HostAction {
        match self {
            Self::NotifyPluginUi => HostAction::NotifyPluginUi,
        }
    }
}

/// Async coordinator bridging `AiAssistantService`, OS Keychain checks, and zero-polling GPUI wakeup.
pub struct AiCoordinator {
    pub active: Arc<RwLock<bool>>,
    pub config: Arc<RwLock<AiConfig>>,
    pub ui: RwLock<AiUiState>,
    pub service: Arc<AiAssistantService>,
    pub runtime: RwLock<Option<tokio::runtime::Handle>>,
    pub output_observers: RwLock<Option<Arc<TerminalOutputObserverRegistry>>>,
    pub result_notify: Arc<Notify>,
    pub pending_actions: Mutex<Vec<PendingAiAction>>,
}

impl AiCoordinator {
    pub fn new(
        service: Arc<AiAssistantService>,
        active: Arc<RwLock<bool>>,
        config: Arc<RwLock<AiConfig>>,
    ) -> Self {
        let mut ui = AiUiState {
            vault_backend_name: service.vault().backend_name().to_string(),
            ..AiUiState::default()
        };
        ui.inputs.sync_from_config(&config.read());
        Self {
            active,
            config,
            ui: RwLock::new(ui),
            service,
            runtime: RwLock::new(None),
            output_observers: RwLock::new(None),
            result_notify: Arc::new(Notify::new()),
            pending_actions: Mutex::new(Vec::new()),
        }
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if let Some(rt) = services.get::<AsyncRuntimeService>() {
            *self.runtime.write() = Some(rt.handle().clone());
        }
        if let Some(obs) = services.get::<TerminalOutputObserverRegistry>() {
            *self.output_observers.write() = Some(obs);
        }
    }

    /// Returns `true` when AI output line capture should subscribe to terminal output lines.
    #[inline]
    pub fn wants_output_capture(&self) -> bool {
        *self.active.read()
    }

    /// Notifies the host [`TerminalOutputObserverRegistry`] to recompute aggregated
    /// [`ObserverInterest`] after plugin activation/deactivation or config changes.
    pub fn refresh_observer_interest(&self) {
        if let Some(obs) = self.output_observers.read().as_ref() {
            obs.refresh_interest();
        }
    }

    pub fn drain_pending_actions(&self) -> Vec<HostAction> {
        let mut guard = self.pending_actions.lock();
        guard
            .drain(..)
            .map(PendingAiAction::into_host_action)
            .collect()
    }

    pub fn notify_ui(&self) {
        self.pending_actions
            .lock()
            .push(PendingAiAction::NotifyPluginUi);
        self.result_notify.notify_one();
    }

    /// Queries OS Keychain metadata (`has_api_key`) for the active provider without prompting biometrics.
    pub fn refresh_keychain_status_async(self: &Arc<Self>, provider: AiProviderKind) {
        let Some(rt) = self.runtime.read().clone() else {
            return;
        };
        if !*self.active.read() {
            return;
        }
        let this = Arc::clone(self);
        rt.spawn(async move {
            let has = this.service.has_api_key(provider).await.unwrap_or(false);
            let backend = this.service.vault_status().await.display_name;
            {
                let mut ui = this.ui.write();
                ui.keychain_has_key.insert(provider, has);
                if !backend.is_empty() {
                    ui.vault_backend_name = backend;
                }
            }
            this.notify_ui();
        });
    }

    pub fn save_api_key_async(self: &Arc<Self>) -> Vec<HostAction> {
        let (provider, raw_key) = {
            let mut ui = self.ui.write();
            let key = Zeroizing::new(ui.inputs.settings_api_key.text().trim().to_string());
            ui.inputs.clear_secret_input();
            let provider = self.config.read().provider;
            (provider, key)
        };
        if raw_key.is_empty() {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorEnterApiKey)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        }
        let Some(rt) = self.runtime.read().clone() else {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            match this.service.store_api_key(provider, raw_key).await {
                Ok(()) => {
                    let mut ui = this.ui.write();
                    ui.keychain_has_key.insert(provider, true);
                    ui.feedback = Some(AiFeedback::Success(
                        pawsh_core::global_i18n()
                            .msg(AiKey::FeedbackKeySaved)
                            .into_owned(),
                    ));
                }
                Err(err) => {
                    this.ui.write().feedback = Some(AiFeedback::Error(err.to_string()));
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    pub fn clear_api_key_async(self: &Arc<Self>) -> Vec<HostAction> {
        let provider = self.config.read().provider;
        self.ui.write().inputs.clear_secret_input();
        let Some(rt) = self.runtime.read().clone() else {
            return vec![HostAction::NotifyPluginUi];
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            match this.service.clear_api_key(provider).await {
                Ok(()) => {
                    let mut ui = this.ui.write();
                    ui.keychain_has_key.insert(provider, false);
                    ui.feedback = Some(AiFeedback::Success(
                        pawsh_core::global_i18n()
                            .msg(AiKey::FeedbackKeyCleared)
                            .into_owned(),
                    ));
                }
                Err(err) => {
                    this.ui.write().feedback = Some(AiFeedback::Error(err.to_string()));
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    pub fn test_connection_async(self: &Arc<Self>) -> Vec<HostAction> {
        let Some(rt) = self.runtime.read().clone() else {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let (provider, unsaved_key, save_action) = {
            let mut cfg = self.config.write();
            let mut ui = self.ui.write();
            let cfg_changed = ui.inputs.flush_non_secret_config(&mut cfg);
            if cfg_changed {
                cfg.sanitize();
            }
            let save_action = cfg_changed.then(|| HostAction::SavePluginConfig {
                plugin_id: pawsh_core::PluginId::from(crate::PLUGIN_ID),
                config: cfg.to_toml(),
            });
            let pending_key = if cfg.provider.supports_api_key() {
                let raw = ui.inputs.settings_api_key.text().trim().to_string();
                if raw.is_empty() {
                    None
                } else {
                    ui.inputs.clear_secret_input();
                    Some(Zeroizing::new(raw))
                }
            } else {
                None
            };
            ui.testing_connection = true;
            ui.feedback = None;
            (cfg.provider, pending_key, save_action)
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            if let Some(key) = unsaved_key {
                match this.service.store_api_key(provider, key).await {
                    Ok(()) => {
                        this.ui.write().keychain_has_key.insert(provider, true);
                    }
                    Err(err) => {
                        let mut ui = this.ui.write();
                        ui.testing_connection = false;
                        ui.feedback = Some(AiFeedback::Error(err.to_string()));
                        drop(ui);
                        this.notify_ui();
                        return;
                    }
                }
            }
            let outcome = this.service.test_connection().await;
            {
                let mut ui = this.ui.write();
                ui.testing_connection = false;
                ui.feedback = Some(match outcome {
                    Ok(msg) => AiFeedback::Success(msg),
                    Err(err) => AiFeedback::Error(err.to_string()),
                });
            }
            this.notify_ui();
        });
        let mut actions = Vec::with_capacity(2);
        if let Some(save) = save_action {
            actions.push(save);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    pub fn add_denylist_pattern(&self) -> Vec<HostAction> {
        let pattern = self
            .ui
            .read()
            .inputs
            .settings_denylist_pattern
            .text()
            .trim()
            .to_string();
        if pattern.is_empty() {
            self.ui.write().inputs.denylist_error = Some(
                pawsh_core::global_i18n()
                    .msg(AiKey::RedactionEmptyRegex)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        if let Err(err) = validate_redaction_pattern(&pattern) {
            self.ui.write().inputs.denylist_error = Some(
                pawsh_core::global_i18n().fmt(AiKey::redaction_invalid_regex(&err.to_string())),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        let toml_cfg = {
            let mut cfg = self.config.write();
            cfg.redaction_denylist.push(pattern);
            cfg.sanitize();
            cfg.to_toml()
        };
        {
            let mut ui = self.ui.write();
            ui.inputs.settings_denylist_pattern = TextEditState::default();
            ui.inputs.denylist_error = None;
        }
        HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, toml_cfg)
    }

    pub fn remove_denylist_pattern(&self, idx: usize) -> Vec<HostAction> {
        let mut cfg = self.config.write();
        if idx < cfg.redaction_denylist.len() {
            cfg.redaction_denylist.remove(idx);
            return HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, cfg.to_toml());
        }
        Vec::new()
    }

    pub fn add_allowlist_pattern(&self) -> Vec<HostAction> {
        let pattern = self
            .ui
            .read()
            .inputs
            .settings_allowlist_pattern
            .text()
            .trim()
            .to_string();
        if pattern.is_empty() {
            self.ui.write().inputs.allowlist_error = Some(
                pawsh_core::global_i18n()
                    .msg(AiKey::RedactionEmptyRegex)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        if let Err(err) = validate_redaction_pattern(&pattern) {
            self.ui.write().inputs.allowlist_error = Some(
                pawsh_core::global_i18n().fmt(AiKey::redaction_invalid_regex(&err.to_string())),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        let toml_cfg = {
            let mut cfg = self.config.write();
            cfg.redaction_allowlist.push(pattern);
            cfg.sanitize();
            cfg.to_toml()
        };
        {
            let mut ui = self.ui.write();
            ui.inputs.settings_allowlist_pattern = TextEditState::default();
            ui.inputs.allowlist_error = None;
        }
        HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, toml_cfg)
    }

    pub fn remove_allowlist_pattern(&self, idx: usize) -> Vec<HostAction> {
        let mut cfg = self.config.write();
        if idx < cfg.redaction_allowlist.len() {
            cfg.redaction_allowlist.remove(idx);
            return HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, cfg.to_toml());
        }
        Vec::new()
    }

    pub fn submit_generate_async(self: &Arc<Self>) -> Vec<HostAction> {
        let req = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
            if ui.busy {
                return Vec::new();
            }
            let prompt = ui.inputs.prompt.text().trim().to_string();
            if prompt.is_empty() {
                ui.feedback = Some(AiFeedback::Error(
                    pawsh_core::global_i18n()
                        .msg(AiKey::ErrorEnterPrompt)
                        .into_owned(),
                ));
                return vec![HostAction::NotifyPluginUi];
            }
            let ctx = ui.active_context.clone();
            let req = CommandSynthesisRequest {
                prompt,
                selection: None,
                shell: ctx.shell,
                os: ctx.os,
                cwd: ctx.cwd,
                env_tier: ctx.env_tier,
            };
            ui.last_sent_payload = prepare_synthesis_payload(&cfg, &req).ok();
            ui.busy = true;
            ui.feedback = None;
            ui.clear_proposal_confirmations();
            req
        };
        let Some(rt) = self.runtime.read().clone() else {
            let mut ui = self.ui.write();
            ui.busy = false;
            ui.feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            let res = this.service.synthesize_command_with_redaction(req).await;
            {
                let mut ui = this.ui.write();
                ui.busy = false;
                match res {
                    Ok((prop, payload)) => {
                        ui.proposal = Some(prop);
                        ui.last_sent_payload = Some(payload);
                        ui.clear_proposal_confirmations();
                    }
                    Err(err) => {
                        ui.feedback = Some(AiFeedback::Error(err.to_string()));
                    }
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    pub fn submit_explain_failed_async(self: &Arc<Self>) -> Vec<HostAction> {
        let req = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
            if ui.busy {
                return Vec::new();
            }
            let ctx = ui.active_context.clone();
            let rec = ctx
                .session_id
                .and_then(|sid| ui.failed_commands.get(&sid).cloned());
            let Some(rec) = rec else {
                ui.feedback = Some(AiFeedback::Info(
                    pawsh_core::global_i18n()
                        .msg(AiKey::ErrorNoFailedCommand)
                        .into_owned(),
                ));
                return vec![HostAction::NotifyPluginUi];
            };
            let req = ExplainFailedRequest {
                command: rec.command,
                exit_code: rec.exit_code,
                output_tail: rec.output_tail,
                env_tier: ctx.env_tier,
                shell: ctx.shell,
                os: ctx.os,
                cwd: rec.cwd.or(ctx.cwd),
            };
            ui.last_sent_payload = prepare_explain_failed_payload(&cfg, &req)
                .ok()
                .map(|(payload, _)| payload);
            ui.busy = true;
            ui.feedback = None;
            ui.clear_proposal_confirmations();
            req
        };

        let Some(rt) = self.runtime.read().clone() else {
            let mut ui = self.ui.write();
            ui.busy = false;
            ui.feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            let res = this
                .service
                .explain_failed_command_with_redaction(req)
                .await;
            {
                let mut ui = this.ui.write();
                ui.busy = false;
                match res {
                    Ok((diag, payload)) => {
                        ui.diagnosis = Some(diag);
                        ui.last_sent_payload = Some(payload);
                        ui.clear_proposal_confirmations();
                    }
                    Err(err) => {
                        ui.feedback = Some(AiFeedback::Error(err.to_string()));
                    }
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    pub fn submit_summarize_async(self: &Arc<Self>) -> Vec<HostAction> {
        let (text, env_tier) = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
            if ui.busy {
                return Vec::new();
            }
            let manual = ui.inputs.output_text.text().trim().to_string();
            let source = Zeroizing::new(if !manual.is_empty() {
                manual
            } else if let Some(sid) = ui.active_context.session_id {
                ui.recent_output_for(sid)
            } else {
                String::new()
            });
            if source.trim().is_empty() {
                ui.feedback = Some(AiFeedback::Info(
                    pawsh_core::global_i18n()
                        .msg(AiKey::ErrorNoOutputToSummarize)
                        .into_owned(),
                ));
                return vec![HostAction::NotifyPluginUi];
            }
            let hint = format!("Environment: {}", ui.active_context.env_tier.label());
            ui.last_sent_payload = prepare_summarize_payload(&cfg, &source, Some(&hint)).ok();
            ui.busy = true;
            ui.feedback = None;
            (source, ui.active_context.env_tier)
        };

        let Some(rt) = self.runtime.read().clone() else {
            let mut ui = self.ui.write();
            ui.busy = false;
            ui.feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let this = Arc::clone(self);
        rt.spawn(async move {
            let hint = format!("Environment: {}", env_tier.label());
            let res = this
                .service
                .summarize_output_with_redaction(&text, Some(&hint))
                .await;
            {
                let mut ui = this.ui.write();
                ui.busy = false;
                match res {
                    Ok((sum, payload)) => {
                        ui.summary = Some(sum);
                        ui.last_sent_payload = Some(payload);
                    }
                    Err(err) => ui.feedback = Some(AiFeedback::Error(err.to_string())),
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    /// Applies an explicit user command intent through [`evaluate_command_action`].
    pub fn execute_user_intent(&self, intent: UserCommandIntent) -> Vec<HostAction> {
        let mut ui = self.ui.write();
        let Some(proposal) = ui.active_proposal().cloned() else {
            return Vec::new();
        };
        let sid = ui.active_context.session_id;
        let pane_id = ui.active_context.pane_id;
        match evaluate_command_action(&proposal, intent) {
            Ok(prepared) => {
                let is_terminal_write = matches!(
                    prepared,
                    PreparedCommandAction::InsertBytes(_) | PreparedCommandAction::ExecuteBytes(_)
                );
                let feedback_key = match &prepared {
                    PreparedCommandAction::InsertBytes(_) => AiKey::FeedbackInserted,
                    PreparedCommandAction::CopyText(_) => AiKey::FeedbackCopied,
                    PreparedCommandAction::ExecuteBytes(_) => AiKey::FeedbackExecuted,
                };
                let Some(host_action) = prepared.into_host_action(sid) else {
                    ui.run_confirmation_armed = false;
                    ui.feedback = Some(AiFeedback::Error(
                        pawsh_core::global_i18n()
                            .msg(AiKey::FeedbackNoActiveSession)
                            .into_owned(),
                    ));
                    return vec![HostAction::NotifyPluginUi];
                };
                let mut actions = vec![host_action];
                if is_terminal_write {
                    // Return keyboard focus immediately to the active terminal pane so the user
                    // can edit the filled command or press Enter right away.
                    ui.inputs.focused = None;
                    if let Some(pid) = pane_id {
                        actions.push(HostAction::FocusPane(pid));
                    }
                }
                ui.run_confirmation_armed = false;
                ui.feedback = Some(AiFeedback::Success(
                    pawsh_core::global_i18n().msg(feedback_key).into_owned(),
                ));
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            Err(violation) => {
                ui.feedback = Some(AiFeedback::Error(violation.to_string()));
                vec![HostAction::NotifyPluginUi]
            }
        }
    }
}

/// Lightweight bounded output observer recording recent completed lines per session ONLY when
/// `pawsh.ai` is enabled, giving one-click "Explain & Fix" and "Summarize Output" immediate context.
pub struct AiOutputObserver {
    coordinator: Arc<AiCoordinator>,
}

impl AiOutputObserver {
    pub fn new(coordinator: Arc<AiCoordinator>) -> Self {
        Self { coordinator }
    }
}

impl TerminalOutputObserver for AiOutputObserver {
    fn interest(&self) -> ObserverInterest {
        if self.coordinator.wants_output_capture() {
            ObserverInterest::LINE
        } else {
            ObserverInterest::EMPTY
        }
    }

    fn on_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        if !self.coordinator.wants_output_capture() {
            return Vec::new();
        }
        self.coordinator
            .ui
            .write()
            .record_output_line(event.session_id, &event.text);
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::AiCredentialVault;
    use pawsh_core::RedactionCategory;
    use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};

    fn make_coordinator() -> Arc<AiCoordinator> {
        let active = Arc::new(RwLock::new(true));
        let config = Arc::new(RwLock::new(AiConfig::default()));
        let store = Arc::new(InMemoryCredentialStore::new());
        let service = Arc::new(AiAssistantService::new(
            Arc::clone(&active),
            Arc::clone(&config),
            AiCredentialVault::with_store(store as Arc<dyn CredentialStore>),
        ));
        Arc::new(AiCoordinator::new(service, active, config))
    }

    #[test]
    fn outbound_preview_redacts_live_across_all_three_modes_and_respects_lists() {
        let coord = make_coordinator();
        let sid = SessionId::new();

        {
            let mut ui = coord.ui.write();
            ui.active_context.session_id = Some(sid);
            ui.mode = AiOverlayMode::GenerateCommand;
            ui.inputs.prompt = TextEditState::new(
                "connect with password=TopSecret123 and AKIAIOSFODNN7EXAMPLE".to_string(),
            );
        }

        let cfg = coord.config.read().clone();
        let gen_preview = coord
            .ui
            .read()
            .preview_outbound_payload(&cfg)
            .expect("generate preview");
        assert_eq!(gen_preview.redacted_count, 2);
        assert!(!gen_preview.user_prompt.contains("TopSecret123"));
        assert!(!gen_preview.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));

        // Explain & Fix mode preview scrubs failed command + output tail
        {
            let mut ui = coord.ui.write();
            ui.mode = AiOverlayMode::ExplainFailed;
            ui.failed_commands.insert(
                sid,
                FailedCommandRecord {
                    session_id: sid,
                    block_id: 1,
                    command: "curl -H 'Authorization: Bearer tok_live_987654' https://api.test"
                        .to_string(),
                    exit_code: 22,
                    cwd: Some("/srv/app".to_string()),
                    output_tail: "postgres://u:DbPass99@db.local:5432/app".to_string(),
                },
            );
        }
        let explain_preview = coord
            .ui
            .read()
            .preview_outbound_payload(&cfg)
            .expect("explain preview");
        assert_eq!(explain_preview.redacted_count, 2);
        assert!(!explain_preview.user_prompt.contains("tok_live_987654"));
        assert!(!explain_preview.user_prompt.contains("DbPass99"));

        // Summarize mode uses recent output tail when manual input is blank
        {
            let mut ui = coord.ui.write();
            ui.mode = AiOverlayMode::SummarizeOutput;
            ui.record_output_line(sid, "token=ghp_1234567890abcdefghij1234567890");
            ui.record_output_line(sid, "CORP_SECRET_424242");
        }
        let redacted_tail = coord.ui.read().recent_output_redacted(sid, &cfg);
        assert_eq!(redacted_tail.redacted_count, 1);
        assert!(!redacted_tail.text.contains("ghp_1234567890"));

        // Adding a valid denylist regex via coordinator immediately updates preview & persists config
        coord.ui.write().inputs.settings_denylist_pattern =
            TextEditState::new(r"CORP_SECRET_[0-9]+".to_string());
        let actions = coord.add_denylist_pattern();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(coord.ui.read().inputs.denylist_error.is_none());

        let updated_cfg = coord.config.read().clone();
        let sum_preview = coord
            .ui
            .read()
            .preview_outbound_payload(&updated_cfg)
            .expect("summarize preview");
        assert_eq!(sum_preview.redacted_count, 2);
        assert!(!sum_preview.user_prompt.contains("CORP_SECRET_424242"));
        assert_eq!(
            sum_preview.categories.get(&RedactionCategory::Custom),
            Some(&1)
        );
    }

    #[test]
    fn settings_redaction_pattern_validation_rejects_invalid_regex_without_panicking() {
        let coord = make_coordinator();

        // Invalid denylist regex surfaces inline error and does not mutate config
        coord.ui.write().inputs.settings_denylist_pattern =
            TextEditState::new("[unclosed".to_string());
        let actions = coord.add_denylist_pattern();
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(coord.ui.read().inputs.denylist_error.is_some());
        assert_eq!(coord.config.read().redaction_denylist, Vec::<String>::new());

        // Invalid allowlist regex surfaces inline error and does not mutate config
        coord.ui.write().inputs.settings_allowlist_pattern =
            TextEditState::new("(unclosed".to_string());
        let actions = coord.add_allowlist_pattern();
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(coord.ui.read().inputs.allowlist_error.is_some());
        assert_eq!(
            coord.config.read().redaction_allowlist,
            Vec::<String>::new()
        );

        // Valid allowlist regex saves and can be removed cleanly
        coord.ui.write().inputs.settings_allowlist_pattern =
            TextEditState::new("AKIAIOSFODNN7EXAMPLE".to_string());
        let add_actions = coord.add_allowlist_pattern();
        assert!(
            add_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(coord.ui.read().inputs.allowlist_error.is_none());
        assert_eq!(
            coord.config.read().redaction_allowlist,
            vec!["AKIAIOSFODNN7EXAMPLE"]
        );

        let rm_actions = coord.remove_allowlist_pattern(0);
        assert!(
            rm_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(
            coord.config.read().redaction_allowlist,
            Vec::<String>::new()
        );
    }

    #[test]
    fn overlay_snapshot_reports_redaction_count_and_bilingual_labels() {
        use crate::overlay::AiOverlaySnapshot;
        use pawsh_core::{I18nRegistry, Locale};

        let coord = make_coordinator();
        {
            let mut ui = coord.ui.write();
            ui.mode = AiOverlayMode::GenerateCommand;
            ui.inputs.prompt = TextEditState::new(
                "run with AKIAIOSFODNN7EXAMPLE password=s3cr3t xoxb-111111111111-abcdefghij"
                    .to_string(),
            );
            ui.preview_payload_open = true;
        }

        let cfg = coord.config.read().clone();
        let snap = AiOverlaySnapshot::capture(&cfg, &coord.ui.read());
        assert!(snap.preview_payload_open);
        let preview = snap.outbound_preview.expect("outbound preview populated");
        assert_eq!(preview.redacted_count, 3);
        assert!(!preview.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!preview.user_prompt.contains("s3cr3t"));
        assert!(!preview.user_prompt.contains("xoxb-111111111111"));

        let i18n = I18nRegistry::new();
        i18n.register_bundles(
            &pawsh_core::PluginId::from(crate::PLUGIN_ID),
            crate::i18n::BUNDLES,
        );
        assert_eq!(
            i18n.fmt(AiKey::redacted_count_many(preview.redacted_count)),
            "3 secrets redacted"
        );
        assert_eq!(
            i18n.msg(AiKey::PayloadPreviewTitle),
            "Preview what will be sent"
        );
        i18n.set_locale(Locale::ZhCn);
        assert_eq!(
            i18n.fmt(AiKey::redacted_count_many(preview.redacted_count)),
            "已脱敏 3 处敏感信息"
        );
        assert_eq!(i18n.msg(AiKey::PayloadPreviewTitle), "预览即将发送的内容");
    }
}
