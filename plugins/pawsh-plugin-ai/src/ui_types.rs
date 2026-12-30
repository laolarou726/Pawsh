//! UI workflow enums, focus targets, message protocol, and zeroizing text/secret input state
//! shared across `pawsh.ai` overlay, Agent Mode, Chat, and Preferences views.

use crate::chat::ChatScopeKind;
use crate::config::{
    AiConfig, AiProviderKind, EnvironmentTier, MAX_MAX_TOKENS, MIN_MAX_TOKENS, ShellKind, TargetOs,
};
use crate::context_chips::ContextChipKind;
use crate::mcp::{McpToolPolicy, McpTransportKind};
use crate::safety::UserCommandIntent;
use pawsh_core::{PaneId, SessionId};
use pawsh_ui::TextEditState;

/// Active workflow tab inside the AI Assistant overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AiOverlayMode {
    #[default]
    GenerateCommand,
    ExplainFailed,
    SummarizeOutput,
    Chat,
    Agent,
}

/// Focused text/secret input inside the AI Assistant overlay or Preferences tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiInputFocus {
    Prompt,
    OutputText,
    ChatInput,
    ChatRename,
    AgentGoal,
    AgentTypedConfirm,
    SettingsModel,
    SettingsBaseUrl,
    SettingsMaxTokens,
    SettingsApiKey,
    SettingsRedactionDenylist,
    SettingsRedactionAllowlist,
    SettingsPriceModel,
    SettingsPriceInput,
    SettingsPriceOutput,
    McpServerName,
    McpServerCommand,
    McpServerArgs,
    McpServerEnv,
    McpServerUrl,
    McpServerAuthHeader,
    McpServerAuthToken,
}

impl AiInputFocus {
    #[inline]
    pub const fn is_secret(self) -> bool {
        matches!(self, Self::SettingsApiKey | Self::McpServerAuthToken)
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

    #[inline]
    pub const fn is_mcp_editor(self) -> bool {
        matches!(
            self,
            Self::McpServerName
                | Self::McpServerCommand
                | Self::McpServerArgs
                | Self::McpServerEnv
                | Self::McpServerUrl
                | Self::McpServerAuthHeader
                | Self::McpServerAuthToken
        )
    }

    /// Returns the Preferences sub-section slug owning this input when it lives inside the
    /// AI Assistant settings tab, or `None` for overlay/drawer inputs.
    #[inline]
    pub const fn settings_sub_section(self) -> Option<&'static str> {
        match self {
            Self::SettingsModel | Self::SettingsBaseUrl | Self::SettingsApiKey => {
                Some(crate::settings_tab::SUB_PROVIDER)
            }
            Self::SettingsMaxTokens
            | Self::SettingsPriceModel
            | Self::SettingsPriceInput
            | Self::SettingsPriceOutput => Some(crate::settings_tab::SUB_LIMITS_PRICING),
            Self::SettingsRedactionDenylist | Self::SettingsRedactionAllowlist => {
                Some(crate::settings_tab::SUB_SAFETY)
            }
            Self::McpServerName
            | Self::McpServerCommand
            | Self::McpServerArgs
            | Self::McpServerEnv
            | Self::McpServerUrl
            | Self::McpServerAuthHeader
            | Self::McpServerAuthToken => Some(crate::settings_tab::SUB_AGENT_MCP),
            Self::Prompt
            | Self::OutputText
            | Self::ChatInput
            | Self::ChatRename
            | Self::AgentGoal
            | Self::AgentTypedConfirm => None,
        }
    }

    #[inline]
    pub const fn is_settings_field(self) -> bool {
        self.settings_sub_section().is_some()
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
    SetInputText {
        focus: AiInputFocus,
        text: String,
    },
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
    SubmitGenerate,
    SubmitExplainFailed,
    SubmitSummarize,
    RunSuggestedPrompt {
        mode: AiOverlayMode,
        prompt: String,
        attach_chip: Option<ContextChipKind>,
    },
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
    // Approval-gated Agent Mode, Audit Log, and MCP Server Preferences
    StepMaxAgentSteps(i32),
    StepMaxAgentTimeout(i32),
    SetMaxAgentTimeout(u64),
    StartAgentRun,
    ApproveAgentStep,
    RejectAgentStep,
    StopAgentRun,
    ResetAgentRun,
    ToggleAgentElevatedConfirmed,
    InsertAgentCommand,
    CopyAgentCommand,
    ToggleAuditLogExpanded,
    RefreshAuditLog,
    OpenAuditLog,
    ClearAuditLog,
    McpSetEditorTransport(McpTransportKind),
    McpToggleEditorBearer,
    McpStepEditorTimeout(i32),
    McpToggleRevealAuthToken,
    McpSaveServer,
    McpEditServer(String),
    McpCancelEditServer,
    McpDeleteServer(String),
    McpToggleServerEnabled(String),
    McpRefreshServerTools(String),
    McpClearServerAuthSecret(String),
    McpSetToolPolicy {
        server_id: String,
        tool_name: String,
        policy: McpToolPolicy,
    },
}

/// Editable text inputs for AI Assistant modal and Preferences tab.
#[derive(Clone, Default)]
pub struct AiInputs {
    pub focused: Option<AiInputFocus>,
    pub prompt: TextEditState,
    pub output_text: TextEditState,
    pub chat_input: TextEditState,
    pub chat_rename: TextEditState,
    pub agent_goal: TextEditState,
    pub agent_typed_confirm: TextEditState,
    pub settings_model: TextEditState,
    pub settings_base_url: TextEditState,
    pub settings_max_tokens: TextEditState,
    pub settings_api_key: TextEditState,
    pub settings_denylist_pattern: TextEditState,
    pub settings_allowlist_pattern: TextEditState,
    pub settings_price_model: TextEditState,
    pub settings_price_input: TextEditState,
    pub settings_price_output: TextEditState,
    pub mcp_name: TextEditState,
    pub mcp_command: TextEditState,
    pub mcp_args: TextEditState,
    pub mcp_env: TextEditState,
    pub mcp_url: TextEditState,
    pub mcp_auth_header: TextEditState,
    pub mcp_auth_token: TextEditState,
    pub mcp_reveal_auth_token: bool,
    pub mcp_error: Option<String>,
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
        self.settings_api_key.zeroize_and_clear();
        self.reveal_api_key = false;
    }

    pub fn clear_mcp_editor_inputs(&mut self) {
        self.mcp_name = TextEditState::default();
        self.mcp_command = TextEditState::default();
        self.mcp_args = TextEditState::default();
        self.mcp_env = TextEditState::default();
        self.mcp_url = TextEditState::default();
        self.mcp_auth_header = TextEditState::default();
        self.mcp_auth_token.zeroize_and_clear();
        self.mcp_reveal_auth_token = false;
        self.mcp_error = None;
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
            f if f.is_mcp_editor() => self.mcp_error = None,
            _ => {}
        }
    }

    pub fn field(&self, focus: AiInputFocus) -> &TextEditState {
        match focus {
            AiInputFocus::Prompt => &self.prompt,
            AiInputFocus::OutputText => &self.output_text,
            AiInputFocus::ChatInput => &self.chat_input,
            AiInputFocus::ChatRename => &self.chat_rename,
            AiInputFocus::AgentGoal => &self.agent_goal,
            AiInputFocus::AgentTypedConfirm => &self.agent_typed_confirm,
            AiInputFocus::SettingsModel => &self.settings_model,
            AiInputFocus::SettingsBaseUrl => &self.settings_base_url,
            AiInputFocus::SettingsMaxTokens => &self.settings_max_tokens,
            AiInputFocus::SettingsApiKey => &self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &self.settings_allowlist_pattern,
            AiInputFocus::SettingsPriceModel => &self.settings_price_model,
            AiInputFocus::SettingsPriceInput => &self.settings_price_input,
            AiInputFocus::SettingsPriceOutput => &self.settings_price_output,
            AiInputFocus::McpServerName => &self.mcp_name,
            AiInputFocus::McpServerCommand => &self.mcp_command,
            AiInputFocus::McpServerArgs => &self.mcp_args,
            AiInputFocus::McpServerEnv => &self.mcp_env,
            AiInputFocus::McpServerUrl => &self.mcp_url,
            AiInputFocus::McpServerAuthHeader => &self.mcp_auth_header,
            AiInputFocus::McpServerAuthToken => &self.mcp_auth_token,
        }
    }

    pub fn field_mut(&mut self, focus: AiInputFocus) -> &mut TextEditState {
        match focus {
            AiInputFocus::Prompt => &mut self.prompt,
            AiInputFocus::OutputText => &mut self.output_text,
            AiInputFocus::ChatInput => &mut self.chat_input,
            AiInputFocus::ChatRename => &mut self.chat_rename,
            AiInputFocus::AgentGoal => &mut self.agent_goal,
            AiInputFocus::AgentTypedConfirm => &mut self.agent_typed_confirm,
            AiInputFocus::SettingsModel => &mut self.settings_model,
            AiInputFocus::SettingsBaseUrl => &mut self.settings_base_url,
            AiInputFocus::SettingsMaxTokens => &mut self.settings_max_tokens,
            AiInputFocus::SettingsApiKey => &mut self.settings_api_key,
            AiInputFocus::SettingsRedactionDenylist => &mut self.settings_denylist_pattern,
            AiInputFocus::SettingsRedactionAllowlist => &mut self.settings_allowlist_pattern,
            AiInputFocus::SettingsPriceModel => &mut self.settings_price_model,
            AiInputFocus::SettingsPriceInput => &mut self.settings_price_input,
            AiInputFocus::SettingsPriceOutput => &mut self.settings_price_output,
            AiInputFocus::McpServerName => &mut self.mcp_name,
            AiInputFocus::McpServerCommand => &mut self.mcp_command,
            AiInputFocus::McpServerArgs => &mut self.mcp_args,
            AiInputFocus::McpServerEnv => &mut self.mcp_env,
            AiInputFocus::McpServerUrl => &mut self.mcp_url,
            AiInputFocus::McpServerAuthHeader => &mut self.mcp_auth_header,
            AiInputFocus::McpServerAuthToken => &mut self.mcp_auth_token,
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
