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

use pawsh_ui::ui_rem;
pub mod config;
pub mod credentials;
pub mod i18n;
pub mod models;
pub mod overlay;
pub mod overlay_stream;
pub mod pricing;
pub mod providers;
pub mod retry;
pub mod safety;
pub mod service;
pub mod settings_tab;
pub mod state;
pub mod streaming;
pub mod streaming_parsers;
#[cfg(test)]
mod tests;
pub mod thinking;

pub use config::{
    ANTHROPIC_MAX_TEMPERATURE, AiConfig, AiProviderKind, DEFAULT_MAX_RETRIES, DEFAULT_MAX_TOKENS,
    DEFAULT_TEMPERATURE, EnvironmentTier, MAX_MAX_TOKENS, MAX_RETRIES_CAP, MAX_TEMPERATURE,
    MIN_MAX_TOKENS, MIN_TEMPERATURE, ProviderProfileConfig, ShellKind, TargetOs,
};
pub use credentials::{AiCredentialVault, provider_credential_key};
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
    AiError, FailedCommandDiagnosis, OutputSummary, PreparedHttpRequest, build_chat_request,
    build_chat_request_for_profile, build_http_client, build_streaming_chat_request,
    build_streaming_chat_request_for_profile, ensure_rustls_ring_provider, execute_chat_request,
    execute_chat_request_with_usage, model_omits_temperature, parse_chat_response,
    parse_chat_response_with_usage, parse_command_synthesis_reply, parse_explain_fix_reply,
    parse_output_summary_reply, strip_reasoning_blocks, validate_base_url,
};
pub use retry::{
    MAX_RETRY_AFTER_WAIT, RetryDelay, RetryPolicy, RetryStatus, is_retryable_status,
    parse_http_date, parse_retry_after, sleep_with_cancel,
};
pub use safety::{
    AiCommandProposal, ElevatedWarningBanner, PreparedCommandAction, SafetyViolation,
    UserCommandIntent, detect_command_risk_warnings, evaluate_command_action,
    sanitize_proposed_command,
};
pub use service::{
    AiAssistantService, CommandSynthesisRequest, ExplainFailedRequest, RedactedAiPayload,
    build_redacted_http_request, build_redacted_streaming_http_request,
    prepare_explain_failed_payload, prepare_summarize_payload, prepare_synthesis_payload,
};
pub use state::{
    ActiveSessionContext, AiCoordinator, AiFeedback, AiInputFocus, AiMessage, AiOutputObserver,
    AiOverlayMode, AiUiState, FailedCommandRecord,
};
pub use streaming::{
    AiStreamPhase, AiStreamViewState, StreamCancelToken, StreamCompletion, StreamDelta,
    StreamEvent, StreamExecOptions, StreamLimits, StreamTimeouts, StreamUsage, StreamingHandle,
    execute_chat_stream, execute_chat_stream_with_options,
};
pub use thinking::{ThinkStreamParser, ThinkingSplit, split_reasoning_blocks};

use gpui_kit::{
    AnyElement, App, AsyncWindowContext, InteractiveElement, IntoElement, Keystroke, ParentElement,
    StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, StatusAlign, TitlebarSlot,
};
use pawsh_ssh::credentials::CredentialStore;
use pawsh_ui::components::Tone;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{
    HostActionSink, IconName, SidebarRenderOutput, TextEditOutcome, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.ai";
pub const TAB_AI: &str = "ai";
pub const OVERLAY_AI: &str = "pawsh.ai.overlay";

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
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "AI Terminal Assistant (BYOK)",
            version: env!("CARGO_PKG_VERSION"),
            description: "Optional BYOK AI assistant (OpenAI, Anthropic, Gemini, OpenAI-Compatible, Ollama) with OS Keychain keys and strict never-auto-execute safety.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[
                "pawsh.command_blocks",
                "pawsh.env_isolation",
                "pawsh.status_bar",
            ],
            enabled_by_default: false,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = AiConfig::from_toml(ctx.raw_config());
        *self.coordinator.active.write() = true;
        *self.coordinator.config.write() = cfg.clone();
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

        ctx.register_command(
            CommandSpec::new(
                CMD_GENERATE_COMMAND,
                PLUGIN_ID,
                "AI: Generate Shell Command",
            )
            .with_description(
                "Synthesize a shell command from natural language with active shell/OS/CWD context (never auto-executes)",
            )
            .with_category("Tools")
            .with_icon(IconName::Sparkles.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-i", "ctrl-alt-i"))
            .with_shortcut_hints("⌘⌥I", "Ctrl+Alt+I"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_EXPLAIN_FAILED_COMMAND,
                PLUGIN_ID,
                "AI: Explain & Fix Last Failed Command",
            )
            .with_description(
                "Diagnose the last failed OSC 133 command block and suggest a preview-only fix command",
            )
            .with_category("Tools")
            .with_icon(IconName::Bug.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-shift-i", "ctrl-alt-shift-i"))
            .with_shortcut_hints("⌘⌥⇧I", "Ctrl+Alt+Shift+I"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_SUMMARIZE_OUTPUT,
                PLUGIN_ID,
                "AI: Summarize Terminal Output / Logs",
            )
            .with_description(
                "Summarize selected terminal text or recent output into root causes, metrics, and next steps",
            )
            .with_category("Tools")
            .with_icon(IconName::FileText.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "AI: Open AI Assistant Settings",
            )
            .with_description(
                "Configure BYOK provider profiles, OS Keychain API keys, and safety controls",
            )
            .with_category("Preferences")
            .with_icon(IconName::Sparkles.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        *self.coordinator.active.write() = false;
        let _ = self.coordinator.cancel_active_stream(false);
        self.coordinator.cancel_model_fetch();
        self.coordinator.refresh_observer_interest();
        let mut ui = self.coordinator.ui.write();
        ui.drawer_open = false;
        ui.inputs.focused = None;
        ui.inputs.clear_secret_input();
        ui.inputs.clear_redaction_inputs();
        ui.inputs.clear_price_inputs();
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
        ui.session_cwds.clear();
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
        let mut actions = self.coordinator.drain_pending_actions();
        match event {
            HostEvent::CommandFinished {
                session_id,
                block_id,
                command,
                exit_code: Some(code),
                cwd,
                ..
            } => {
                let mut ui = self.coordinator.ui.write();
                if *code != 0 {
                    let tail = ui.recent_output_for(*session_id);
                    let resolved_cwd = cwd
                        .clone()
                        .or_else(|| ui.session_cwds.get(session_id).cloned());
                    ui.failed_commands.insert(
                        *session_id,
                        FailedCommandRecord {
                            session_id: *session_id,
                            block_id: *block_id,
                            command: command.clone(),
                            exit_code: *code,
                            cwd: resolved_cwd,
                            output_tail: tail,
                        },
                    );
                    actions.push(HostAction::NotifyPluginUi);
                } else if ui.failed_commands.remove(session_id).is_some() {
                    actions.push(HostAction::NotifyPluginUi);
                }
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                self.coordinator
                    .ui
                    .write()
                    .session_cwds
                    .insert(*session_id, cwd.clone());
            }
            HostEvent::SessionCwdUpdated(upd) => {
                self.coordinator
                    .ui
                    .write()
                    .session_cwds
                    .insert(upd.session_id, upd.cwd.clone());
            }
            HostEvent::SessionClosed { session_id } => {
                let mut ui = self.coordinator.ui.write();
                ui.session_cwds.remove(session_id);
                ui.session_output_tails.remove(session_id);
                ui.failed_commands.remove(session_id);
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                let mut ui = self.coordinator.ui.write();
                if matches!(
                    ui.inputs.focused,
                    Some(AiInputFocus::Prompt | AiInputFocus::OutputText)
                ) {
                    ui.inputs.focused = None;
                    actions.push(HostAction::NotifyPluginUi);
                }
            }
            HostEvent::LocaleChanged(_) => {
                actions.push(HostAction::NotifyPluginUi);
            }
            _ => {}
        }
        actions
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
        let notify = Arc::clone(&coordinator.result_notify);
        let sink_slot = Rc::clone(&self.sink_slot);

        self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            loop {
                if !*coordinator.active.read() {
                    break;
                }

                // Register the waiter BEFORE checking pending flags so no concurrent wakeup
                // from a streaming producer can ever be lost between check and await.
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                if !coordinator.has_pending_actions() {
                    if coordinator.has_pending_stream_flush() {
                        tokio::select! {
                            biased;
                            () = notified.as_mut() => {}
                            () = cx
                                .background_executor()
                                .timer(std::time::Duration::from_millis(33)) =>
                            {
                                if coordinator.take_pending_stream_flush() {
                                    coordinator.enqueue_ui_notify();
                                }
                            }
                        }
                    } else {
                        notified.await;
                    }
                }

                if !*coordinator.active.read() {
                    break;
                }
                if !coordinator.has_pending_actions() {
                    // Woken solely to arm the 33ms trailing flush timer — skip spurious redraw.
                    continue;
                }
                let res = cx.update(|window, app| {
                    let sink = sink_slot.borrow().clone();
                    if let Some(sink) = sink {
                        for action in coordinator.drain_pending_actions() {
                            sink(action, window, app);
                        }
                    } else if !coordinator.pending_actions.lock().is_empty() {
                        app.refresh_windows();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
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
                && ui.active_context.cwd.as_deref() == resolved_cwd
            {
                return;
            }
        }

        let mut ui = self.coordinator.ui.write();
        let cwd = cwd_from_cursor
            .or_else(|| session_id.and_then(|sid| ui.session_cwds.get(&sid).cloned()));
        ui.active_context = ActiveSessionContext {
            pane_id,
            session_id,
            shell,
            os,
            cwd,
            env_tier,
        };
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

    fn is_drawer_input_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let ui = self.coordinator.ui.read();
        ui.drawer_open
            && matches!(
                ui.inputs.focused,
                Some(AiInputFocus::Prompt | AiInputFocus::OutputText)
            )
    }

    fn is_drawer_streaming(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let ui = self.coordinator.ui.read();
        ui.drawer_open && ui.busy
    }

    pub(crate) fn handle_escape_key(
        &self,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let overlay_open = Self::is_overlay_open(view);
        let settings_open = Self::is_settings_active(view);
        let drawer_active = self.is_drawer_input_active(view);
        let drawer_streaming = self.is_drawer_streaming(view);
        if !overlay_open && !settings_open && !drawer_active && !drawer_streaming {
            return None;
        }
        if (overlay_open || drawer_active || drawer_streaming) && self.coordinator.ui.read().busy {
            return Some(self.process_message(AiMessage::StopStreaming));
        }
        if overlay_open {
            return Some(self.process_message(AiMessage::CloseOverlay));
        }
        if (settings_open || drawer_active) && self.coordinator.ui.read().inputs.focused.is_some() {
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
        if focus.is_redaction_pattern() || focus.is_price_editor() {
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
                self.coordinator.ui.write().inputs.focused = focus;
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
                }
                let open_now = {
                    let mut ui = self.coordinator.ui.write();
                    ui.drawer_open = !ui.drawer_open;
                    ui.clear_proposal_confirmations();
                    if ui.drawer_open {
                        ui.feedback = None;
                        ui.inputs.focused = match ui.mode {
                            AiOverlayMode::GenerateCommand => Some(AiInputFocus::Prompt),
                            AiOverlayMode::SummarizeOutput => Some(AiInputFocus::OutputText),
                            AiOverlayMode::ExplainFailed => None,
                        };
                    } else {
                        ui.inputs.focused = None;
                    }
                    ui.drawer_open
                };
                if open_now {
                    let provider = self.coordinator.config.read().provider;
                    self.coordinator.refresh_keychain_status_async(provider);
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
                        AiOverlayMode::ExplainFailed => None,
                    };
                }
                let provider = self.coordinator.config.read().provider;
                self.coordinator.refresh_keychain_status_async(provider);
                vec![
                    HostAction::CloseSettings,
                    HostAction::CloseOverlay,
                    HostAction::ClosePopover,
                    HostAction::NotifyPluginUi,
                ]
            }
            AiMessage::CloseDrawer => {
                let _ = self.coordinator.cancel_active_stream(true);
                let mut ui = self.coordinator.ui.write();
                ui.drawer_open = false;
                ui.inputs.focused = None;
                ui.run_confirmation_armed = false;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::CloseOverlay => {
                let _ = self.coordinator.cancel_active_stream(true);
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
                vec![
                    HostAction::CloseOverlay,
                    HostAction::OpenSettingsTab(TAB_AI.to_string()),
                ]
            }
            AiMessage::SetMode(mode) => {
                if self.coordinator.ui.read().mode != mode {
                    let _ = self.coordinator.cancel_active_stream(true);
                }
                let mut ui = self.coordinator.ui.write();
                ui.mode = mode;
                ui.last_sent_payload = None;
                ui.clear_proposal_confirmations();
                ui.inputs.focused = match mode {
                    AiOverlayMode::GenerateCommand => Some(AiInputFocus::Prompt),
                    AiOverlayMode::SummarizeOutput => Some(AiInputFocus::OutputText),
                    AiOverlayMode::ExplainFailed => None,
                };
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::TogglePayloadPreview => {
                let mut ui = self.coordinator.ui.write();
                ui.preview_payload_open = !ui.preview_payload_open;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::UseExamplePrompt(example) => {
                let should_submit = {
                    let cfg = self.coordinator.config.read();
                    let mut ui = self.coordinator.ui.write();
                    ui.mode = AiOverlayMode::GenerateCommand;
                    ui.inputs.prompt.set_text(example);
                    ui.inputs.focused = Some(AiInputFocus::Prompt);
                    ui.feedback = None;
                    !ui.needs_api_key_setup(&cfg)
                };
                if should_submit {
                    self.coordinator.submit_generate_async()
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            AiMessage::SubmitGenerate => self.coordinator.submit_generate_async(),
            AiMessage::SubmitExplainFailed => self.coordinator.submit_explain_failed_async(),
            AiMessage::SubmitSummarize => self.coordinator.submit_summarize_async(),
            AiMessage::StopStreaming => {
                let _ = self.coordinator.cancel_active_stream(true);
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
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let provider = {
            let mut active = self.coordinator.active.write();
            if !*active {
                let cfg = AiConfig::from_toml(config);
                *self.coordinator.config.write() = cfg.clone();
                self.coordinator.ui.write().inputs.sync_from_config(&cfg);
                *active = true;
            }
            self.coordinator.config.read().provider
        };
        self.coordinator.refresh_observer_interest();
        self.ensure_wakeup_task(window, cx);
        if !cx.is_test() {
            self.coordinator.refresh_keychain_status_async(provider);
        }
        self.coordinator.drain_pending_actions()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        self.drawer_presence.set_immediate(false);
        *self.sink_slot.borrow_mut() = None;
        self.coordinator.pending_actions.lock().clear();
        *self.coordinator.active.write() = false;
        let _ = self.coordinator.cancel_active_stream(false);
        self.coordinator.cancel_model_fetch();
        self.coordinator.refresh_observer_interest();
        {
            let mut ui = self.coordinator.ui.write();
            ui.drawer_open = false;
            ui.inputs.focused = None;
            ui.inputs.clear_secret_input();
            ui.inputs.clear_redaction_inputs();
            ui.inputs.clear_price_inputs();
            ui.model_fetch_error = None;
            ui.session_usage.reset();
            ui.preview_payload_open = false;
            ui.last_sent_payload = None;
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
        if Self::is_settings_active(view) && self.coordinator.ui.read().inputs.focused.is_some() {
            return true;
        }
        self.is_drawer_input_active(view) || self.is_drawer_streaming(view)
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
                let has_failed = self
                    .coordinator
                    .ui
                    .read()
                    .active_context
                    .session_id
                    .is_some_and(|sid| {
                        self.coordinator
                            .ui
                            .read()
                            .failed_commands
                            .contains_key(&sid)
                    });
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
        let settings_open = Self::is_settings_active(view);
        let drawer_active = self.is_drawer_input_active(view);
        let drawer_streaming = self.is_drawer_streaming(view);
        if !overlay_open && !settings_open && !drawer_active && !drawer_streaming {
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
            let masked = focus.is_secret() && !self.coordinator.ui.read().inputs.reveal_api_key;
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
            && !Self::is_settings_active(view)
            && !self.is_drawer_input_active(view)
        {
            return None;
        }
        let ui = self.coordinator.ui.read();
        let focus = ui.inputs.focused?;
        if focus.is_secret() && !ui.inputs.reveal_api_key {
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
            && !Self::is_settings_active(view)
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

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right || !*self.coordinator.active.read() {
            return Vec::new();
        }
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        self.capture_session_context(view);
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

        let ct = &view.theme.components;
        let (bg, fg, border) = ct.tone_colors(Tone::Warning);
        let sink_click = Rc::clone(sink);
        vec![
            div()
                .id("ai-status-explain-failed")
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(bg)
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    sink_click(
                        HostAction::InvokeCommand(CommandId::from(CMD_EXPLAIN_FAILED_COMMAND)),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(view.fmt(i18n::AiKey::failed_badge(code))),
                )
                .into_any_element(),
        ]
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
        use i18n::AiKey as K;
        let mut items = vec![
            SettingsSearchItem::new(TAB_AI, K::SectionProvider.key()).with_keywords([
                K::ProviderOpenAi.key(),
                K::ProviderAnthropic.key(),
                K::ProviderGemini.key(),
                K::ProviderOpenAiCompatible.key(),
                K::ProviderOllama.key(),
                "deepseek",
                "openrouter",
                "claude",
                "gpt",
                "llm",
            ]),
            SettingsSearchItem::new(TAB_AI, K::FieldModel.key())
                .with_section(K::SectionProvider.key())
                .with_keywords([K::PlaceholderModel.key(), K::ActionFetchModels.key()]),
            SettingsSearchItem::new(TAB_AI, K::FieldMaxTokens.key())
                .with_section(K::SectionLimits.key())
                .with_description(K::DescMaxTokens.key())
                .with_keywords(["max_tokens", "limit", "output", "budget"]),
            SettingsSearchItem::new(TAB_AI, K::FieldTemperature.key())
                .with_section(K::SectionLimits.key())
                .with_keywords(["temperature", "sampling", "creativity"]),
            SettingsSearchItem::new(TAB_AI, K::FieldMaxRetries.key())
                .with_section(K::SectionLimits.key())
                .with_description(K::DescMaxRetries.key())
                .with_keywords(["retry", "429", "5xx", "backoff", "rate limit"]),
            SettingsSearchItem::new(TAB_AI, K::SectionPricing.key())
                .with_description(K::PricingOverview.key())
                .with_keywords(["cost", "price", "usd", "billing", "usage", "token"]),
            SettingsSearchItem::new(TAB_AI, K::FieldBaseUrl.key())
                .with_section(K::SectionProvider.key())
                .with_keyword(K::HintOpenAiCompatUrl.key()),
            SettingsSearchItem::new(TAB_AI, K::FieldApiKey.key())
                .with_section(K::SectionCredentials.key())
                .with_keywords([K::ActionSetKey.key(), K::ActionTestKey.key(), "token"]),
            SettingsSearchItem::new(TAB_AI, K::ToggleAllowHttp.key())
                .with_section(K::SectionContext.key())
                .with_description(K::ToggleAllowHttpDesc.key()),
            SettingsSearchItem::new(TAB_AI, K::ToggleOsVerify.key())
                .with_section(K::SectionContext.key())
                .with_description(K::ToggleOsVerifyDesc.key()),
            SettingsSearchItem::new(TAB_AI, K::ToggleIncludeCwd.key())
                .with_section(K::SectionContext.key()),
            SettingsSearchItem::new(TAB_AI, K::ToggleFailedBadge.key())
                .with_section(K::SectionContext.key()),
            SettingsSearchItem::new(TAB_AI, K::FieldRedactionDenylist.key())
                .with_section(K::SectionRedaction.key())
                .with_description(K::DescRedactionDenylist.key())
                .with_keywords(["redact", "secret", "denylist", "regex", "mask"]),
            SettingsSearchItem::new(TAB_AI, K::FieldRedactionAllowlist.key())
                .with_section(K::SectionRedaction.key())
                .with_description(K::DescRedactionAllowlist.key())
                .with_keywords(["redact", "allowlist", "exempt", "regex"]),
        ];
        if let Some(cfg) = self.coordinator.config.try_read() {
            let prof = cfg.active_profile();
            if !prof.model.trim().is_empty() {
                items.push(
                    SettingsSearchItem::new(TAB_AI, K::FieldModel.key())
                        .with_section(K::SectionProvider.key())
                        .with_keyword(prof.model.clone()),
                );
            }
            if !prof.base_url.trim().is_empty() {
                items.push(
                    SettingsSearchItem::new(TAB_AI, K::FieldBaseUrl.key())
                        .with_section(K::SectionProvider.key())
                        .with_keyword(prof.base_url),
                );
            }
        }
        items
    }
}
