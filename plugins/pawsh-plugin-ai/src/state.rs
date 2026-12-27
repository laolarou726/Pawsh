//! Synchronized domain/UI state, per-session failed OSC 133 command tracking, bounded output
//! tail capture, and zero-polling async Tokio wakeup coordinator for `pawsh.ai`.

use crate::chat::{CachedChatVaultKey, ChatScopeKind, ChatStore, preview_chat_outbound_payload};
use crate::config::{
    AiConfig, AiProviderKind, EnvironmentTier, MAX_MAX_TOKENS, MIN_MAX_TOKENS, ShellKind, TargetOs,
};
use crate::context_chips::{
    CommandBlockRecord, ContextChipKind, ContextChipSelection, GitStatusState,
};
use crate::i18n::AiKey;
use crate::models::ModelInfo;
use crate::pricing::{
    ModelPricing, SessionUsageTracker, format_price_input_error, lookup_table_pricing,
    parse_price_input,
};
use crate::providers::{AiError, FailedCommandDiagnosis, OutputSummary, is_loopback_host};
use crate::safety::{
    AiCommandProposal, PreparedCommandAction, UserCommandIntent, evaluate_command_action,
};
use crate::service::{
    AiAssistantService, CommandSynthesisRequest, ExplainFailedRequest, RedactedAiPayload,
    prepare_explain_failed_payload, prepare_summarize_payload, prepare_synthesis_payload,
};
use crate::streaming::{
    AiStreamPhase, AiStreamViewState, StreamCancelToken, StreamDelta, StreamEvent, StreamUsage,
    StreamingHandle,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{PaneId, RedactionResult, SessionId, validate_redaction_pattern};
use pawsh_plugin_api::{
    AsyncRuntimeService, HostAction, LocalVaultKeyProvider, ObserverInterest, ServiceRegistry,
    SettingsSnapshotProvider, TerminalLineEvent, TerminalOutputObserver,
    TerminalOutputObserverRegistry, TerminalSessionInspector,
};
use pawsh_ui::TextEditState;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use zeroize::Zeroizing;

/// Minimum interval between coalesced GPUI redraw notifications during fast token streams (~30 FPS).
const STREAM_NOTIFY_COALESCE_INTERVAL: Duration = Duration::from_millis(33);

/// Default logical width of the right-docked AI Assistant drawer.
pub const DEFAULT_AI_DRAWER_WIDTH_PX: f32 = 380.0;

/// Maximum completed output lines retained per session for "Explain & Fix" & "Summarize Output".
const MAX_OUTPUT_TAIL_LINES: usize = 80;

/// Maximum recent failed OSC 133 command blocks retained per session for the "Recent errors" chip.
pub const MAX_RECENT_FAILED_COMMANDS: usize = 5;

/// Active workflow tab inside the AI Assistant overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AiOverlayMode {
    #[default]
    GenerateCommand,
    ExplainFailed,
    SummarizeOutput,
    Chat,
}

/// Focused text/secret input inside the AI Assistant overlay or Preferences tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiInputFocus {
    Prompt,
    OutputText,
    ChatInput,
    ChatRename,
    SettingsModel,
    SettingsBaseUrl,
    SettingsMaxTokens,
    SettingsApiKey,
    SettingsRedactionDenylist,
    SettingsRedactionAllowlist,
    SettingsPriceModel,
    SettingsPriceInput,
    SettingsPriceOutput,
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

    #[inline]
    pub const fn is_price_editor(self) -> bool {
        matches!(
            self,
            Self::SettingsPriceModel | Self::SettingsPriceInput | Self::SettingsPriceOutput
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
    pub is_local: bool,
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
            is_local: true,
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
    FetchModels,
    SelectModel(String),
    DismissModelFetchError,
    SetMaxTokensPreset(u32),
    SetTemperature(f32),
    StepTemperature(f32),
    StepMaxRetries(i32),
    SaveModelPrice,
    EditModelPrice(String),
    DeleteModelPrice(String),
    ResetModelPrices,
    ResetSessionUsage,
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
    StopStreaming,
    ToggleReasoningExpanded,
    ToggleElevatedConfirmed,
    ArmRunConfirmation,
    CancelRunConfirmation,
    ExecuteIntent(UserCommandIntent),
    DismissFeedback,
    // Multi-turn chat, conversation CRUD, context chips, and Markdown code blocks
    SetChatScope(ChatScopeKind),
    SelectConversation(String),
    NewConversation,
    StartRenameConversation,
    ConfirmRenameConversation,
    CancelRenameConversation,
    ArmDeleteConversation(String),
    CancelDeleteConversation,
    ConfirmDeleteConversation(String),
    ReloadChatHistory,
    ToggleContextChip(ContextChipKind),
    RefreshContextChips,
    SubmitChat,
    ToggleChatMessageReasoning(String),
    InsertChatCodeBlock(String),
    CopyChatCodeBlock(String),
}

/// Editable text inputs for AI Assistant modal and Preferences tab.
#[derive(Clone, Default)]
pub struct AiInputs {
    pub focused: Option<AiInputFocus>,
    pub prompt: TextEditState,
    pub output_text: TextEditState,
    pub chat_input: TextEditState,
    pub chat_rename: TextEditState,
    pub settings_model: TextEditState,
    pub settings_base_url: TextEditState,
    pub settings_max_tokens: TextEditState,
    pub settings_api_key: TextEditState,
    pub settings_denylist_pattern: TextEditState,
    pub settings_allowlist_pattern: TextEditState,
    pub settings_price_model: TextEditState,
    pub settings_price_input: TextEditState,
    pub settings_price_output: TextEditState,
    pub denylist_error: Option<String>,
    pub allowlist_error: Option<String>,
    pub price_error: Option<String>,
    pub reveal_api_key: bool,
}

impl AiInputs {
    pub fn sync_from_config(&mut self, cfg: &AiConfig) {
        let profile = cfg.active_profile();
        self.settings_model = TextEditState::new(profile.model);
        self.settings_base_url = TextEditState::new(profile.base_url);
        self.settings_max_tokens = TextEditState::new(profile.max_tokens.to_string());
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

    pub fn clear_price_inputs(&mut self) {
        self.settings_price_model = TextEditState::default();
        self.settings_price_input = TextEditState::default();
        self.settings_price_output = TextEditState::default();
        self.price_error = None;
    }

    pub fn clear_error_for(&mut self, focus: AiInputFocus) {
        match focus {
            AiInputFocus::SettingsRedactionDenylist => self.denylist_error = None,
            AiInputFocus::SettingsRedactionAllowlist => self.allowlist_error = None,
            AiInputFocus::SettingsPriceModel
            | AiInputFocus::SettingsPriceInput
            | AiInputFocus::SettingsPriceOutput => self.price_error = None,
            _ => {}
        }
    }

    pub fn field(&self, focus: AiInputFocus) -> &TextEditState {
        match focus {
            AiInputFocus::Prompt => &self.prompt,
            AiInputFocus::OutputText => &self.output_text,
            AiInputFocus::ChatInput => &self.chat_input,
            AiInputFocus::ChatRename => &self.chat_rename,
            AiInputFocus::SettingsModel => &self.settings_model,
            AiInputFocus::SettingsBaseUrl => &self.settings_base_url,
            AiInputFocus::SettingsMaxTokens => &self.settings_max_tokens,
            AiInputFocus::SettingsApiKey => &self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &self.settings_allowlist_pattern,
            AiInputFocus::SettingsPriceModel => &self.settings_price_model,
            AiInputFocus::SettingsPriceInput => &self.settings_price_input,
            AiInputFocus::SettingsPriceOutput => &self.settings_price_output,
        }
    }

    pub fn field_mut(&mut self, focus: AiInputFocus) -> &mut TextEditState {
        match focus {
            AiInputFocus::Prompt => &mut self.prompt,
            AiInputFocus::OutputText => &mut self.output_text,
            AiInputFocus::ChatInput => &mut self.chat_input,
            AiInputFocus::ChatRename => &mut self.chat_rename,
            AiInputFocus::SettingsModel => &mut self.settings_model,
            AiInputFocus::SettingsBaseUrl => &mut self.settings_base_url,
            AiInputFocus::SettingsMaxTokens => &mut self.settings_max_tokens,
            AiInputFocus::SettingsApiKey => &mut self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &mut self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &mut self.settings_allowlist_pattern,
            AiInputFocus::SettingsPriceModel => &mut self.settings_price_model,
            AiInputFocus::SettingsPriceInput => &mut self.settings_price_input,
            AiInputFocus::SettingsPriceOutput => &mut self.settings_price_output,
        }
    }

    /// Commits non-secret model, URL & limit fields back into `cfg`. NEVER touches API keys.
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
        if let Ok(parsed) = self.settings_max_tokens.text().trim().parse::<u32>() {
            let clamped = parsed.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS);
            if profile.max_tokens != clamped {
                profile.max_tokens = clamped;
                changed = true;
            }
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
    pub fetching_models: bool,
    pub active_model_fetch_id: u64,
    pub fetched_models: HashMap<AiProviderKind, Vec<ModelInfo>>,
    pub model_fetch_error: Option<String>,
    pub active_request_id: u64,
    pub stream: AiStreamViewState,
    pub session_usage: SessionUsageTracker,
    pub inputs: AiInputs,
    pub keychain_has_key: HashMap<AiProviderKind, bool>,
    pub vault_backend_name: String,
    pub session_cwds: HashMap<SessionId, String>,
    pub session_output_tails: HashMap<SessionId, VecDeque<Zeroizing<String>>>,
    pub failed_commands: HashMap<SessionId, FailedCommandRecord>,
    pub last_command_blocks: HashMap<SessionId, CommandBlockRecord>,
    pub recent_failed_commands: HashMap<SessionId, VecDeque<FailedCommandRecord>>,
    pub active_selection: Option<String>,
    pub git_status: GitStatusState,
    pub context_chips: ContextChipSelection,
    pub chat: ChatStore,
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
            fetching_models: false,
            active_model_fetch_id: 0,
            fetched_models: HashMap::new(),
            model_fetch_error: None,
            active_request_id: 0,
            stream: AiStreamViewState::default(),
            session_usage: SessionUsageTracker::default(),
            inputs: AiInputs::default(),
            keychain_has_key: HashMap::new(),
            vault_backend_name: String::new(),
            session_cwds: HashMap::new(),
            session_output_tails: HashMap::new(),
            failed_commands: HashMap::new(),
            last_command_blocks: HashMap::new(),
            recent_failed_commands: HashMap::new(),
            active_selection: None,
            git_status: GitStatusState::Idle,
            context_chips: ContextChipSelection::default(),
            chat: ChatStore::default(),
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
            AiOverlayMode::Chat => preview_chat_outbound_payload(cfg, self),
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
            AiOverlayMode::SummarizeOutput | AiOverlayMode::Chat => None,
        }
    }

    pub fn record_recent_failed_command(&mut self, record: FailedCommandRecord) {
        let queue = self
            .recent_failed_commands
            .entry(record.session_id)
            .or_default();
        while queue.len() >= MAX_RECENT_FAILED_COMMANDS {
            queue.pop_front();
        }
        queue.push_back(record);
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
    pub config_root: RwLock<PathBuf>,
    pub ui: RwLock<AiUiState>,
    pub service: Arc<AiAssistantService>,
    pub runtime: RwLock<Option<tokio::runtime::Handle>>,
    pub output_observers: RwLock<Option<Arc<TerminalOutputObserverRegistry>>>,
    pub vault_key_provider: RwLock<Option<Arc<dyn LocalVaultKeyProvider>>>,
    pub session_inspector: RwLock<Option<Arc<dyn TerminalSessionInspector>>>,
    pub result_notify: Arc<Notify>,
    pub pending_actions: Mutex<Vec<PendingAiAction>>,
    pub(crate) active_stream: Mutex<Option<StreamingHandle>>,
    active_model_fetch: Mutex<Option<StreamingHandle>>,
    pub(crate) git_status_abort: Mutex<Option<AbortHandle>>,
    pub(crate) git_status_seq: AtomicU64,
    pub(crate) chat_vault_key_cache: Mutex<Option<CachedChatVaultKey>>,
    next_request_id: AtomicU64,
    pub(crate) pending_stream_flush: AtomicBool,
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
            config_root: RwLock::new(PathBuf::new()),
            ui: RwLock::new(ui),
            service,
            runtime: RwLock::new(None),
            output_observers: RwLock::new(None),
            vault_key_provider: RwLock::new(None),
            session_inspector: RwLock::new(None),
            result_notify: Arc::new(Notify::new()),
            pending_actions: Mutex::new(Vec::new()),
            active_stream: Mutex::new(None),
            active_model_fetch: Mutex::new(None),
            git_status_abort: Mutex::new(None),
            git_status_seq: AtomicU64::new(0),
            chat_vault_key_cache: Mutex::new(None),
            next_request_id: AtomicU64::new(1),
            pending_stream_flush: AtomicBool::new(false),
        }
    }

    pub fn set_config_root(&self, root: PathBuf) {
        if !root.as_os_str().is_empty() {
            *self.config_root.write() = root;
        }
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if let Some(rt) = services.get::<AsyncRuntimeService>() {
            *self.runtime.write() = Some(rt.handle().clone());
        }
        if let Some(obs) = services.get::<TerminalOutputObserverRegistry>() {
            *self.output_observers.write() = Some(obs);
        }
        if let Some(snap) = services.get::<Arc<dyn SettingsSnapshotProvider>>()
            && self.config_root.read().as_os_str().is_empty()
        {
            *self.config_root.write() = snap.config_root();
        }
        if let Some(vault) = services.get::<Arc<dyn LocalVaultKeyProvider>>() {
            *self.vault_key_provider.write() = Some(Arc::clone(vault.as_ref()));
        } else {
            *self.vault_key_provider.write() = None;
        }
        if let Some(insp) = services.get::<Arc<dyn TerminalSessionInspector>>() {
            *self.session_inspector.write() = Some(Arc::clone(insp.as_ref()));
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
        self.enqueue_ui_notify();
        self.result_notify.notify_one();
    }

    pub fn enqueue_ui_notify(&self) {
        let mut guard = self.pending_actions.lock();
        if !guard.contains(&PendingAiAction::NotifyPluginUi) {
            guard.push(PendingAiAction::NotifyPluginUi);
        }
    }

    #[inline]
    pub fn has_pending_actions(&self) -> bool {
        !self.pending_actions.lock().is_empty()
    }

    #[inline]
    pub fn has_pending_stream_flush(&self) -> bool {
        self.pending_stream_flush.load(Ordering::Acquire)
    }

    #[inline]
    pub fn take_pending_stream_flush(&self) -> bool {
        self.pending_stream_flush.swap(false, Ordering::AcqRel)
    }

    #[inline]
    pub fn has_active_stream_handle(&self) -> bool {
        self.active_stream.lock().is_some()
    }

    /// Immediately cancels and aborts any in-flight streaming HTTP request and drops its handle.
    ///
    /// When `preserve_partial` is `true` (e.g. user clicked Stop, pressed Esc, closed drawer, or
    /// switched mode), any already-streamed partial text and reasoning are preserved cleanly under
    /// [`AiStreamPhase::Stopped`]. When `false` (e.g. hot-disabling the plugin), streaming buffers
    /// are cleared completely.
    pub fn cancel_active_stream(&self, preserve_partial: bool) -> bool {
        let handle = self.active_stream.lock().take();
        let was_active = handle.is_some();
        if let Some(h) = handle {
            h.cancel();
        }
        self.pending_stream_flush.store(false, Ordering::Release);

        let next_id = self
            .next_request_id
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let mut ui = self.ui.write();
        let was_streaming = ui.busy || ui.stream.phase == AiStreamPhase::Streaming;
        ui.active_request_id = next_id;
        ui.busy = false;
        if preserve_partial {
            if ui.stream.phase == AiStreamPhase::Streaming {
                ui.stream.phase = AiStreamPhase::Stopped;
                ui.stream.is_thinking_active = false;
                ui.stream.retry_status = None;
            }
        } else {
            ui.stream = AiStreamViewState::default();
            ui.chat.streaming_conversation_id = None;
            ui.chat.streaming_dispatched = None;
        }
        was_active || was_streaming
    }

    /// Cancels any in-flight asynchronous model-list fetch (e.g. on provider switch or deactivate).
    pub fn cancel_model_fetch(&self) {
        let handle = self.active_model_fetch.lock().take();
        if let Some(h) = handle {
            h.cancel();
        }
        let next_id = self.allocate_request_id();
        let mut ui = self.ui.write();
        ui.active_model_fetch_id = next_id;
        ui.fetching_models = false;
    }

    pub(crate) fn allocate_request_id(&self) -> u64 {
        self.next_request_id
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    pub(crate) fn clear_stream_handle_if_matching(&self, request_id: u64) {
        let mut guard = self.active_stream.lock();
        if guard.as_ref().is_some_and(|h| h.request_id() == request_id) {
            let _ = guard.take();
        }
    }

    pub(crate) fn apply_stream_event(
        &self,
        request_id: u64,
        ev: StreamEvent,
        last_notify: &mut Option<Instant>,
    ) {
        let force_notify = matches!(
            ev,
            StreamEvent::Retrying(_) | StreamEvent::Done { .. } | StreamEvent::Error(_)
        );
        let applied = {
            let mut ui = self.ui.write();
            if ui.active_request_id != request_id {
                return;
            }
            match ev {
                StreamEvent::Retrying(rs) => {
                    ui.stream.retry_status = Some(rs);
                    true
                }
                StreamEvent::Delta(StreamDelta::Reasoning(r)) => {
                    ui.stream.retry_status = None;
                    ui.stream.reasoning_text.push_str(&r);
                    ui.stream.is_thinking_active = true;
                    true
                }
                StreamEvent::Delta(StreamDelta::Text(t)) => {
                    ui.stream.retry_status = None;
                    ui.stream.visible_text.push_str(&t);
                    ui.stream.is_thinking_active = false;
                    true
                }
                StreamEvent::Usage(u) => {
                    ui.stream
                        .usage
                        .get_or_insert_with(StreamUsage::default)
                        .merge_from(&u);
                    false
                }
                StreamEvent::Done { finish_reason } => {
                    ui.stream.retry_status = None;
                    ui.stream.is_thinking_active = false;
                    if finish_reason.is_some() {
                        ui.stream.finish_reason = finish_reason;
                    }
                    true
                }
                StreamEvent::Error(_) => {
                    ui.stream.retry_status = None;
                    ui.stream.is_thinking_active = false;
                    true
                }
            }
        };

        if !applied {
            return;
        }
        let due = force_notify
            || last_notify.is_none_or(|t| t.elapsed() >= STREAM_NOTIFY_COALESCE_INTERVAL);
        if due {
            *last_notify = Some(Instant::now());
            self.pending_stream_flush.store(false, Ordering::Release);
            self.notify_ui();
        } else if !self.pending_stream_flush.swap(true, Ordering::AcqRel) {
            // Wake the GPUI wakeup task on the false -> true transition so it arms the 33ms
            // trailing flush timer without enqueuing an immediate NotifyPluginUi redraw.
            self.result_notify.notify_one();
        }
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

    fn save_api_key_or_flush_for_async_op(
        &self,
    ) -> (
        AiProviderKind,
        Option<Zeroizing<String>>,
        Option<HostAction>,
    ) {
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
        (cfg.provider, pending_key, save_action)
    }

    async fn persist_pending_key(
        &self,
        provider: AiProviderKind,
        unsaved_key: Option<Zeroizing<String>>,
    ) -> Result<(), AiError> {
        if let Some(key) = unsaved_key {
            self.service.store_api_key(provider, key).await?;
            self.ui.write().keychain_has_key.insert(provider, true);
        }
        Ok(())
    }

    pub fn test_connection_async(self: &Arc<Self>) -> Vec<HostAction> {
        let Some(rt) = self.runtime.read().clone() else {
            return self.runtime_unavailable();
        };
        let (provider, unsaved_key, save_action) = self.save_api_key_or_flush_for_async_op();
        {
            let mut ui = self.ui.write();
            ui.testing_connection = true;
            ui.feedback = None;
        }
        let this = Arc::clone(self);
        rt.spawn(async move {
            let outcome = match this.persist_pending_key(provider, unsaved_key).await {
                Ok(()) => this.service.test_connection().await,
                Err(err) => Err(err),
            };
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
        save_action
            .into_iter()
            .chain(std::iter::once(HostAction::NotifyPluginUi))
            .collect()
    }

    /// Asynchronously fetches available models for the active provider without blocking the UI.
    pub fn fetch_models_async(self: &Arc<Self>) -> Vec<HostAction> {
        self.cancel_model_fetch();
        let Some(rt) = self.runtime.read().clone() else {
            self.ui.write().model_fetch_error = Some(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        };
        let fetch_id = self.allocate_request_id();
        let (provider, unsaved_key, save_action) = self.save_api_key_or_flush_for_async_op();
        {
            let mut ui = self.ui.write();
            ui.active_model_fetch_id = fetch_id;
            ui.fetching_models = true;
            ui.model_fetch_error = None;
        }
        let cancel = StreamCancelToken::new();
        let cancel_task = cancel.clone();
        let this = Arc::clone(self);
        let mut slot = self.active_model_fetch.lock();
        let join = rt.spawn(async move {
            let outcome = match this.persist_pending_key(provider, unsaved_key).await {
                Ok(()) => this.service.fetch_available_models(&cancel_task).await,
                Err(err) => Err(err),
            };
            let active = {
                let mut guard = this.active_model_fetch.lock();
                guard
                    .as_ref()
                    .is_some_and(|h| h.request_id() == fetch_id)
                    .then(|| guard.take())
                    .is_some()
            };
            if !active || matches!(outcome, Err(AiError::Cancelled)) {
                return;
            }
            {
                let mut ui = this.ui.write();
                if ui.active_model_fetch_id != fetch_id {
                    return;
                }
                ui.fetching_models = false;
                match outcome {
                    Ok(models) => {
                        let count = models.len();
                        ui.fetched_models.insert(provider, models);
                        ui.model_fetch_error = None;
                        let i18n = pawsh_core::global_i18n();
                        ui.feedback = Some(if count == 0 {
                            AiFeedback::Info(i18n.msg(AiKey::ModelsEmpty).into_owned())
                        } else {
                            AiFeedback::Success(i18n.fmt(AiKey::models_fetch_success(count)))
                        });
                    }
                    Err(err) => ui.model_fetch_error = Some(err.to_string()),
                }
            }
            this.notify_ui();
        });
        *slot = Some(StreamingHandle::new(
            fetch_id,
            cancel,
            Some(join.abort_handle()),
        ));
        drop(slot);
        save_action
            .into_iter()
            .chain(std::iter::once(HostAction::NotifyPluginUi))
            .collect()
    }

    pub fn save_model_price(&self) -> Vec<HostAction> {
        let (raw_model, raw_in, raw_out) = {
            let ui = self.ui.read();
            (
                ui.inputs.settings_price_model.text().trim().to_string(),
                ui.inputs.settings_price_input.text().trim().to_string(),
                ui.inputs.settings_price_output.text().trim().to_string(),
            )
        };
        if raw_model.is_empty() {
            self.ui.write().inputs.price_error = Some(
                pawsh_core::global_i18n()
                    .msg(AiKey::PricingEmptyModelError)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        let (input_rate, output_rate) =
            match (parse_price_input(&raw_in), parse_price_input(&raw_out)) {
                (Ok(i), Ok(o)) => (i, o),
                (Err(e), _) | (_, Err(e)) => {
                    self.ui.write().inputs.price_error = Some(format_price_input_error(&e));
                    return vec![HostAction::NotifyPluginUi];
                }
            };
        let key = raw_model.to_ascii_lowercase();
        let toml_cfg = {
            let mut cfg = self.config.write();
            cfg.model_prices
                .insert(key.clone(), ModelPricing::new(input_rate, output_rate));
            cfg.sanitize();
            cfg.to_toml()
        };
        {
            let mut ui = self.ui.write();
            ui.inputs.clear_price_inputs();
            ui.feedback = Some(AiFeedback::Success(
                pawsh_core::global_i18n().fmt(AiKey::pricing_saved_feedback(&key)),
            ));
        }
        HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, toml_cfg)
    }

    pub fn edit_model_price(&self, model: &str) -> Vec<HostAction> {
        let cfg = self.config.read();
        let pricing =
            lookup_table_pricing(model, &cfg.model_prices).unwrap_or_else(ModelPricing::free);
        drop(cfg);
        let mut ui = self.ui.write();
        ui.inputs.settings_price_model = TextEditState::new(model.to_string());
        ui.inputs.settings_price_input = TextEditState::new(pricing.input_per_million.to_string());
        ui.inputs.settings_price_output =
            TextEditState::new(pricing.output_per_million.to_string());
        ui.inputs.price_error = None;
        ui.inputs.focused = Some(AiInputFocus::SettingsPriceInput);
        vec![HostAction::NotifyPluginUi]
    }

    pub fn delete_model_price(&self, model: &str) -> Vec<HostAction> {
        let mut cfg = self.config.write();
        if cfg
            .model_prices
            .remove(&model.to_ascii_lowercase())
            .is_some()
        {
            return HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, cfg.to_toml());
        }
        Vec::new()
    }

    pub fn reset_model_prices(&self) -> Vec<HostAction> {
        let toml_cfg = {
            let mut cfg = self.config.write();
            cfg.model_prices.clear();
            cfg.to_toml()
        };
        {
            let mut ui = self.ui.write();
            ui.inputs.clear_price_inputs();
            ui.feedback = Some(AiFeedback::Info(
                pawsh_core::global_i18n()
                    .msg(AiKey::PricingResetFeedback)
                    .into_owned(),
            ));
        }
        HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, toml_cfg)
    }

    fn runtime_unavailable(&self) -> Vec<HostAction> {
        let mut ui = self.ui.write();
        ui.busy = false;
        ui.stream.phase = AiStreamPhase::Idle;
        ui.feedback = Some(AiFeedback::Error(
            pawsh_core::global_i18n()
                .msg(AiKey::ErrorRuntimeUnavailable)
                .into_owned(),
        ));
        vec![HostAction::NotifyPluginUi]
    }

    fn finalize_stream_result<T>(
        &self,
        request_id: u64,
        dispatched: (AiProviderKind, &str),
        res: Result<
            (
                Option<T>,
                crate::streaming::StreamCompletion,
                RedactedAiPayload,
            ),
            AiError,
        >,
        apply_output: impl FnOnce(&mut AiUiState, Option<T>),
    ) {
        self.clear_stream_handle_if_matching(request_id);
        let model_prices = self.config.read().model_prices.clone();
        {
            let mut ui = self.ui.write();
            if ui.active_request_id != request_id {
                return;
            }
            ui.busy = false;
            ui.stream.is_thinking_active = false;
            ui.stream.retry_status = None;
            match res {
                Ok((val_opt, completion, payload)) => {
                    if let Some(u) = completion.usage.as_ref()
                        && !u.is_empty()
                    {
                        let _ =
                            ui.session_usage
                                .record(dispatched.0, dispatched.1, u, &model_prices);
                    }
                    ui.last_sent_payload = Some(payload);
                    ui.stream.visible_text = completion.text;
                    ui.stream.reasoning_text = completion.reasoning;
                    ui.stream.usage = completion.usage;
                    ui.stream.finish_reason = completion.finish_reason;
                    if completion.cancelled {
                        ui.stream.phase = AiStreamPhase::Stopped;
                    } else {
                        ui.stream.phase = AiStreamPhase::Completed;
                        apply_output(&mut ui, val_opt);
                    }
                }
                Err(err) => {
                    ui.stream.phase = if !ui.stream.visible_text.is_empty()
                        || !ui.stream.reasoning_text.is_empty()
                    {
                        AiStreamPhase::Stopped
                    } else {
                        AiStreamPhase::Idle
                    };
                    ui.feedback = Some(AiFeedback::Error(err.to_string()));
                }
            }
        }
        self.pending_stream_flush.store(false, Ordering::Release);
        self.notify_ui();
    }

    fn add_redaction_pattern(&self, is_denylist: bool) -> Vec<HostAction> {
        let pattern = {
            let ui = self.ui.read();
            let field = if is_denylist {
                &ui.inputs.settings_denylist_pattern
            } else {
                &ui.inputs.settings_allowlist_pattern
            };
            field.text().trim().to_string()
        };
        let set_err = |msg: String| {
            let mut ui = self.ui.write();
            if is_denylist {
                ui.inputs.denylist_error = Some(msg);
            } else {
                ui.inputs.allowlist_error = Some(msg);
            }
        };
        if pattern.is_empty() {
            set_err(
                pawsh_core::global_i18n()
                    .msg(AiKey::RedactionEmptyRegex)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        if let Err(err) = validate_redaction_pattern(&pattern) {
            set_err(
                pawsh_core::global_i18n().fmt(AiKey::redaction_invalid_regex(&err.to_string())),
            );
            return vec![HostAction::NotifyPluginUi];
        }
        let toml_cfg = {
            let mut cfg = self.config.write();
            if is_denylist {
                cfg.redaction_denylist.push(pattern);
            } else {
                cfg.redaction_allowlist.push(pattern);
            }
            cfg.sanitize();
            cfg.to_toml()
        };
        {
            let mut ui = self.ui.write();
            if is_denylist {
                ui.inputs.settings_denylist_pattern = TextEditState::default();
                ui.inputs.denylist_error = None;
            } else {
                ui.inputs.settings_allowlist_pattern = TextEditState::default();
                ui.inputs.allowlist_error = None;
            }
        }
        HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, toml_cfg)
    }

    pub fn add_denylist_pattern(&self) -> Vec<HostAction> {
        self.add_redaction_pattern(true)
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
        self.add_redaction_pattern(false)
    }

    pub fn remove_allowlist_pattern(&self, idx: usize) -> Vec<HostAction> {
        let mut cfg = self.config.write();
        if idx < cfg.redaction_allowlist.len() {
            cfg.redaction_allowlist.remove(idx);
            return HostAction::save_plugin_config_and_notify(crate::PLUGIN_ID, cfg.to_toml());
        }
        Vec::new()
    }

    fn spawn_stream_task<F, Fut>(self: &Arc<Self>, request_id: u64, task: F) -> Vec<HostAction>
    where
        F: FnOnce(Arc<Self>, StreamCancelToken) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let Some(rt) = self.runtime.read().clone() else {
            return self.runtime_unavailable();
        };
        let cancel = StreamCancelToken::new();
        let fut = task(Arc::clone(self), cancel.clone());
        let mut handle_slot = self.active_stream.lock();
        let join = rt.spawn(fut);
        *handle_slot = Some(StreamingHandle::new(
            request_id,
            cancel,
            Some(join.abort_handle()),
        ));
        drop(handle_slot);
        vec![HostAction::NotifyPluginUi]
    }

    pub fn submit_generate_async(self: &Arc<Self>) -> Vec<HostAction> {
        let _ = self.cancel_active_stream(false);
        let request_id = self.allocate_request_id();
        let (req, provider, model) = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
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
            ui.active_request_id = request_id;
            ui.busy = true;
            ui.proposal = None;
            ui.stream.reset_for_stream(AiOverlayMode::GenerateCommand);
            ui.feedback = None;
            ui.clear_proposal_confirmations();
            (req, cfg.provider, cfg.active_profile().model)
        };
        self.spawn_stream_task(request_id, move |this, cancel| async move {
            let mut last_notify: Option<Instant> = None;
            let res = this
                .service
                .synthesize_command_streaming(req, &cancel, |ev| {
                    this.apply_stream_event(request_id, ev, &mut last_notify);
                })
                .await;
            this.finalize_stream_result(request_id, (provider, &model), res, |ui, prop_opt| {
                ui.proposal = prop_opt;
                ui.clear_proposal_confirmations();
            });
        })
    }

    pub fn submit_explain_failed_async(self: &Arc<Self>) -> Vec<HostAction> {
        let _ = self.cancel_active_stream(false);
        let request_id = self.allocate_request_id();
        let (req, provider, model) = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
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
            ui.active_request_id = request_id;
            ui.busy = true;
            ui.diagnosis = None;
            ui.stream.reset_for_stream(AiOverlayMode::ExplainFailed);
            ui.feedback = None;
            ui.clear_proposal_confirmations();
            (req, cfg.provider, cfg.active_profile().model)
        };
        self.spawn_stream_task(request_id, move |this, cancel| async move {
            let mut last_notify: Option<Instant> = None;
            let res = this
                .service
                .explain_failed_command_streaming(req, &cancel, |ev| {
                    this.apply_stream_event(request_id, ev, &mut last_notify);
                })
                .await;
            this.finalize_stream_result(request_id, (provider, &model), res, |ui, diag_opt| {
                ui.diagnosis = diag_opt;
                ui.clear_proposal_confirmations();
            });
        })
    }

    pub fn submit_summarize_async(self: &Arc<Self>) -> Vec<HostAction> {
        let _ = self.cancel_active_stream(false);
        let request_id = self.allocate_request_id();
        let (text, env_tier, provider, model) = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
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
            ui.active_request_id = request_id;
            ui.busy = true;
            ui.summary = None;
            ui.stream.reset_for_stream(AiOverlayMode::SummarizeOutput);
            ui.feedback = None;
            (
                source,
                ui.active_context.env_tier,
                cfg.provider,
                cfg.active_profile().model,
            )
        };
        self.spawn_stream_task(request_id, move |this, cancel| async move {
            let hint = format!("Environment: {}", env_tier.label());
            let mut last_notify: Option<Instant> = None;
            let res = this
                .service
                .summarize_output_streaming(&text, Some(&hint), &cancel, |ev| {
                    this.apply_stream_event(request_id, ev, &mut last_notify);
                })
                .await;
            this.finalize_stream_result(request_id, (provider, &model), res, |ui, sum_opt| {
                ui.summary = sum_opt;
            });
        })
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
