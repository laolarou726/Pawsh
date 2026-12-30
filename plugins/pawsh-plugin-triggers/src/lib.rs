//! Output Triggers & Expect-Style Automation plugin (`pawsh.triggers`) for Pawsh.
//!
//! Provides:
//! - Microsecond lock-free two-stage matcher (`Aho-Corasick` + compiled `RegexSet`)
//! - Global, remote-only, and per-host / per-profile glob-scoped rules
//! - Dual integration supporting BOTH [`TerminalOutputObserver`] and [`HookFlags::ON_LINE_OUTPUT`]
//!   with O(1) duplicate suppression so `PluginHost::dispatch_line_output` never double-fires
//! - Nine automation actions:
//!   1. `SendText` (Expect-style auto-response with mandatory loop guardrails)
//!   2. `Notify` (native OS desktop notification + in-pane toast with severity & capture templates)
//!   3. `HighlightBadge` (temporary tab pill & pane highlight badge with TTL expiration)
//!   4. `OverrideEnvPreset` (dynamic environment isolation preset override on matched sessions)
//!   5. `ToggleSessionLogging` (cooperative start/stop/toggle command dispatch to `pawsh.recorder`)
//!   6. `RunScript` (sandboxed, explicit-confirmation-gated script execution passing captures ONLY via `PAWSH_TRIGGER_*` env vars)
//!   7. `SendWebhook` (pure-Rust `reqwest` async HTTP POST JSON with P1.5 redaction, OS Keychain-only auth secret, 10s timeout & debounce)
//!   8. `HighlightInline` (lock-free inline terminal row highlighting respecting all 4 High-Contrast themes & immediate hot-disable)
//!   9. `CaptureOutput` (iTerm2-style Captured Output panel with search/filter, click-to-jump scrollback, copy & clear)

pub mod captured_output;
mod editor;
pub mod engine;
pub mod guardrails;
pub mod highlight_overlay;
pub mod i18n;
pub mod inline_highlight;
pub mod script_action;
pub mod settings_actions_ui;
pub mod settings_tab;
pub mod state;
mod ui_plugin;
pub mod webhook;

#[cfg(test)]
mod engine_tests;

#[cfg(test)]
mod tests;

pub use captured_output::{
    CapturedOutputEntry, CapturedOutputState, MAX_CAPTURED_ENTRIES, render_captured_output_panel,
    render_captured_output_titlebar_button,
};
pub use engine::{
    CompiledTriggerSet, LEGACY_BUILTIN_PROD_BANNER_PATTERN, SMART_BUILTIN_PROD_BANNER_PATTERN,
    SessionLogActionMode, SessionMatchMetadata, TriggerAction, TriggerActionKind,
    TriggerCompileError, TriggerMatch, TriggerMatchMode, TriggerMatcherEngine, TriggerRule,
    TriggerScope, TriggerScopeKind, expand_capture_template, expand_escape_sequences,
    extract_safe_literal_prefilter, render_send_text_bytes, validate_trigger_pattern,
};
pub use guardrails::{
    DEFAULT_ACTION_COOLDOWN_MS, DEFAULT_ACTION_MAX_PER_MINUTE, DEFAULT_MAX_CONSECUTIVE_AUTO_SENDS,
    DEFAULT_SEND_COOLDOWN_MS, DEFAULT_SEND_MAX_PER_MINUTE, GuardrailDecision,
    GuardrailStatusSnapshot, GuardrailTracker, MAX_CONSECUTIVE_CAP, MAX_COOLDOWN_MS,
    MAX_PER_MINUTE_CAP, SuppressionReason, TriggerGuardrails,
};
pub use highlight_overlay::{
    HighlightFrameGeometry, HighlightVisualPalette, compute_highlight_frame_geometry,
    render_highlight_overlay, resolve_highlight_visual_palette,
};
pub use inline_highlight::{
    InlineHighlightPreset, TriggerInlineHighlighter, build_inline_style, resolve_hc_safe_style,
};
pub use script_action::{
    DEFAULT_SCRIPT_TIMEOUT_MS, MAX_SCRIPT_TIMEOUT_MS, MIN_SCRIPT_TIMEOUT_MS,
    PendingScriptConfirmation, SCRIPT_CONFIRM_TTL_MS, ScriptExecutionOutcome,
    build_trigger_env_vars, execute_confirmed_script, format_static_args, parse_static_args,
    validate_script_spec,
};
pub use state::{
    ActiveSessionBadge, DEFAULT_TOAST_TTL_MS, MAX_AUDIT_ENTRIES, MAX_BADGE_TTL_MS,
    MIN_BADGE_TTL_MS, RuleTestResult, SYNC_SCHEMA_VERSION, SYNC_SCOPE_ID, SessionEnvOverride,
    TriggerAuditEntry, TriggerEditField, TriggerFireOutcome, TriggerNotificationEvent,
    TriggerOutputObserver, TriggerRuleEditor, TriggersConfig, TriggersMessage, TriggersRuntime,
    TriggersSharedState, TriggersSyncBundle, TriggersSyncContributor, parse_csv_patterns,
    resolve_preset_style, summarize_action_preview,
};
pub use ui_plugin::TriggersUiPlugin;
pub use webhook::{
    DEFAULT_WEBHOOK_DEBOUNCE_MS, DEFAULT_WEBHOOK_TIMEOUT_SECS, MAX_WEBHOOK_DEBOUNCE_MS,
    MIN_WEBHOOK_DEBOUNCE_MS, WebhookAuthMode, WebhookCredentialVault, WebhookDispatchRequest,
    WebhookError, WebhookPayload, WebhookRateLimiter, build_webhook_payload, send_webhook_request,
    validate_webhook_url, webhook_credential_key,
};

use pawsh_core::{PluginId, RowHighlighter};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandSpec, EnvironmentStylePolicy, HookFlags, HostAction, HostEvent,
    InlineRowHighlighterService, KeybindingSpec, PawshPlugin, PluginActions, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SyncContributor, TerminalOutputObserver, TerminalOutputObserverRegistry,
};
use pawsh_ui::{IconName, UiPlugin};
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's Output Triggers & Automation plugin.
pub const PLUGIN_ID: &str = "pawsh.triggers";

pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Settings tab slug rendered inside Core's Preferences drawer.
pub const TAB_TRIGGERS: &str = "triggers";

/// Command Palette / keybinding command IDs.
pub const CMD_OPEN_MANAGER: &str = "pawsh.triggers.open_manager";
pub const CMD_TOGGLE_ENABLED: &str = "pawsh.triggers.toggle_enabled";
pub const CMD_TOGGLE_CAPTURED_OUTPUT: &str = "pawsh.triggers.toggle_captured_output";

/// Embedded SVG icon asset path registered during `TriggersPlugin::init`.
pub const ICON_TRIGGERS_ASSET_PATH: &str = "icons/pawsh-triggers-bolt.svg";

const ICON_TRIGGERS_SVG: &[u8] = IconName::Zap.svg_bytes();

pub(crate) const CAPABILITIES: PluginCapabilities = PluginCapabilities::SESSION_HOOKS
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::TERMINAL_BAR_UI)
    .union(PluginCapabilities::PANE_OVERLAY_UI)
    .union(PluginCapabilities::SERVICES)
    .union(PluginCapabilities::ENV_ISOLATION);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_COMMAND_BLOCK)
    .union(HookFlags::ON_INTELLISENSE)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.triggers` sharing synchronized matcher, guardrail, badge, inline highlight,
/// captured output, and audit-log state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(TriggersSharedState::new());
    (
        Box::new(TriggersPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(TriggersUiPlugin::with_shared(shared)),
    )
}

/// Zero-UI lifecycle plugin owning manifest, i18n bundles, commands, keybindings,
/// [`TerminalOutputObserver`], [`InlineRowHighlighterService`], and `"triggers"` [`SyncContributor`].
pub struct TriggersPlugin {
    shared: Arc<TriggersSharedState>,
}

impl TriggersPlugin {
    pub fn with_shared(shared: Arc<TriggersSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<TriggersSharedState> {
        &self.shared
    }
}

impl PawshPlugin for TriggersPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Output Triggers & Automation",
            version: env!("CARGO_PKG_VERSION"),
            description: "High-performance Aho-Corasick + RegexSet output triggers with Expect-style automation, confirmation-gated scripts, keychain webhooks, inline highlights, and Captured Output.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.env_isolation", "pawsh.notifications"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_TRIGGERS_ASSET_PATH, ICON_TRIGGERS_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared
            .set_observer_registry(ctx.services().get::<TerminalOutputObserverRegistry>());
        let policy = ctx
            .services()
            .get::<Arc<dyn EnvironmentStylePolicy>>()
            .map(|s| Arc::clone(&*s));
        self.shared.set_env_policy(policy);
        self.shared.set_runtime_handle(
            ctx.services()
                .get::<AsyncRuntimeService>()
                .map(|rt| rt.handle().clone()),
        );
        self.shared.activate_with(ctx.raw_config());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        let observer: Arc<dyn TerminalOutputObserver> =
            Arc::new(TriggerOutputObserver::new(Arc::clone(&self.shared)));
        ctx.register_output_observer(observer)?;

        // Register lock-free inline terminal row highlighter service (auto-purged on deactivate!)
        let inline_hl: Arc<dyn RowHighlighter> =
            Arc::clone(&self.shared.inline_highlighter) as Arc<dyn RowHighlighter>;
        ctx.register_service(Arc::new(InlineRowHighlighterService::new(inline_hl)))?;

        let sync: Arc<dyn SyncContributor> =
            Arc::new(TriggersSyncContributor::new(Arc::clone(&self.shared)));
        ctx.register_sync_contributor(sync)?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN_MANAGER, PLUGIN_ID, "Open Output Triggers Manager")
                .with_description(
                    "Create, test, reorder, and audit terminal output trigger rules and automation",
                )
                .with_category("Terminal")
                .with_icon(IconName::Zap.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-g", "ctrl-alt-g"))
                .with_shortcut_hints("⌘⌥G", "Ctrl+Alt+G"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_ENABLED, PLUGIN_ID, "Toggle Output Triggers")
                .with_description(
                    "Enable or pause all terminal output triggers and auto-response rules",
                )
                .with_category("Terminal")
                .with_icon(IconName::Zap.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_CAPTURED_OUTPUT,
                PLUGIN_ID,
                "Triggers: Toggle Captured Output Panel",
            )
            .with_description("Show or hide the iTerm2-style Captured Output panel")
            .with_category("Terminal")
            .with_icon(IconName::Flag.asset_path())
            .with_keybinding(KeybindingSpec::new("cmd-alt-o", "ctrl-alt-o"))
            .with_shortcut_hints("⌘⌥O", "Ctrl+Alt+O"),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared
            .apply_config(TriggersConfig::from_toml(Some(config)));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::TerminalLineOutput(line_ev) => self.shared.evaluate_line_event(line_ev),
            HostEvent::SessionOpened { session_id, target } => {
                self.shared.register_session(*session_id, target);
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_session(*session_id);
                vec![HostAction::RefreshEnvironment, HostAction::NotifyPluginUi]
            }
            HostEvent::SessionTitleChanged { session_id, title } => {
                self.shared.update_session_title(*session_id, title);
                Vec::new()
            }
            HostEvent::SessionCwdUpdated(update) => {
                if let Some(host) = update.hostname.as_deref() {
                    self.shared.update_session_hostname(update.session_id, host);
                }
                Vec::new()
            }
            HostEvent::SessionRunningCommandChanged {
                session_id,
                command,
            } => self
                .shared
                .update_running_command(*session_id, command.as_deref()),
            HostEvent::PluginEnabled(pid) if pid.as_str() == "pawsh.env_isolation" => {
                self.shared.mark_env_policy_dirty();
                Vec::new()
            }
            HostEvent::TerminalInputActivity { session_id, .. } => {
                self.shared.notify_user_input(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}
