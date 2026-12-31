//! Optional, Zero-Overhead BYOK AI Assistant plugin (`pawsh.ai`) for Pawsh.
//!
//! Design invariants:
//! - **Disabled by default** (`enabled_by_default: false`): zero network I/O, zero observers,
//!   zero background tasks, and zero keybindings unless explicitly enabled by the user.
//! - **Provider-Agnostic Pure-Rust BYOK Client** (`reqwest` + `rustls` + `ring`):
//!   OpenAI, Anthropic Messages API, Google Gemini (`generateContent`), OpenAI-Compatible custom
//!   endpoints, and Local Ollama (`/api/chat`, no API key required).
//! - **Strict Credential Security**: API keys live EXCLUSIVELY inside the OS Credential Store
//!   via `pawsh_ssh::credentials::CredentialStore` wrapped in `Zeroizing<String>` — never written
//!   to `config.toml` or logs.
//! - **Strict Never-Auto-Execute Safety Contract**: Generated/fix commands ALWAYS render in a
//!   preview card with Insert (no Enter), Copy, or two-step explicitly confirmed Run, plus
//!   prominent red/amber Elevated Warning banners and mandatory confirmation on `PROD`/`STAGING`.

pub mod agent;
pub mod chat;
#[cfg(test)]
mod chat_hardening_tests;
pub mod chat_ops;
#[cfg(test)]
mod chat_tests;
pub mod chat_ui;
mod commands;
pub mod config;
pub mod context_chips;
pub mod credentials;
pub mod i18n;
pub mod markdown;
pub mod mcp;
pub mod models;
pub mod overlay;
pub mod overlay_stream;
pub mod pricing;
pub mod providers;
#[cfg(test)]
mod redaction_hardening_tests;
pub mod retry;
pub mod safety;
#[cfg(test)]
mod safety_hardening_tests;
pub mod service;
pub mod settings_tab;
pub mod state;
pub mod streaming;
#[cfg(test)]
mod streaming_hardening_tests;
pub mod streaming_parsers;
pub mod suggestions;
#[cfg(test)]
mod tests;
pub mod thinking;
pub mod ui_types;

pub use agent::{
    AGENT_AUDIT_LOG_FILENAME, AgentApprovalError, AgentApprovalInput, AgentAuditEntry,
    AgentAuditEntrySpec, AgentExecError, AgentModelResponse, AgentParseError, AgentProposedAction,
    AgentRunState, AgentRunStatus, AgentStepKind, AgentStepOutcome, AgentStepRecord,
    AgentUserDecision, AiAgentKey, AuditLogError, DEFAULT_MAX_AUDIT_LOG_BYTES,
    DEFAULT_READ_FILE_MAX_LINES, DEFAULT_RECENT_AUDIT_LIMIT, DEFAULT_STEP_TIMEOUT_SECS,
    MAX_COMMAND_OUTPUT_BYTES, MAX_READ_FILE_BYTES, MAX_READ_FILE_LINES, McpToolExecParams,
    PreparedAgentStep, agent_audit_log_path, append_audit_entry, build_agent_system_prompt,
    clear_audit_log, execute_mcp_tool_bounded, execute_mcp_tool_bounded_with_timeout,
    execute_read_file_bounded, execute_run_command_bounded, open_audit_log_in_os,
    parse_agent_model_response, prepare_mcp_tool_step, prepare_run_command_step,
    read_recent_audit_entries, resolve_and_validate_read_file_path, rotated_audit_log_path,
    validate_step_approval,
};
pub use chat::{
    CHAT_HISTORY_RELATIVE_PATH, CHAT_VAULT_KEY_DOMAIN, ChatConversation, ChatPersistenceError,
    ChatScope, ChatScopeKind, ChatStorageMode, ChatStore, ChatTurn, LoadedChatHistory,
    STREAMING_REASONING_ID, chat_history_path, load_chat_history_file, save_chat_history_file,
};
pub use config::{
    ANTHROPIC_MAX_TEMPERATURE, AiConfig, AiProviderKind, DEFAULT_MAX_AGENT_STEPS,
    DEFAULT_MAX_AGENT_TIMEOUT_SECS, DEFAULT_MAX_RETRIES, DEFAULT_MAX_TOKENS, DEFAULT_TEMPERATURE,
    EnvironmentTier, MAX_AGENT_STEPS, MAX_AGENT_TIMEOUT_SECS, MAX_MAX_TOKENS, MAX_RETRIES_CAP,
    MAX_TEMPERATURE, MIN_AGENT_STEPS, MIN_AGENT_TIMEOUT_SECS, MIN_MAX_TOKENS, MIN_TEMPERATURE,
    ProviderProfileConfig, ShellKind, TargetOs,
};
pub use context_chips::{
    AssembledContext, CommandBlockRecord, ContextChipKind, ContextChipSelection, ContextSnapshot,
    GIT_STATUS_TIMEOUT, GitStatusInfo, GitStatusState, RedactedContextChip,
    assemble_redacted_context, fetch_git_status_async, parse_git_status_porcelain,
};
pub use credentials::{AiCredentialVault, mcp_server_credential_key, provider_credential_key};
pub use markdown::{
    MarkdownRenderOptions, MdBlock, MdInline, parse_inlines, parse_markdown,
    prepare_code_block_copy, prepare_code_block_insert,
};
pub use mcp::{
    DEFAULT_MCP_TIMEOUT_SECS, JsonRpcError, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    MAX_MCP_MESSAGE_BYTES, MAX_MCP_SERVERS, MAX_MCP_TOOL_OUTPUT_CHARS, MCP_PROTOCOL_VERSION,
    MCP_SESSION_ID_HEADER, MIN_MCP_TIMEOUT_SECS, McpClientManager, McpError, McpHttpClient,
    McpInitializeResult, McpServerConfig, McpServerInfo, McpStdioClient, McpToolCallResult,
    McpToolDescriptor, McpToolPolicy, McpTransportKind,
};
pub use models::{
    MAX_MODELS_RESPONSE_BYTES, MODEL_FETCH_TIMEOUT, ModelInfo, PreparedModelsRequest,
    build_models_request, fetch_models, fetch_models_with_options, parse_models_response,
};
pub use pricing::{
    MessageUsageRecord, ModelPricing, PriceInputError, PricingEntryView, SessionUsageTracker,
    default_model_pricing_table, effective_pricing_entries, estimate_usage_cost,
    format_price_input_error, format_rate_pair, format_token_count, format_usd_cost,
    parse_price_input, resolve_model_pricing,
};
pub use providers::{
    AiError, ChatRole, FailedCommandDiagnosis, OutputSummary, PreparedHttpRequest,
    ProviderChatMessage, build_chat_request, build_chat_request_for_profile, build_http_client,
    build_multi_turn_chat_request, build_streaming_chat_request,
    build_streaming_chat_request_for_profile, build_streaming_multi_turn_chat_request,
    build_streaming_multi_turn_chat_request_for_profile, ensure_rustls_ring_provider,
    execute_chat_request, execute_chat_request_with_usage, model_omits_temperature,
    parse_chat_response, parse_chat_response_with_usage, parse_command_synthesis_reply,
    parse_explain_fix_reply, parse_output_summary_reply, strip_reasoning_blocks, validate_base_url,
};
pub use retry::{
    MAX_RETRY_AFTER_WAIT, RetryDelay, RetryPolicy, RetryStatus, is_retryable_status,
    parse_http_date, parse_retry_after, sleep_with_cancel,
};
pub use safety::{
    AiCommandProposal, CommandHazardAssessment, CommandHazardLevel, ElevatedWarningBanner,
    PreparedCommandAction, SafetyViolation, UserCommandIntent, classify_command_hazard,
    detect_command_risk_warnings, evaluate_command_action, sanitize_proposed_command,
};
pub use service::{
    AiAssistantService, CommandSynthesisRequest, ExplainFailedRequest, MAX_CHAT_HISTORY_BYTES,
    MAX_CHAT_HISTORY_TURNS, MultiTurnChatRequest, PreparedMultiTurnChat, RedactedAiPayload,
    build_redacted_http_request, build_redacted_streaming_http_request,
    prepare_explain_failed_payload, prepare_multi_turn_chat_payload, prepare_summarize_payload,
    prepare_synthesis_payload,
};
pub use state::{
    ActiveSessionContext, AiCoordinator, AiFeedback, AiInputFocus, AiMessage, AiOutputObserver,
    AiOverlayMode, AiUiState, FailedCommandRecord,
};
pub use streaming::{
    AiStreamPhase, AiStreamViewState, StreamCancelToken, StreamCompletion, StreamDelta,
    StreamEvent, StreamExecOptions, StreamLimits, StreamTimeouts, StreamUsage, StreamingHandle,
    execute_chat_stream, execute_chat_stream_with_options, execute_multi_turn_chat_stream,
    execute_multi_turn_chat_stream_with_options,
};
pub use suggestions::{
    PromptSuggestion, SUGGESTION_COUNT, agent_suggestions, chat_suggestions, generate_suggestions,
    should_show_agent_suggestions, should_show_chat_suggestions, should_show_generate_suggestions,
};
pub use thinking::{ThinkStreamParser, ThinkingSplit, split_reasoning_blocks};

use gpui_kit::{AnyElement, App, AsyncWindowContext, Keystroke, Task, Window};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, OverlayId, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult,
    SettingsSearchItem, SettingsTabDescriptor, StatusAlign, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ssh::credentials::CredentialStore;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{
    HostActionSink, IconName, SidebarRenderOutput, TextEditOutcome, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub const TITLEBAR_BTN_TOGGLE: &str = "pawsh.ai.toggle";

pub const PLUGIN_ID: &str = "pawsh.ai";
pub const TAB_AI: &str = "ai";
pub const OVERLAY_AI: &str = "pawsh.ai.overlay";

pub const CMD_CHAT: &str = "pawsh.ai.chat";
pub const CMD_AGENT: &str = "pawsh.ai.agent";
pub const CMD_GENERATE_COMMAND: &str = "pawsh.ai.generate_command";
pub const CMD_EXPLAIN_FAILED_COMMAND: &str = "pawsh.ai.explain_failed_command";
pub const CMD_SUMMARIZE_OUTPUT: &str = "pawsh.ai.summarize_output";
pub const CMD_OPEN_SETTINGS: &str = "pawsh.ai.open_settings";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::WORKSPACE_VIEW)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::NETWORK_IO)
    .union(PluginCapabilities::SERVICES);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_COMMAND_FINISHED
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs paired domain (`PawshPlugin`) and GPUI 0.3 UI (`UiPlugin`) instances for `pawsh.ai`
/// backed by Pawsh's native OS [`pawsh_ssh::credentials::SystemCredentialStore`].
///
/// Performs **zero** disk, keychain, or network I/O on construction and defaults to disabled.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    create_plugin_with_vault(AiCredentialVault::system())
}

/// Constructs paired domain and UI plugins using a custom [`CredentialStore`] (ideal for tests).
pub fn create_plugin_with_credentials(
    store: Arc<dyn CredentialStore>,
) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    create_plugin_with_vault(AiCredentialVault::with_store(store))
}

fn create_plugin_with_vault(vault: AiCredentialVault) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let active = Arc::new(RwLock::new(false));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        vault,
    ));
    let coordinator = Arc::new(AiCoordinator::new(
        Arc::clone(&service),
        Arc::clone(&active),
        Arc::clone(&config),
    ));
    (
        Box::new(AiPlugin {
            coordinator: Arc::clone(&coordinator),
            service,
        }),
        Box::new(AiUiPlugin::new(coordinator)),
    )
}

/// Zero-UI lifecycle plugin for `pawsh.ai` (**disabled by default**).
pub struct AiPlugin {
    coordinator: Arc<AiCoordinator>,
    service: Arc<AiAssistantService>,
}

impl PawshPlugin for AiPlugin {
    fn manifest(&self) -> PluginManifest {
        commands::ai_plugin_manifest()
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = AiConfig::from_toml(ctx.raw_config());
        *self.coordinator.active.write() = true;
        *self.coordinator.config.write() = cfg.clone();
        self.coordinator
            .set_config_root(ctx.config_root().to_path_buf());
        {
            let mut ui = self.coordinator.ui.write();
            ui.inputs.sync_from_config(&cfg);
            ui.inputs.clear_secret_input();
            ui.feedback = None;
        }
        self.coordinator.sync_services(ctx.services());

        ctx.register_service(Arc::clone(&self.service))?;
        ctx.register_output_observer(Arc::new(AiOutputObserver::new(Arc::clone(
            &self.coordinator,
        ))))?;
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;
        commands::register_ai_commands(ctx)?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        *self.coordinator.active.write() = false;
        let _ = self.coordinator.stop_agent_run_internal(true);
        let _ = self.coordinator.cancel_active_stream(false);
        self.coordinator.cancel_model_fetch();
        self.coordinator.cancel_git_status_task();
        self.coordinator.clear_vault_key_cache();
        self.coordinator.pending_actions.lock().clear();
        self.coordinator.refresh_observer_interest();
        let mut ui = self.coordinator.ui.write();
        ui.drawer_open = false;
        ui.inputs.focused = None;
        ui.inputs.clear_secret_input();
        ui.inputs.clear_redaction_inputs();
        ui.inputs.clear_price_inputs();
        ui.inputs.chat_input = pawsh_ui::TextEditState::default();
        ui.inputs.chat_rename = pawsh_ui::TextEditState::default();
        ui.busy = false;
        ui.testing_connection = false;
        ui.fetching_models = false;
        ui.model_fetch_error = None;
        ui.session_usage.reset();
        ui.proposal = None;
        ui.diagnosis = None;
        ui.summary = None;
        ui.preview_payload_open = false;
        ui.last_sent_payload = None;
        ui.clear_proposal_confirmations();
        ui.session_output_tails.clear();
        ui.failed_commands.clear();
        ui.last_command_blocks.clear();
        ui.recent_failed_commands.clear();
        ui.session_cwds.clear();
        ui.active_selection = None;
        ui.git_status = GitStatusState::Idle;
        ui.context_chips = ContextChipSelection::default();
        ui.chat = ChatStore::default();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let cfg = AiConfig::from_toml(Some(config));
        *self.coordinator.config.write() = cfg.clone();
        self.coordinator.refresh_observer_interest();
        let mut ui = self.coordinator.ui.write();
        if ui.inputs.focused.is_none() {
            ui.inputs.sync_from_config(&cfg);
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        commands::handle_domain_host_event(&self.coordinator, event)
    }
}

/// Outcome of attempting to deliver pending AI coordinator actions on the GPUI UI thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WakeupDispatchOutcome {
    /// Pending actions were dispatched (or refresh-only actions were fulfilled by
    /// `app.refresh_windows()`).
    Progressed,
    /// Non-refresh actions remain queued pending an attached `HostActionSink`; the loop MUST
    /// suspend on `result_notify` before retrying so GPUI can run `render()` and call
    /// `attach_sink()`.
    AwaitingSink,
    /// Window or app handle closed; terminate the wakeup task.
    Closed,
}

/// Event-driven UI wakeup loop shared by [`AiUiPlugin::ensure_wakeup_task`] and regression tests.
///
/// Guarantees zero lost wakeups (`enable()` before flag inspection), ~30 FPS stream flush
/// coalescing, and zero main-thread spin loops when `sink_slot` is `None` (e.g. immediately
/// after disabling and re-enabling `pawsh.ai` before the next GPUI frame attaches a sink).
pub(crate) async fn run_ai_wakeup_loop<FHasSink, FSleep, FSleepFut, FDispatch>(
    coordinator: Arc<AiCoordinator>,
    mut has_sink: FHasSink,
    mut sleep_flush: FSleep,
    mut dispatch: FDispatch,
) where
    FHasSink: FnMut() -> bool,
    FSleep: FnMut(std::time::Duration) -> FSleepFut,
    FSleepFut: Future<Output = ()>,
    FDispatch: FnMut() -> WakeupDispatchOutcome,
{
    let notify = Arc::clone(&coordinator.result_notify);
    let mut deferred_without_sink = false;
    loop {
        if !*coordinator.active.read() {
            break;
        }

        // Register the waiter BEFORE checking pending flags so no concurrent wakeup from a
        // streaming producer or `attach_sink()` can ever be lost between check and await.
        let notified = notify.notified();
        tokio::pin!(notified);
        let had_stored_permit = notified.as_mut().enable();

        if deferred_without_sink && !has_sink() {
            // Yield back to GPUI so `render()` can call `attach_sink()`. If a stale permit was
            // already queued, consume it once and register a fresh waiter before suspending.
            notified.await;
            if had_stored_permit {
                if !*coordinator.active.read() {
                    break;
                }
                if !has_sink() {
                    let fresh = notify.notified();
                    tokio::pin!(fresh);
                    fresh.as_mut().enable();
                    if !has_sink() {
                        fresh.await;
                    }
                }
            }
            deferred_without_sink = false;
            continue;
        }
        deferred_without_sink = false;

        if coordinator.has_pending_actions() {
            if had_stored_permit {
                // Already notified: consume the permit cleanly so `Notified::drop` never
                // re-forwards a stale permit into the next loop iteration.
                notified.await;
            }
        } else if coordinator.has_pending_stream_flush() {
            tokio::select! {
                biased;
                () = notified.as_mut() => {}
                () = sleep_flush(std::time::Duration::from_millis(33)) => {
                    if coordinator.take_pending_stream_flush() {
                        coordinator.enqueue_ui_notify();
                    }
                }
            }
        } else {
            notified.await;
        }

        if !*coordinator.active.read() {
            break;
        }
        if !coordinator.has_pending_actions() {
            // Woken solely to arm the 33ms trailing flush timer — skip spurious redraw.
            continue;
        }

        match dispatch() {
            WakeupDispatchOutcome::Progressed => {}
            WakeupDispatchOutcome::AwaitingSink => {
                deferred_without_sink = true;
            }
            WakeupDispatchOutcome::Closed => break,
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.ai`.
pub struct AiUiPlugin {
    coordinator: Arc<AiCoordinator>,
    drawer_presence: PresenceController,
    sink_slot: Rc<RefCell<Option<HostActionSink>>>,
    wakeup_task: Option<Task<()>>,
}

impl AiUiPlugin {
    pub fn new(coordinator: Arc<AiCoordinator>) -> Self {
        Self {
            coordinator,
            drawer_presence: PresenceController::new(false, &MotionPolicy::instant()),
            sink_slot: Rc::new(RefCell::new(None)),
            wakeup_task: None,
        }
    }

    fn attach_sink(&self, sink: &HostActionSink) {
        *self.sink_slot.borrow_mut() = Some(Rc::clone(sink));
        if !self.coordinator.pending_actions.lock().is_empty() {
            self.coordinator.result_notify.notify_one();
        }
    }

    fn ensure_wakeup_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.wakeup_task.is_some() || cx.is_test() {
            return;
        }
        let coordinator = Arc::clone(&self.coordinator);
        let sink_slot = Rc::clone(&self.sink_slot);

        self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let bg = cx.background_executor().clone();
            let coord_dispatch = Arc::clone(&coordinator);
            let sink_check = Rc::clone(&sink_slot);
            let sink_dispatch = Rc::clone(&sink_slot);
            run_ai_wakeup_loop(
                coordinator,
                move || sink_check.borrow().is_some(),
                move |dur| bg.timer(dur),
                move || {
                    let mut outcome = WakeupDispatchOutcome::Progressed;
                    let res = cx.update(|window, app| {
                        let sink = sink_dispatch.borrow().clone();
                        if let Some(sink) = sink {
                            for action in coord_dispatch.drain_pending_actions() {
                                sink(action, window, app);
                            }
                        } else {
                            let drained_refresh = coord_dispatch.drain_notify_only_actions();
                            let has_remaining = coord_dispatch.has_pending_actions();
                            if drained_refresh || has_remaining {
                                app.refresh_windows();
                            }
                            if has_remaining {
                                outcome = WakeupDispatchOutcome::AwaitingSink;
                            }
                        }
                    });
                    if res.is_err() {
                        WakeupDispatchOutcome::Closed
                    } else {
                        outcome
                    }
                },
            )
            .await;
        }));
    }

    fn capture_session_context(&self, view: &WorkspaceRenderView<'_>) {
        let active = view.active_session;
        let pane_id = view.active_pane;
        let session_id = active.map(|s| s.id);
        let target = active.map(|s| &s.target);
        let shell = ShellKind::infer_from_target(target);
        let os = TargetOs::infer_from_target(target);
        let env_tier = EnvironmentTier::resolve(view.active_env_style, target);
        let is_local = target.is_none_or(pawsh_core::SessionTarget::is_local);
        let cwd_from_cursor = view
            .active_cursor
            .and_then(|c| c.cwd.as_ref())
            .map(ToString::to_string);

        // Fast read-only check before acquiring a write lock on every render frame.
        {
            let ui = self.coordinator.ui.read();
            let resolved_cwd = cwd_from_cursor.as_deref().or_else(|| {
                session_id.and_then(|sid| ui.session_cwds.get(&sid).map(String::as_str))
            });
            if ui.active_context.pane_id == pane_id
                && ui.active_context.session_id == session_id
                && ui.active_context.shell == shell
                && ui.active_context.os == os
                && ui.active_context.env_tier == env_tier
                && ui.active_context.is_local == is_local
                && ui.active_context.cwd.as_deref() == resolved_cwd
            {
                return;
            }
        }

        let (session_changed, cwd_or_local_changed, chat_open) = {
            let mut ui = self.coordinator.ui.write();
            let cwd = cwd_from_cursor
                .or_else(|| session_id.and_then(|sid| ui.session_cwds.get(&sid).cloned()));
            let session_changed = ui.active_context.session_id != session_id;
            let cwd_or_local_changed =
                ui.active_context.cwd != cwd || ui.active_context.is_local != is_local;
            ui.active_context = ActiveSessionContext {
                pane_id,
                session_id,
                shell,
                os,
                cwd,
                env_tier,
                is_local,
            };
            if session_changed {
                ui.active_selection = None;
            }
            if cwd_or_local_changed {
                ui.git_status = GitStatusState::Idle;
            }
            (
                session_changed,
                cwd_or_local_changed,
                ui.drawer_open && ui.mode == AiOverlayMode::Chat,
            )
        };
        if chat_open && session_changed {
            self.coordinator.refresh_selection_snapshot();
        }
        if chat_open && cwd_or_local_changed {
            self.coordinator.refresh_git_status_async(false);
        }
    }

    fn is_overlay_open(view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.map(OverlayId::as_str) == Some(OVERLAY_AI)
    }

    fn is_settings_active(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_AI)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn focused_settings_field_is_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !Self::is_settings_active(view) {
            return false;
        }
        let Some(focus) = self.coordinator.ui.read().inputs.focused else {
            return false;
        };
        let Some(field_sub) = focus.settings_sub_section() else {
            return false;
        };
        match view.active_settings_sub_section {
            Some(active_sub) => active_sub == field_sub,
            None => true,
        }
    }

    fn is_drawer_input_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let ui = self.coordinator.ui.read();
        ui.drawer_open
            && matches!(
                ui.inputs.focused,
                Some(
                    AiInputFocus::Prompt
                        | AiInputFocus::OutputText
                        | AiInputFocus::ChatInput
                        | AiInputFocus::ChatRename
                        | AiInputFocus::AgentGoal
                        | AiInputFocus::AgentTypedConfirm
                )
            )
    }

    fn is_drawer_streaming(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let ui = self.coordinator.ui.read();
        ui.drawer_open && (ui.busy || ui.agent.status.is_active())
    }

    pub(crate) fn handle_escape_key(
        &self,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let overlay_open = Self::is_overlay_open(view);
        let settings_input_active = self.focused_settings_field_is_active(view);
        let drawer_active = self.is_drawer_input_active(view);
        let drawer_streaming = self.is_drawer_streaming(view);
        if !overlay_open && !settings_input_active && !drawer_active && !drawer_streaming {
            return None;
        }
        if (overlay_open || drawer_active || drawer_streaming)
            && self.coordinator.ui.read().agent.status.is_active()
        {
            return Some(self.process_message(AiMessage::StopAgentRun));
        }
        if (overlay_open || drawer_active || drawer_streaming) && self.coordinator.ui.read().busy {
            return Some(self.process_message(AiMessage::StopStreaming));
        }
        if self.coordinator.ui.read().inputs.focused == Some(AiInputFocus::ChatRename) {
            return Some(self.process_message(AiMessage::CancelRenameConversation));
        }
        if overlay_open {
            return Some(self.process_message(AiMessage::CloseOverlay));
        }
        if (settings_input_active || drawer_active)
            && self.coordinator.ui.read().inputs.focused.is_some()
        {
            // Blur input so typing immediately returns to the terminal (or lets the next
            // Escape close Preferences cleanly without blocking vim/shell users).
            self.coordinator.ui.write().inputs.focused = None;
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        None
    }

    fn flush_non_secret_settings(&self, focus: AiInputFocus) -> Vec<HostAction> {
        if focus.is_secret() {
            return vec![HostAction::NotifyPluginUi];
        }
        if focus.is_redaction_pattern() || focus.is_price_editor() || focus.is_mcp_editor() {
            self.coordinator.ui.write().inputs.clear_error_for(focus);
            return vec![HostAction::NotifyPluginUi];
        }
        let mut cfg = self.coordinator.config.write();
        let changed = self
            .coordinator
            .ui
            .read()
            .inputs
            .flush_non_secret_config(&mut cfg);
        if changed {
            cfg.sanitize();
            HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
        } else {
            vec![HostAction::NotifyPluginUi]
        }
    }

    fn process_message(&self, msg: AiMessage) -> Vec<HostAction> {
        match msg {
            AiMessage::FocusInput(focus) => {
                if focus == Some(AiInputFocus::ChatInput) {
                    self.coordinator.refresh_selection_snapshot();
                    self.coordinator.maybe_reload_chat_on_vault_change();
                    self.coordinator.refresh_git_status_async(false);
                }
                self.coordinator.ui.write().inputs.focused = focus;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SetInputText { focus, text } => {
                let mut ui = self.coordinator.ui.write();
                ui.inputs.focused = Some(focus);
                ui.inputs.field_mut(focus).set_text(text);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SetSelection {
                focus,
                anchor,
                cursor,
            } => {
                let mut ui = self.coordinator.ui.write();
                ui.inputs.focused = Some(focus);
                ui.inputs.field_mut(focus).set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleRevealApiKey => {
                let mut ui = self.coordinator.ui.write();
                ui.inputs.reveal_api_key = !ui.inputs.reveal_api_key;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SetProvider(provider) => {
                self.coordinator.cancel_model_fetch();
                let save = {
                    let mut cfg = self.coordinator.config.write();
                    let mut ui = self.coordinator.ui.write();
                    // Flush edits made to the previous provider before switching away.
                    let _ = ui.inputs.flush_non_secret_config(&mut cfg);
                    cfg.sanitize();
                    cfg.provider = provider;
                    ui.inputs.focused = None;
                    ui.inputs.clear_secret_input();
                    ui.inputs.sync_from_config(&cfg);
                    ui.model_fetch_error = None;
                    HostAction::save_plugin_config(PLUGIN_ID, cfg.to_toml())
                };
                self.coordinator.refresh_keychain_status_async(provider);
                vec![save, HostAction::NotifyPluginUi]
            }
            AiMessage::FetchModels => self.coordinator.fetch_models_async(),
            AiMessage::SelectModel(model_id) => {
                let trimmed = model_id.trim().to_string();
                if trimmed.is_empty() {
                    return Vec::new();
                }
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let provider = cfg.provider;
                    cfg.profile_mut(provider).model = trimmed;
                    cfg.sanitize();
                    self.coordinator.ui.write().inputs.sync_from_config(&cfg);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::DismissModelFetchError => {
                self.coordinator.ui.write().model_fetch_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SetMaxTokensPreset(tokens) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let provider = cfg.provider;
                    cfg.profile_mut(provider).max_tokens =
                        tokens.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS);
                    cfg.sanitize();
                    self.coordinator.ui.write().inputs.sync_from_config(&cfg);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::SetTemperature(temp) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let provider = cfg.provider;
                    cfg.profile_mut(provider).temperature = temp;
                    cfg.sanitize();
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::StepTemperature(delta) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let provider = cfg.provider;
                    let profile = cfg.profile_mut(provider);
                    profile.temperature = ((profile.temperature + delta) * 10.0).round() / 10.0;
                    cfg.sanitize();
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::StepMaxRetries(delta) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let next = if delta < 0 {
                        cfg.max_retries.saturating_sub(delta.unsigned_abs())
                    } else {
                        cfg.max_retries.saturating_add(delta.unsigned_abs())
                    };
                    cfg.max_retries = next.clamp(0, MAX_RETRIES_CAP);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::StepMaxAgentSteps(delta) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let next = if delta < 0 {
                        cfg.max_agent_steps
                            .saturating_sub(delta.unsigned_abs() as usize)
                    } else {
                        cfg.max_agent_steps
                            .saturating_add(delta.unsigned_abs() as usize)
                    };
                    cfg.max_agent_steps = next.clamp(MIN_AGENT_STEPS, MAX_AGENT_STEPS);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::StepMaxAgentTimeout(delta) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    let next = if delta < 0 {
                        cfg.max_agent_timeout_secs
                            .saturating_sub(u64::from(delta.unsigned_abs()))
                    } else {
                        cfg.max_agent_timeout_secs
                            .saturating_add(u64::from(delta.unsigned_abs()))
                    };
                    cfg.max_agent_timeout_secs =
                        next.clamp(MIN_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::SetMaxAgentTimeout(secs) => {
                let toml_cfg = {
                    let mut cfg = self.coordinator.config.write();
                    cfg.max_agent_timeout_secs =
                        secs.clamp(MIN_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS);
                    cfg.to_toml()
                };
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
            }
            AiMessage::SaveModelPrice => self.coordinator.save_model_price(),
            AiMessage::EditModelPrice(model) => self.coordinator.edit_model_price(&model),
            AiMessage::DeleteModelPrice(model) => self.coordinator.delete_model_price(&model),
            AiMessage::ResetModelPrices => self.coordinator.reset_model_prices(),
            AiMessage::ResetSessionUsage => {
                self.coordinator.ui.write().session_usage.reset();
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleAllowHttp => {
                let mut cfg = self.coordinator.config.write();
                cfg.allow_insecure_http = !cfg.allow_insecure_http;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            AiMessage::ToggleRequireOsVerification => {
                let mut cfg = self.coordinator.config.write();
                cfg.require_os_verification = !cfg.require_os_verification;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            AiMessage::ToggleIncludeCwd => {
                let mut cfg = self.coordinator.config.write();
                cfg.include_cwd_context = !cfg.include_cwd_context;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            AiMessage::ToggleFailedCommandBadge => {
                let mut cfg = self.coordinator.config.write();
                cfg.show_failed_command_badge = !cfg.show_failed_command_badge;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            AiMessage::AddDenylistPattern => self.coordinator.add_denylist_pattern(),
            AiMessage::RemoveDenylistPattern(idx) => self.coordinator.remove_denylist_pattern(idx),
            AiMessage::AddAllowlistPattern => self.coordinator.add_allowlist_pattern(),
            AiMessage::RemoveAllowlistPattern(idx) => {
                self.coordinator.remove_allowlist_pattern(idx)
            }
            AiMessage::SaveApiKeyToKeychain => self.coordinator.save_api_key_async(),
            AiMessage::ClearApiKeyFromKeychain => self.coordinator.clear_api_key_async(),
            AiMessage::TestConnection => self.coordinator.test_connection_async(),
            AiMessage::ResetDefaults => {
                self.coordinator.cancel_model_fetch();
                let mut cfg = self.coordinator.config.write();
                *cfg = AiConfig::default();
                let mut ui = self.coordinator.ui.write();
                ui.inputs.sync_from_config(&cfg);
                ui.inputs.clear_secret_input();
                ui.inputs.clear_redaction_inputs();
                ui.inputs.clear_price_inputs();
                ui.model_fetch_error = None;
                ui.feedback = None;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, cfg.to_toml())
            }
            AiMessage::ToggleDrawer => {
                let will_close = self.coordinator.ui.read().drawer_open;
                if will_close {
                    let _ = self.coordinator.cancel_active_stream(true);
                    self.coordinator.commit_stopped_chat_stream_if_any();
                }
                let (open_now, mode_now) = {
                    let mut ui = self.coordinator.ui.write();
                    ui.drawer_open = !ui.drawer_open;
                    ui.clear_proposal_confirmations();
                    if ui.drawer_open {
                        ui.feedback = None;
                        ui.inputs.focused = match ui.mode {
                            AiOverlayMode::GenerateCommand => Some(AiInputFocus::Prompt),
                            AiOverlayMode::SummarizeOutput => Some(AiInputFocus::OutputText),
                            AiOverlayMode::Chat => Some(AiInputFocus::ChatInput),
                            AiOverlayMode::Agent => Some(AiInputFocus::AgentGoal),
                            AiOverlayMode::ExplainFailed => None,
                        };
                    } else {
                        ui.inputs.focused = None;
                    }
                    (ui.drawer_open, ui.mode)
                };
                if open_now {
                    let provider = self.coordinator.config.read().provider;
                    self.coordinator.refresh_keychain_status_async(provider);
                    if mode_now == AiOverlayMode::Chat {
                        self.coordinator.refresh_selection_snapshot();
                        self.coordinator.maybe_reload_chat_on_vault_change();
                        self.coordinator.refresh_git_status_async(false);
                    } else if mode_now == AiOverlayMode::Agent {
                        self.coordinator.load_recent_audit_entries_async();
                    }
                    vec![
                        HostAction::CloseSettings,
                        HostAction::CloseOverlay,
                        HostAction::ClosePopover,
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            AiMessage::OpenDrawer(mode) | AiMessage::OpenOverlay(mode) => {
                if self.coordinator.ui.read().mode != mode {
                    let _ = self.coordinator.cancel_active_stream(true);
                    self.coordinator.commit_stopped_chat_stream_if_any();
                }
                {
                    let mut ui = self.coordinator.ui.write();
                    ui.drawer_open = true;
                    ui.mode = mode;
                    ui.feedback = None;
                    ui.clear_proposal_confirmations();
                    ui.inputs.focused = match mode {
                        AiOverlayMode::GenerateCommand => Some(AiInputFocus::Prompt),
                        AiOverlayMode::SummarizeOutput => Some(AiInputFocus::OutputText),
                        AiOverlayMode::Chat => Some(AiInputFocus::ChatInput),
                        AiOverlayMode::Agent => Some(AiInputFocus::AgentGoal),
                        AiOverlayMode::ExplainFailed => None,
                    };
                }
                let provider = self.coordinator.config.read().provider;
                self.coordinator.refresh_keychain_status_async(provider);
                if mode == AiOverlayMode::Chat {
                    self.coordinator.refresh_selection_snapshot();
                    self.coordinator.maybe_reload_chat_on_vault_change();
                    self.coordinator.refresh_git_status_async(false);
                } else if mode == AiOverlayMode::Agent {
                    self.coordinator.load_recent_audit_entries_async();
                }
                vec![
                    HostAction::CloseSettings,
                    HostAction::CloseOverlay,
                    HostAction::ClosePopover,
                    HostAction::NotifyPluginUi,
                ]
            }
            AiMessage::CloseDrawer => {
                let _ = self.coordinator.cancel_active_stream(true);
                self.coordinator.commit_stopped_chat_stream_if_any();
                let mut ui = self.coordinator.ui.write();
                ui.drawer_open = false;
                ui.inputs.focused = None;
                ui.run_confirmation_armed = false;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::CloseOverlay => {
                let _ = self.coordinator.cancel_active_stream(true);
                self.coordinator.commit_stopped_chat_stream_if_any();
                let mut ui = self.coordinator.ui.write();
                ui.drawer_open = false;
                ui.inputs.focused = None;
                ui.run_confirmation_armed = false;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            AiMessage::OpenSettings => {
                {
                    let mut ui = self.coordinator.ui.write();
                    ui.inputs.focused = None;
                }
                let provider = self.coordinator.config.read().provider;
                self.coordinator.refresh_keychain_status_async(provider);
                self.coordinator.refresh_mcp_auth_statuses_async();
                vec![
                    HostAction::CloseOverlay,
                    HostAction::OpenSettingsTab(TAB_AI.to_string()),
                ]
            }
            AiMessage::SetMode(mode) => {
                if self.coordinator.ui.read().mode != mode {
                    let _ = self.coordinator.cancel_active_stream(true);
                    self.coordinator.commit_stopped_chat_stream_if_any();
                }
                {
                    let mut ui = self.coordinator.ui.write();
                    ui.mode = mode;
                    ui.last_sent_payload = None;
                    ui.clear_proposal_confirmations();
                    ui.inputs.focused = match mode {
                        AiOverlayMode::GenerateCommand => Some(AiInputFocus::Prompt),
                        AiOverlayMode::SummarizeOutput => Some(AiInputFocus::OutputText),
                        AiOverlayMode::Chat => Some(AiInputFocus::ChatInput),
                        AiOverlayMode::Agent => Some(AiInputFocus::AgentGoal),
                        AiOverlayMode::ExplainFailed => None,
                    };
                }
                if mode == AiOverlayMode::Chat {
                    self.coordinator.refresh_selection_snapshot();
                    self.coordinator.maybe_reload_chat_on_vault_change();
                    self.coordinator.refresh_git_status_async(false);
                } else if mode == AiOverlayMode::Agent {
                    self.coordinator.load_recent_audit_entries_async();
                }
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::TogglePayloadPreview => {
                let mut ui = self.coordinator.ui.write();
                ui.preview_payload_open = !ui.preview_payload_open;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SubmitGenerate => self.coordinator.submit_generate_async(),
            AiMessage::SubmitExplainFailed => self.coordinator.submit_explain_failed_async(),
            AiMessage::SubmitSummarize => self.coordinator.submit_summarize_async(),
            AiMessage::RunSuggestedPrompt {
                mode,
                prompt,
                attach_chip,
            } => self
                .coordinator
                .run_suggested_prompt_async(mode, &prompt, attach_chip),
            AiMessage::StopStreaming => {
                let _ = self.coordinator.cancel_active_stream(true);
                self.coordinator.commit_stopped_chat_stream_if_any();
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleReasoningExpanded => {
                let mut ui = self.coordinator.ui.write();
                ui.stream.reasoning_expanded = !ui.stream.reasoning_expanded;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleElevatedConfirmed => {
                let mut ui = self.coordinator.ui.write();
                ui.elevated_confirmed = !ui.elevated_confirmed;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ArmRunConfirmation => {
                self.coordinator.ui.write().run_confirmation_armed = true;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::CancelRunConfirmation => {
                self.coordinator.ui.write().run_confirmation_armed = false;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ExecuteIntent(intent) => self.coordinator.execute_user_intent(intent),
            AiMessage::DismissFeedback => {
                self.coordinator.ui.write().feedback = None;
                vec![HostAction::NotifyPluginUi]
            }
            other_msg => self
                .coordinator
                .handle_chat_message(other_msg.clone())
                .or_else(|| self.coordinator.handle_agent_message(&other_msg))
                .or_else(|| self.coordinator.handle_mcp_message(other_msg))
                .unwrap_or_default(),
        }
    }
}

impl UiPlugin for AiUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        76
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.coordinator.set_config_root(config_root.to_path_buf());
        let already_active = *self.coordinator.active.read();
        let provider = if already_active {
            self.coordinator.config.read().provider
        } else {
            let cfg = AiConfig::from_toml(config);
            let provider = cfg.provider;
            *self.coordinator.config.write() = cfg.clone();
            self.coordinator.ui.write().inputs.sync_from_config(&cfg);
            *self.coordinator.active.write() = true;
            provider
        };
        self.coordinator.refresh_observer_interest();
        self.ensure_wakeup_task(window, cx);
        if !cx.is_test() {
            self.coordinator.refresh_keychain_status_async(provider);
            self.coordinator.refresh_mcp_auth_statuses_async();
            self.coordinator.load_chat_history_async(false);
            self.coordinator.load_recent_audit_entries_async();
        }
        self.coordinator.drain_pending_actions()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        self.drawer_presence.set_immediate(false);
        *self.sink_slot.borrow_mut() = None;
        *self.coordinator.active.write() = false;
        let _ = self.coordinator.stop_agent_run_internal(true);
        let _ = self.coordinator.cancel_active_stream(false);
        self.coordinator.cancel_model_fetch();
        self.coordinator.cancel_git_status_task();
        self.coordinator.clear_vault_key_cache();
        self.coordinator.pending_actions.lock().clear();
        self.coordinator.refresh_observer_interest();
        {
            let mut ui = self.coordinator.ui.write();
            ui.drawer_open = false;
            ui.inputs.focused = None;
            ui.inputs.clear_secret_input();
            ui.inputs.clear_redaction_inputs();
            ui.inputs.clear_price_inputs();
            ui.inputs.chat_input = pawsh_ui::TextEditState::default();
            ui.inputs.chat_rename = pawsh_ui::TextEditState::default();
            ui.model_fetch_error = None;
            ui.session_usage.reset();
            ui.preview_payload_open = false;
            ui.last_sent_payload = None;
            ui.active_selection = None;
            ui.git_status = GitStatusState::Idle;
            ui.context_chips = ContextChipSelection::default();
            ui.chat = ChatStore::default();
        }
        self.coordinator.result_notify.notify_waiters();
        Vec::new()
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if Self::is_overlay_open(view) {
            return true;
        }
        if self.focused_settings_field_is_active(view) {
            return true;
        }
        self.is_drawer_input_active(view) || self.is_drawer_streaming(view)
    }

    fn blocks_terminal_ime(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::is_overlay_open(view)
            || self.focused_settings_field_is_active(view)
            || self.is_drawer_input_active(view)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_wakeup_task(window, cx);
        let mut actions = self.coordinator.drain_pending_actions();
        if let Ok(m) = msg.downcast::<AiMessage>() {
            actions.extend(self.process_message(*m));
        }
        actions
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        self.ensure_wakeup_task(window, cx);
        let mut actions = self.coordinator.drain_pending_actions();
        let emitted = match command_id.as_str() {
            CMD_CHAT => {
                let already_chat = {
                    let ui = self.coordinator.ui.read();
                    ui.drawer_open && ui.mode == AiOverlayMode::Chat && !view.settings_open
                };
                if already_chat {
                    self.process_message(AiMessage::CloseDrawer)
                } else {
                    self.process_message(AiMessage::OpenDrawer(AiOverlayMode::Chat))
                }
            }
            CMD_AGENT => {
                let already_agent = {
                    let ui = self.coordinator.ui.read();
                    ui.drawer_open && ui.mode == AiOverlayMode::Agent && !view.settings_open
                };
                if already_agent {
                    self.process_message(AiMessage::CloseDrawer)
                } else {
                    self.process_message(AiMessage::OpenDrawer(AiOverlayMode::Agent))
                }
            }
            CMD_GENERATE_COMMAND => {
                let already_generate = {
                    let ui = self.coordinator.ui.read();
                    ui.drawer_open
                        && ui.mode == AiOverlayMode::GenerateCommand
                        && !view.settings_open
                };
                if already_generate {
                    self.process_message(AiMessage::CloseDrawer)
                } else {
                    self.process_message(AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand))
                }
            }
            CMD_EXPLAIN_FAILED_COMMAND => {
                let mut open =
                    self.process_message(AiMessage::OpenDrawer(AiOverlayMode::ExplainFailed));
                let has_failed = {
                    let ui = self.coordinator.ui.read();
                    ui.active_context
                        .session_id
                        .is_some_and(|sid| ui.failed_commands.contains_key(&sid))
                };
                if has_failed {
                    open.extend(self.coordinator.submit_explain_failed_async());
                }
                open
            }
            CMD_SUMMARIZE_OUTPUT => {
                self.process_message(AiMessage::OpenDrawer(AiOverlayMode::SummarizeOutput))
            }
            CMD_OPEN_SETTINGS => self.process_message(AiMessage::OpenSettings),
            _ => Vec::new(),
        };
        actions.extend(emitted);
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let overlay_open = Self::is_overlay_open(view);
        let settings_input_active = self.focused_settings_field_is_active(view);
        let drawer_active = self.is_drawer_input_active(view);
        let drawer_streaming = self.is_drawer_streaming(view);
        if !overlay_open && !settings_input_active && !drawer_active && !drawer_streaming {
            return None;
        }
        if overlay_open || drawer_active || drawer_streaming {
            self.capture_session_context(view);
        }
        if keystroke.key == "escape" {
            return self.handle_escape_key(view);
        }

        let focused = self.coordinator.ui.read().inputs.focused;
        if let Some(focus) = focused {
            if keystroke.key == "enter" && !keystroke.modifiers.shift {
                return Some(match focus {
                    AiInputFocus::Prompt => self.coordinator.submit_generate_async(),
                    AiInputFocus::OutputText => self.coordinator.submit_summarize_async(),
                    AiInputFocus::ChatInput => self.coordinator.submit_chat_async(),
                    AiInputFocus::ChatRename => {
                        self.process_message(AiMessage::ConfirmRenameConversation)
                    }
                    AiInputFocus::AgentGoal => self.coordinator.start_agent_run_async(),
                    AiInputFocus::AgentTypedConfirm => vec![HostAction::NotifyPluginUi],
                    AiInputFocus::McpServerName
                    | AiInputFocus::McpServerCommand
                    | AiInputFocus::McpServerArgs
                    | AiInputFocus::McpServerEnv
                    | AiInputFocus::McpServerUrl
                    | AiInputFocus::McpServerAuthHeader
                    | AiInputFocus::McpServerAuthToken => {
                        self.process_message(AiMessage::McpSaveServer)
                    }
                    AiInputFocus::SettingsApiKey => self.coordinator.save_api_key_async(),
                    AiInputFocus::SettingsRedactionDenylist => {
                        self.coordinator.add_denylist_pattern()
                    }
                    AiInputFocus::SettingsRedactionAllowlist => {
                        self.coordinator.add_allowlist_pattern()
                    }
                    AiInputFocus::SettingsPriceModel
                    | AiInputFocus::SettingsPriceInput
                    | AiInputFocus::SettingsPriceOutput => self.coordinator.save_model_price(),
                    AiInputFocus::SettingsMaxTokens => {
                        let mut actions = self.flush_non_secret_settings(focus);
                        let cfg = self.coordinator.config.read();
                        self.coordinator.ui.write().inputs.settings_max_tokens =
                            pawsh_ui::TextEditState::new(
                                cfg.active_profile().max_tokens.to_string(),
                            );
                        if actions.is_empty() {
                            actions.push(HostAction::NotifyPluginUi);
                        }
                        actions
                    }
                    AiInputFocus::SettingsModel | AiInputFocus::SettingsBaseUrl => {
                        self.flush_non_secret_settings(focus)
                    }
                });
            }
            let masked = match focus {
                AiInputFocus::SettingsApiKey => !self.coordinator.ui.read().inputs.reveal_api_key,
                AiInputFocus::McpServerAuthToken => {
                    !self.coordinator.ui.read().inputs.mcp_reveal_auth_token
                }
                _ => false,
            };
            let outcome = self
                .coordinator
                .ui
                .write()
                .inputs
                .field_mut(focus)
                .handle_keystroke(keystroke, cx, masked);
            if outcome.is_handled() {
                return Some(if outcome == TextEditOutcome::TextChanged {
                    self.flush_non_secret_settings(focus)
                } else {
                    vec![HostAction::NotifyPluginUi]
                });
            }
        }
        None
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::is_overlay_open(view)
            && !self.focused_settings_field_is_active(view)
            && !self.is_drawer_input_active(view)
        {
            return None;
        }
        let ui = self.coordinator.ui.read();
        let focus = ui.inputs.focused?;
        let masked = match focus {
            AiInputFocus::SettingsApiKey => !ui.inputs.reveal_api_key,
            AiInputFocus::McpServerAuthToken => !ui.inputs.mcp_reveal_auth_token,
            _ => false,
        };
        if masked {
            return Some(String::new());
        }
        Some(
            ui.inputs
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
        if !Self::is_overlay_open(view)
            && !self.focused_settings_field_is_active(view)
            && !self.is_drawer_input_active(view)
        {
            return None;
        }
        let focus = self.coordinator.ui.read().inputs.focused?;
        if !self
            .coordinator
            .ui
            .write()
            .inputs
            .field_mut(focus)
            .insert_single_line(text)
        {
            return Some(Vec::new());
        }
        Some(self.flush_non_secret_settings(focus))
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: TITLEBAR_BTN_TOGGLE.to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: i18n::AiKey::DrawerTitle.key().to_string(),
            icon_path: Some(IconName::Sparkles.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_filtered(slot, view, &[], sink)
    }

    fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right || !*self.coordinator.active.read() {
            return Vec::new();
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        if hidden_buttons.iter().any(|h| h == TITLEBAR_BTN_TOGGLE) {
            return Vec::new();
        }
        let drawer_open = self.coordinator.ui.read().drawer_open;
        vec![overlay::render_titlebar_toggle(drawer_open, view, sink)]
    }

    fn render_right_drawer(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        if !*self.coordinator.active.read() {
            self.drawer_presence.set_immediate(false);
            return None;
        }
        let open = self.coordinator.ui.read().drawer_open;
        self.drawer_presence.sync_policy(view.motion);
        self.drawer_presence.set_open(open);
        let progress = self
            .drawer_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.drawer_presence.is_visible() {
            return None;
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        let is_animating = self.drawer_presence.is_animating();
        let cfg = self.coordinator.config.read().clone();
        let snap = overlay::AiOverlaySnapshot::capture(&cfg, &self.coordinator.ui.read());
        let element = overlay::render_ai_drawer(&snap, progress, view, sink);
        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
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
        if !self.coordinator.config.read().show_failed_command_badge {
            return Vec::new();
        }
        let Some(active) = view.active_session else {
            return Vec::new();
        };
        let failed_code = self
            .coordinator
            .ui
            .read()
            .failed_commands
            .get(&active.id)
            .map(|r| r.exit_code);
        let Some(code) = failed_code else {
            return Vec::new();
        };
        vec![commands::render_failed_command_badge(code, view, sink)]
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_AI {
            return None;
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        let cfg = self.coordinator.config.read().clone();
        let snap = overlay::AiOverlaySnapshot::capture(&cfg, &self.coordinator.ui.read());
        Some(overlay::render_ai_overlay(&snap, view, sink))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_AI.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::AiKey::TabLabel.key().to_string(),
            icon_path: Some(IconName::Sparkles.asset_path().to_string()),
            priority: 70,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_AI).then(|| i18n::AiKey::TabDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<pawsh_plugin_api::SettingsSubSectionDescriptor> {
        if tab_id != TAB_AI {
            return Vec::new();
        }
        let cfg = self.coordinator.config.read().clone();
        let snap = settings_tab::AiSettingsSnapshot::capture(&cfg, &self.coordinator.ui.read());
        settings_tab::build_settings_sub_sections(&snap, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_AI {
            return None;
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        let cfg = self.coordinator.config.read().clone();
        let snap = settings_tab::AiSettingsSnapshot::capture(&cfg, &self.coordinator.ui.read());
        Some(settings_tab::render_settings_overview_header(
            &snap, view, sink,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_AI {
            return None;
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        let cfg = self.coordinator.config.read().clone();
        let snap = settings_tab::AiSettingsSnapshot::capture(&cfg, &self.coordinator.ui.read());
        settings_tab::render_settings_sub_section(sub_section_id, &snap, view, sink)
    }

    fn clear_settings_input_focus(&mut self) {
        let mut ui = self.coordinator.ui.write();
        if ui
            .inputs
            .focused
            .is_some_and(AiInputFocus::is_settings_field)
        {
            ui.inputs.focused = None;
        }
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_AI {
            return None;
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
        let cfg = self.coordinator.config.read().clone();
        let snap = settings_tab::AiSettingsSnapshot::capture(&cfg, &self.coordinator.ui.read());
        Some(settings_tab::render_settings_tab(&snap, view, sink))
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let guard = self.coordinator.config.try_read();
        commands::build_settings_search_items(guard.as_deref())
    }
}
