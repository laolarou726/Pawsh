//! Output Triggers & Expect-Style Automation plugin (`pawsh.triggers`) for Pawsh.
//!
//! Provides:
//! - Microsecond lock-free two-stage matcher (`Aho-Corasick` prefilter + compiled `RegexSet`)
//! - Global & per-host / per-profile glob-scoped rules
//! - Dual integration supporting BOTH [`TerminalOutputObserver`] and [`HookFlags::ON_LINE_OUTPUT`]
//!   with O(1) duplicate suppression so `PluginHost::dispatch_line_output` never double-fires
//! - Five automation actions:
//!   1. `SendText` (Expect-style auto-response with escape sequences, capture substitution, and
//!      mandatory cooldown / rate-limit / consecutive auto-send / one-shot loop guardrails)
//!   2. `Notify` (native OS desktop notification + in-pane toast with severity & capture templates)
//!   3. `HighlightBadge` (temporary tab pill & pane highlight badge with TTL expiration)
//!   4. `OverrideEnvPreset` (dynamic environment isolation preset override on matched sessions)
//!   5. `ToggleSessionLogging` (cooperative start/stop/toggle command dispatch to `pawsh.recorder`)
//! - Bilingual (`en` + `zh-CN`) Trigger Rules Manager UI with live sample-line rule tester and
//!   firing/suppression audit log

use pawsh_ui::ui_rem;
pub mod engine;
pub mod guardrails;
pub mod i18n;
pub mod settings_tab;
pub mod state;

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
pub use state::{
    ActiveSessionBadge, DEFAULT_TOAST_TTL_MS, MAX_AUDIT_ENTRIES, MAX_BADGE_TTL_MS,
    MIN_BADGE_TTL_MS, RuleTestResult, SYNC_SCHEMA_VERSION, SYNC_SCOPE_ID, SessionEnvOverride,
    TriggerAuditEntry, TriggerEditField, TriggerFireOutcome, TriggerNotificationEvent,
    TriggerOutputObserver, TriggerRuleEditor, TriggersConfig, TriggersMessage, TriggersRuntime,
    TriggersSharedState, TriggersSyncBundle, TriggersSyncContributor, parse_csv_patterns,
    resolve_preset_style, summarize_action_preview,
};

use crate::i18n::TriggersKey;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, Keystroke, ParentElement, SharedString, Styled,
    SystemNotification, Window, div, px,
};
use pawsh_core::{EnvironmentVisualStyle, PluginId, SessionId, SessionTarget};
use pawsh_plugin_api::{
    CommandId, CommandSpec, EnvironmentStylePolicy, HookFlags, HostAction, HostEvent,
    KeybindingSpec, NotificationUrgency, PawshPlugin, PluginActions, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor, SyncContributor,
    TerminalOutputObserver, TerminalOutputObserverRegistry,
};
use pawsh_ui::components::{TextEditOutcome, Toast, Tone};
use pawsh_ui::{
    FormKeyDispatch, HostActionSink, IconName, PaneOverlayContext, TabSummary, UiPlugin,
    ViewportScaleMetrics, WorkspaceRenderView, contrast_fg_for, is_escape_key, rgb_to_hsla,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use uuid::Uuid;

/// Canonical plugin identifier for Pawsh's Output Triggers & Automation plugin.
pub const PLUGIN_ID: &str = "pawsh.triggers";

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Settings tab slug rendered inside Core's Preferences drawer.
pub const TAB_TRIGGERS: &str = "triggers";

/// Command Palette / keybinding command IDs.
pub const CMD_OPEN_MANAGER: &str = "pawsh.triggers.open_manager";
pub const CMD_TOGGLE_ENABLED: &str = "pawsh.triggers.toggle_enabled";

/// Embedded SVG icon asset path registered during `TriggersPlugin::init`.
pub const ICON_TRIGGERS_ASSET_PATH: &str = "icons/pawsh-triggers-bolt.svg";

const ICON_TRIGGERS_SVG: &[u8] = IconName::Zap.svg_bytes();

const CAPABILITIES: PluginCapabilities = PluginCapabilities::SESSION_HOOKS
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::PANE_OVERLAY_UI)
    .union(PluginCapabilities::ENV_ISOLATION);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_COMMAND_BLOCK)
    .union(HookFlags::ON_INTELLISENSE)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.triggers` sharing synchronized matcher, guardrail, badge, and audit-log state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(TriggersSharedState::new());
    (
        Box::new(TriggersPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(TriggersUiPlugin { shared }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, i18n bundles, commands, keybindings,
/// [`TerminalOutputObserver`], [`HookFlags::ON_LINE_OUTPUT`], and `"triggers"` [`SyncContributor`].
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
            description: "High-performance Aho-Corasick + RegexSet output triggers with Expect-style automation, loop guardrails, notifications, tab badges, and environment overrides.",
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
        self.shared.activate_with(ctx.raw_config());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        let observer: Arc<dyn TerminalOutputObserver> =
            Arc::new(TriggerOutputObserver::new(Arc::clone(&self.shared)));
        ctx.register_output_observer(observer)?;

        let sync: Arc<dyn SyncContributor> =
            Arc::new(TriggersSyncContributor::new(Arc::clone(&self.shared)));
        ctx.register_sync_contributor(sync)?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN_MANAGER, PLUGIN_ID, "Open Output Triggers Manager")
                .with_description(
                    "Create, test, reorder, and audit terminal output trigger rules and Expect automation",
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
                // Human input resets the consecutive auto-send loop guardrail counter!
                self.shared.notify_user_input(*session_id);
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.triggers`.
pub struct TriggersUiPlugin {
    shared: Arc<TriggersSharedState>,
}

impl TriggersUiPlugin {
    pub fn with_shared(shared: Arc<TriggersSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<TriggersSharedState> {
        &self.shared
    }

    fn tab_is_interactive(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_TRIGGERS)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn flush_system_notifications(&self, cx: &App) {
        for notif in self.shared.drain_pending_notifications() {
            cx.show_system_notification(SystemNotification {
                tag: SharedString::from(notif.tag),
                title: SharedString::from(notif.title),
                body: SharedString::from(notif.body),
                actions: Vec::new(),
            });
        }
    }

    /// Pure message handler callable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: TriggersMessage) -> Vec<HostAction> {
        let mut persist_and_rebuild = false;
        let mut refresh_env = false;

        {
            let mut guard = self.shared.write();
            match msg {
                TriggersMessage::FlushNotifications => {
                    return vec![HostAction::NotifyPluginUi];
                }
                TriggersMessage::SetMasterEnabled(enabled) => {
                    guard.config.enabled = enabled;
                    persist_and_rebuild = true;
                }
                TriggersMessage::AddRule => {
                    let rule = TriggerRule {
                        id: format!("custom.{}", Uuid::new_v4().simple()),
                        name: "Custom Trigger".to_string(),
                        enabled: true,
                        match_mode: TriggerMatchMode::Regex,
                        pattern: String::new(),
                        prefilter_keyword: None,
                        case_insensitive: false,
                        scope: TriggerScope::Global,
                        action: TriggerAction::default_for_kind(TriggerActionKind::Notify),
                        guardrails: TriggerGuardrails::for_passive_action(),
                        stop_on_match: false,
                    };
                    let rid = rule.id.clone();
                    let editor = TriggerRuleEditor::from_rule(&rule);
                    guard.config.rules.push(rule);
                    guard.expanded_rule_id = Some(rid);
                    guard.editor = Some(editor);
                    guard.focused_field = Some(TriggerEditField::RulePattern);
                    persist_and_rebuild = true;
                }
                TriggersMessage::DeleteRule(rule_id) => {
                    guard.config.rules.retain(|r| r.id != rule_id);
                    if guard.expanded_rule_id.as_deref() == Some(rule_id.as_str()) {
                        guard.expanded_rule_id = None;
                        guard.editor = None;
                        guard.focused_field = None;
                    }
                    persist_and_rebuild = true;
                }
                TriggersMessage::ToggleRuleEnabled(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.enabled = !r.enabled;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::MoveRuleUp(rule_id) => {
                    if let Some(pos) = guard.config.rules.iter().position(|r| r.id == rule_id)
                        && pos > 0
                    {
                        guard.config.rules.swap(pos, pos - 1);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::MoveRuleDown(rule_id) => {
                    if let Some(pos) = guard.config.rules.iter().position(|r| r.id == rule_id)
                        && pos + 1 < guard.config.rules.len()
                    {
                        guard.config.rules.swap(pos, pos + 1);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleExpandRule(rule_id) => {
                    if guard.expanded_rule_id.as_deref() == Some(rule_id.as_str()) {
                        guard.expanded_rule_id = None;
                        guard.editor = None;
                        guard.focused_field = None;
                    } else if let Some(rule) =
                        guard.config.rules.iter().find(|r| r.id == rule_id).cloned()
                    {
                        guard.editor = Some(TriggerRuleEditor::from_rule(&rule));
                        guard.expanded_rule_id = Some(rule_id);
                        guard.focused_field = Some(TriggerEditField::RuleName);
                    }
                }
                TriggersMessage::SetRuleMatchMode { rule_id, mode } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.match_mode = mode;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleRuleCaseInsensitive(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.case_insensitive = !r.case_insensitive;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetRuleScopeKind { rule_id, kind } => {
                    let scope_text = guard
                        .editor
                        .as_ref()
                        .filter(|ed| ed.rule_id == rule_id)
                        .map_or_default(|ed| ed.scope_patterns.text().to_string());
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.scope = match kind {
                            TriggerScopeKind::Global => TriggerScope::Global,
                            TriggerScopeKind::RemoteOnly => TriggerScope::RemoteOnly,
                            TriggerScopeKind::Scoped => TriggerScope::Scoped {
                                patterns: parse_csv_patterns(&scope_text),
                            },
                        };
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetRuleActionKind { rule_id, kind } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && r.action.kind() != kind
                    {
                        r.action = TriggerAction::default_for_kind(kind);
                        if kind == TriggerActionKind::SendText {
                            r.guardrails = r.guardrails.clamped(true);
                        }
                        let updated = r.clone();
                        if guard.expanded_rule_id.as_deref() == Some(rule_id.as_str()) {
                            guard.editor = Some(TriggerRuleEditor::from_rule(&updated));
                        }
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleSendAppendNewline(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::SendText { append_newline, .. } = &mut r.action
                    {
                        *append_newline = !*append_newline;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleSendMaskInLog(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::SendText { mask_in_log, .. } = &mut r.action
                    {
                        *mask_in_log = !*mask_in_log;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetNotifyUrgency { rule_id, urgency } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::Notify { urgency: u, .. } = &mut r.action
                    {
                        *u = urgency;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetBadgeColor { rule_id, color_hex } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightBadge { color_hex: hex, .. } = &mut r.action
                    {
                        *hex = color_hex;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetBadgeTtl { rule_id, ttl_ms } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightBadge { ttl_ms: ttl, .. } = &mut r.action
                    {
                        *ttl = ttl_ms.clamp(MIN_BADGE_TTL_MS, MAX_BADGE_TTL_MS);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetEnvPreset { rule_id, preset_id } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::OverrideEnvPreset { preset_id: pid } = &mut r.action
                    {
                        *pid = preset_id;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetLogMode { rule_id, mode } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::ToggleSessionLogging { mode: m } = &mut r.action
                    {
                        *m = mode;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::AdjustCooldown { rule_id, delta_ms } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.guardrails.cooldown_ms = r
                            .guardrails
                            .cooldown_ms
                            .saturating_add_signed(delta_ms)
                            .min(MAX_COOLDOWN_MS);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::AdjustMaxPerMin { rule_id, delta } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.guardrails.max_per_minute = r
                            .guardrails
                            .max_per_minute
                            .saturating_add_signed(delta)
                            .clamp(1, MAX_PER_MINUTE_CAP);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::AdjustMaxConsecutive { rule_id, delta } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        let min_val = u32::from(r.action.is_send_text());
                        r.guardrails.max_consecutive_auto_sends = r
                            .guardrails
                            .max_consecutive_auto_sends
                            .saturating_add_signed(delta)
                            .clamp(min_val, MAX_CONSECUTIVE_CAP);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleFireOnce(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.guardrails.fire_once = !r.guardrails.fire_once;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleStopOnMatch(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id) {
                        r.stop_on_match = !r.stop_on_match;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::FocusField(field) => {
                    guard.focused_field = field;
                }
                TriggersMessage::SetFieldSelection {
                    field,
                    anchor,
                    cursor,
                } => {
                    guard.focused_field = Some(field);
                    match field {
                        TriggerEditField::TesterLine => {
                            guard.tester_line.set_selection(anchor, cursor);
                        }
                        TriggerEditField::TesterHost => {
                            guard.tester_host.set_selection(anchor, cursor);
                        }
                        other => {
                            if let Some(ed) = guard.editor.as_mut()
                                && let Some(edit) = ed.edit_for_mut(other)
                            {
                                edit.set_selection(anchor, cursor);
                            }
                        }
                    }
                }
                TriggersMessage::RunRuleTester => {
                    let line = guard.tester_line.text().to_string();
                    let host = guard.tester_host.text().to_string();
                    drop(guard);
                    let results = self.shared.test_sample_line(&line, &host);
                    let mut guard = self.shared.write();
                    guard.tester_results = results;
                    guard.tester_ran = true;
                    return vec![HostAction::NotifyPluginUi];
                }
                TriggersMessage::ResetGuardrails => {
                    guard.guardrails.reset_all();
                    guard.session_env_overrides.clear();
                    guard.session_badges.clear();
                    self.shared.clear_pending_auto_sends();
                    refresh_env = true;
                }
                TriggersMessage::ClearAuditLog => {
                    guard.audit_log.clear();
                }
                TriggersMessage::ResetDefaults => {
                    guard.config = TriggersConfig::default();
                    guard.expanded_rule_id = None;
                    guard.editor = None;
                    guard.focused_field = None;
                    persist_and_rebuild = true;
                }
                TriggersMessage::DismissToast(sid) => {
                    guard.session_toasts.remove(&sid);
                }
            }
        }

        let mut actions = Vec::new();
        if persist_and_rebuild {
            self.shared.rebuild_engine();
            let save = ACTIONS.save_config(self.shared.read().config.to_toml());
            actions.push(save);
        }
        if refresh_env {
            actions.push(HostAction::RefreshEnvironment);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn sync_editor_into_rule_and_save(&self) -> Vec<HostAction> {
        {
            let mut guard = self.shared.write();
            let snapshot = guard.editor.clone();
            if let Some(ed) = snapshot
                && let Some(rule) = guard.config.rules.iter_mut().find(|r| r.id == ed.rule_id)
            {
                ed.apply_to_rule(rule);
            }
        }
        self.shared.rebuild_engine();
        let save = ACTIONS.save_config(self.shared.read().config.to_toml());
        vec![save, HostAction::NotifyPluginUi]
    }
}

impl UiPlugin for TriggersUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    /// Lower numeric priority than `pawsh.env_isolation` (35) so active trigger-driven
    /// environment isolation overrides take precedence while returning `None` for all
    /// non-overridden sessions.
    fn priority(&self) -> i32 {
        20
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            self.shared.activate_with(config);
        }
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.shared.deactivate();
        vec![HostAction::RefreshEnvironment, HostAction::NotifyPluginUi]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<TriggersMessage>() else {
            return Vec::new();
        };
        if matches!(*msg, TriggersMessage::FlushNotifications) {
            self.flush_system_notifications(cx);
            return vec![HostAction::NotifyPluginUi];
        }
        self.process_message(*msg)
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::tab_is_interactive(view)
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.read().pending_notifications.is_empty() {
            self.flush_system_notifications(cx);
        }
        if matches!(event, HostEvent::LocaleChanged(_)) {
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_OPEN_MANAGER => vec![HostAction::open_settings_tab(TAB_TRIGGERS)],
            CMD_TOGGLE_ENABLED => {
                let next = !self.shared.read().config.enabled;
                self.process_message(TriggersMessage::SetMasterEnabled(next))
            }
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let field = self.shared.read().focused_field?;

        if is_escape_key(keystroke) {
            self.shared.write().focused_field = None;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if FormKeyDispatch::is_submit_key(keystroke)
            && matches!(
                field,
                TriggerEditField::TesterLine | TriggerEditField::TesterHost
            )
        {
            return Some(self.process_message(TriggersMessage::RunRuleTester));
        }

        let outcome = {
            let mut guard = self.shared.write();
            let edit = match field {
                TriggerEditField::TesterLine => &mut guard.tester_line,
                TriggerEditField::TesterHost => &mut guard.tester_host,
                other => guard.editor.as_mut()?.edit_for_mut(other)?,
            };
            edit.handle_keystroke(keystroke, cx, false)
        };

        match outcome {
            TextEditOutcome::TextChanged => {
                if matches!(
                    field,
                    TriggerEditField::TesterLine | TriggerEditField::TesterHost
                ) {
                    Some(self.process_message(TriggersMessage::RunRuleTester))
                } else {
                    Some(self.sync_editor_into_rule_and_save())
                }
            }
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => None,
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let guard = self.shared.read();
        let field = guard.focused_field?;
        let edit = match field {
            TriggerEditField::TesterLine => &guard.tester_line,
            TriggerEditField::TesterHost => &guard.tester_host,
            other => guard.editor.as_ref()?.edit_for(other)?,
        };
        Some(FormKeyDispatch::handle_copy(edit, false))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::tab_is_interactive(view) {
            return None;
        }
        let field = self.shared.read().focused_field?;
        let changed = {
            let mut guard = self.shared.write();
            let edit = match field {
                TriggerEditField::TesterLine => &mut guard.tester_line,
                TriggerEditField::TesterHost => &mut guard.tester_host,
                other => guard.editor.as_mut()?.edit_for_mut(other)?,
            };
            FormKeyDispatch::handle_paste(edit, text)
        };
        if !changed {
            return Some(Vec::new());
        }
        if matches!(
            field,
            TriggerEditField::TesterLine | TriggerEditField::TesterHost
        ) {
            Some(self.process_message(TriggersMessage::RunRuleTester))
        } else {
            Some(self.sync_editor_into_rule_and_save())
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_TRIGGERS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: TriggersKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Zap.asset_path().to_string()),
            priority: 48,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionRules.key()).with_keywords([
                TriggersKey::ActionAddRule.key(),
                TriggersKey::FieldPattern.key(),
                TriggersKey::FieldActionType.key(),
                TriggersKey::FieldSendText.key(),
                TriggersKey::FieldNotifyTitle.key(),
                TriggersKey::FieldBadgeText.key(),
                TriggersKey::FieldEnvPreset.key(),
                TriggersKey::FieldGuardrails.key(),
                TriggersKey::FieldCooldownMs.key(),
                "trigger",
                "automation",
                "regex",
            ]),
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionTester.key()),
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionAudit.key()),
        ];
        if let Some(rt) = self.shared.try_read() {
            for rule in &rt.config.rules {
                items.push(
                    SettingsSearchItem::new(TAB_TRIGGERS, rule.name.clone())
                        .with_section(TriggersKey::SectionRules.key())
                        .with_keyword(rule.pattern.clone()),
                );
            }
        }
        items
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TRIGGERS || !self.shared.is_active() {
            return None;
        }
        Some(settings_tab::render_triggers_tab(&self.shared, view, sink))
    }

    fn render_tab_badge(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        if !self.shared.is_active() {
            return None;
        }
        if self.shared.take_env_policy_dirty() {
            self.shared.sync_env_policy(view.services);
        }
        let sid = tab.focused_session_id?;
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let badge = self.shared.active_badge_for(sid, now_ms)?;
        let bg = rgb_to_hsla(badge.color, 1.0);
        let fg = contrast_fg_for(bg);

        Some(
            div()
                .max_w(ui_rem(140.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .px(ui_rem(5.0))
                .py(ui_rem(1.0))
                .rounded(ui_rem(4.0))
                .bg(bg)
                .text_color(fg)
                .text_size(ui_rem(9.5))
                .font_weight(FontWeight::BOLD)
                .flex_shrink_0()
                .child(badge.label)
                .into_any_element(),
        )
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if !self.shared.is_active() {
            return Vec::new();
        }
        if self.shared.take_env_policy_dirty() {
            self.shared.sync_env_policy(view.services);
        }
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let mut elements = Vec::new();
        let inset_right = ctx.scrollbar_inset_px + 10.0;

        // 1. Temporary highlight border + top-right pill badge (with TTL)
        if let Some(badge) = self.shared.active_badge_for(ctx.session_id, now_ms) {
            let color = rgb_to_hsla(badge.color, 1.0);
            let fg = contrast_fg_for(color);
            let mut border_color = color;
            border_color.a = 0.72;
            elements.push(
                div()
                    .absolute()
                    .inset_0()
                    .border_2()
                    .border_color(border_color)
                    .rounded(px(4.0))
                    .child(
                        div()
                            .absolute()
                            .top(px(8.0))
                            .right(px(inset_right))
                            .max_w(ui_rem(140.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .truncate()
                            .px(ui_rem(7.0))
                            .py(ui_rem(2.0))
                            .rounded(ui_rem(5.0))
                            .bg(color)
                            .text_color(fg)
                            .text_size(ui_rem(10.5))
                            .font_weight(FontWeight::BOLD)
                            .child(badge.label),
                    )
                    .into_any_element(),
            );
        }

        // 2. Transient trigger notification toast banner (bottom-right)
        if let Some(toast) = self.shared.active_toast_for(ctx.session_id, now_ms) {
            let ct = &view.theme.components;
            let motion = view.effective_motion();
            let tone = match toast.urgency {
                NotificationUrgency::Critical => Tone::Danger,
                NotificationUrgency::Normal => Tone::Accent,
                NotificationUrgency::Low => Tone::Neutral,
            };
            let total = toast
                .expires_at_ms
                .saturating_sub(toast.created_at_ms)
                .max(1);
            let remaining = toast.expires_at_ms.saturating_sub(now_ms);
            let progress = (remaining as f32 / total as f32).clamp(0.0, 1.0);
            let dismiss_sink = Rc::clone(sink);
            let sid = ctx.session_id;
            let pane_metrics =
                ViewportScaleMetrics::new(ctx.pane_bounds.size, view.viewport_metrics().scale);
            let toast_max_w = if pane_metrics.viewport_width_px() > 40.0 {
                pane_metrics.clamp_width_px(320.0, 180.0, 320.0, inset_right + 16.0)
            } else {
                pane_metrics.scale.to_px(320.0)
            };
            elements.push(
                div()
                    .absolute()
                    .bottom(px(12.0))
                    .right(px(inset_right))
                    .w(toast_max_w)
                    .child(
                        Toast::new(
                            SharedString::from(format!("trig-toast-{}", toast.tag)),
                            format!("{}: {}", toast.title, toast.body),
                            ct,
                        )
                        .tone(tone)
                        .full_width(true)
                        .progress(progress)
                        .close_icon(IconName::Close)
                        .motion(motion)
                        .on_dismiss(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(TriggersMessage::DismissToast(sid)),
                                window,
                                cx,
                            );
                        }),
                    )
                    .into_any_element(),
            );
        }

        elements
    }

    fn resolve_environment_style(&self, _target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
        // Trigger-driven overrides are strictly session-scoped so they never leak to sibling tabs.
        None
    }

    fn resolve_environment_style_for_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if !self.shared.is_active() {
            return None;
        }
        self.shared.resolve_session_env_style(session_id, target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{Locale, SessionId};
    use pawsh_plugin_api::{
        KeybindingPlatform, KeybindingsConfig, ObserverInterest, PluginHost, PluginsConfig,
        TerminalInputKind, TerminalLineEvent,
    };
    use std::path::PathBuf;

    #[test]
    fn plugin_lifecycle_registers_observer_commands_sync_and_deduplicates_dispatch() {
        let (domain, ui) = create_plugin();
        assert_eq!(ui.id().as_str(), PLUGIN_ID);
        assert_eq!(ui.capabilities(), CAPABILITIES);

        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register triggers");

        // Verify EN + zh-CN i18n
        assert_eq!(host.i18n().t("triggers.tab.title"), "Output Triggers");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("triggers.tab.title"), "输出触发器");
        host.i18n().set_locale(Locale::En);

        host.activate_configured(&PluginsConfig::default(), &PathBuf::from("/tmp"));
        assert!(host.is_active(&id));
        assert!(host.wants_line_output());
        assert_eq!(host.output_observers().interest(), ObserverInterest::LINE);
        assert_eq!(host.output_observers().len(), 1);
        assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_some());

        // Commands & zero shortcut conflicts
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_MANAGER))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_ENABLED))
                .is_some()
        );
        let overrides = KeybindingsConfig::new();
        for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
            let conflicts = host
                .commands()
                .detect_keybinding_conflicts(&overrides, &[], platform);
            assert!(
                conflicts.is_empty(),
                "conflicts on {platform:?}: {conflicts:?}"
            );
        }

        // Dispatching a line via PluginHost::dispatch_line_output (which triggers BOTH
        // TerminalOutputObserver AND on_host_event) must fire the matching rule ONCE, not twice!
        let sid = SessionId::new();
        let target = SessionTarget::local_default();
        host.dispatch_host_event(&HostEvent::SessionOpened {
            session_id: sid,
            target,
        });
        let ev = TerminalLineEvent::new_bounded(
            sid,
            None,
            1,
            "[sudo] password for alice:",
            None,
            10_000,
        );
        let actions = host.dispatch_line_output(&ev);
        let notify_flushes = actions
            .iter()
            .filter(|a| matches!(a, HostAction::PluginMessage { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID))
            .count();
        assert_eq!(
            notify_flushes, 1,
            "line must be evaluated exactly once across observer + ON_LINE_OUTPUT"
        );

        // Disabling triggers via config drops ObserverInterest dynamically to EMPTY.
        let disabled_cfg = TriggersConfig {
            enabled: false,
            rules: Vec::new(),
        };
        host.notify_config_changed(&id, &disabled_cfg.to_toml());
        assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
        assert!(!host.wants_line_output());

        // Deactivate purges everything cleanly
        host.deactivate_plugin(&id).expect("deactivate");
        assert!(!host.is_active(&id));
        assert!(host.output_observers().is_empty());
        assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_none());
        assert!(host.hook_mask().is_empty());
    }

    #[test]
    fn all_five_trigger_actions_and_loop_guardrails_work_end_to_end() {
        let shared = Arc::new(TriggersSharedState::new());
        let mut plugin = TriggersPlugin::with_shared(Arc::clone(&shared));
        let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
        shared.activate_with(None);

        shared.apply_config(TriggersConfig {
            enabled: true,
            rules: vec![
                TriggerRule {
                    id: "act-send".to_string(),
                    name: "Expect Confirm".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Regex,
                    pattern: r"Confirm (?P<token>[A-Z0-9]+)\?".to_string(),
                    prefilter_keyword: Some("Confirm".to_string()),
                    case_insensitive: false,
                    scope: TriggerScope::Scoped {
                        patterns: vec!["lab-*".to_string()],
                    },
                    action: TriggerAction::SendText {
                        text: "${token}\\r".to_string(),
                        append_newline: false,
                        mask_in_log: false,
                    },
                    guardrails: TriggerGuardrails {
                        cooldown_ms: 0,
                        max_per_minute: 10,
                        max_consecutive_auto_sends: 2,
                        fire_once: false,
                    },
                    stop_on_match: false,
                },
                TriggerRule {
                    id: "act-notify".to_string(),
                    name: "Build Done".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Regex,
                    pattern: r"BUILD (\w+)".to_string(),
                    prefilter_keyword: Some("BUILD".to_string()),
                    case_insensitive: false,
                    scope: TriggerScope::Global,
                    action: TriggerAction::Notify {
                        title_template: "Build $1".to_string(),
                        body_template: "Line: $0".to_string(),
                        urgency: NotificationUrgency::Critical,
                    },
                    guardrails: TriggerGuardrails::for_passive_action(),
                    stop_on_match: false,
                },
                TriggerRule {
                    id: "act-badge".to_string(),
                    name: "Alert Badge".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Keyword,
                    pattern: "PANIC".to_string(),
                    prefilter_keyword: None,
                    case_insensitive: false,
                    scope: TriggerScope::Global,
                    action: TriggerAction::HighlightBadge {
                        badge_text: "PANIC".to_string(),
                        color_hex: "#EF4444".to_string(),
                        ttl_ms: 5_000,
                    },
                    guardrails: TriggerGuardrails::for_passive_action(),
                    stop_on_match: false,
                },
                TriggerRule {
                    id: "act-env".to_string(),
                    name: "Env Switch".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Keyword,
                    pattern: "WELCOME TO PRODUCTION".to_string(),
                    prefilter_keyword: None,
                    case_insensitive: true,
                    scope: TriggerScope::Global,
                    action: TriggerAction::OverrideEnvPreset {
                        preset_id: "prod".to_string(),
                    },
                    guardrails: TriggerGuardrails {
                        fire_once: true,
                        ..TriggerGuardrails::for_passive_action()
                    },
                    stop_on_match: false,
                },
                TriggerRule {
                    id: "act-log".to_string(),
                    name: "Auto Record".to_string(),
                    enabled: true,
                    match_mode: TriggerMatchMode::Keyword,
                    pattern: "START_DEPLOY".to_string(),
                    prefilter_keyword: None,
                    case_insensitive: false,
                    scope: TriggerScope::Global,
                    action: TriggerAction::ToggleSessionLogging {
                        mode: SessionLogActionMode::Start,
                    },
                    guardrails: TriggerGuardrails::for_passive_action(),
                    stop_on_match: false,
                },
            ],
        });

        let sid = SessionId::new();
        let target = SessionTarget::custom(
            "ssh",
            "lab-node-1",
            &serde_json::json!({ "host": "lab-node-1" }),
        )
        .unwrap();
        plugin.on_host_event(&HostEvent::SessionOpened {
            session_id: sid,
            target: target.clone(),
        });

        // 1. SendText with capture substitution & max_consecutive_auto_sends = 2
        let a1 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            1,
            "Confirm ABC123?",
            None,
            1_000,
        ));
        assert!(a1.iter().any(|a| matches!(
            a,
            HostAction::SendSessionInput { session_id, bytes } if *session_id == sid && bytes == b"ABC123\r"
        )));
        let a2 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            2,
            "Confirm DEF456?",
            None,
            2_000,
        ));
        assert!(a2.iter().any(|a| matches!(
            a,
            HostAction::SendSessionInput { bytes, .. } if bytes == b"DEF456\r"
        )));
        // 3rd consecutive auto-send without user input is SUPPRESSED!
        let a3 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            3,
            "Confirm GHI789?",
            None,
            3_000,
        ));
        assert!(
            !a3.iter()
                .any(|a| matches!(a, HostAction::SendSessionInput { .. })),
            "3rd consecutive auto-send must be blocked by guardrail"
        );
        // User input resets consecutive auto-send counter!
        plugin.on_host_event(&HostEvent::TerminalInputActivity {
            session_id: sid,
            pane_id: pawsh_core::PaneId::new(),
            kind: TerminalInputKind::Text,
        });
        let a4 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            4,
            "Confirm OK99?",
            None,
            4_000,
        ));
        assert!(a4.iter().any(|a| matches!(
            a,
            HostAction::SendSessionInput { bytes, .. } if bytes == b"OK99\r"
        )));

        // 2. Desktop Notification
        let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            5,
            "BUILD FAILED",
            None,
            5_000,
        ));
        let pending = shared.drain_pending_notifications();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].title, "Build FAILED");
        assert_eq!(pending[0].urgency, NotificationUrgency::Critical);

        // 3. Temporary Highlight Badge with TTL
        let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            6,
            "thread panicked: PANIC!",
            None,
            6_000,
        ));
        assert_eq!(shared.active_badge_for(sid, 7_000).unwrap().label, "PANIC");
        assert!(shared.active_badge_for(sid, 12_000).is_none());

        // 4. Environment Isolation Override
        let env_actions = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            7,
            "welcome to production cluster",
            None,
            8_000,
        ));
        assert!(
            env_actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert_eq!(
            ui.resolve_environment_style_for_session(sid, &target)
                .unwrap()
                .id,
            "prod"
        );

        // 5. Toggle Session Logging cooperating with pawsh.recorder
        let log_actions = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
            sid,
            None,
            8,
            "=== START_DEPLOY ===",
            None,
            9_000,
        ));
        assert!(log_actions.iter().any(|a| matches!(
            a,
            HostAction::InvokeCommand(cmd) if cmd.as_str() == "pawsh.recorder.start"
        )));

        // Live rule tester works without mutating guardrails
        let before_fired = shared.guardrail_status().total_fired;
        let test_hits = shared.test_sample_line("Confirm TEST99?", "lab-node-2");
        assert_eq!(test_hits.len(), 1);
        assert_eq!(test_hits[0].rule_id, "act-send");
        assert_eq!(shared.guardrail_status().total_fired, before_fired);
    }

    #[test]
    fn sync_contributor_roundtrips_trigger_rules() {
        let shared_a = Arc::new(TriggersSharedState::new());
        shared_a.activate_with(None);
        let contrib_a = TriggersSyncContributor::new(Arc::clone(&shared_a));
        assert_eq!(contrib_a.descriptor().scope_id, SYNC_SCOPE_ID);
        let bytes = contrib_a.export_sync_payload().expect("export");

        let shared_b = Arc::new(TriggersSharedState::new());
        shared_b.apply_config(TriggersConfig::empty());
        let contrib_b = TriggersSyncContributor::new(Arc::clone(&shared_b));
        let actions = contrib_b.import_sync_payload(&bytes).expect("import");
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(
            shared_b.read().config.rules.len(),
            shared_a.read().config.rules.len()
        );
    }

    #[test]
    fn ui_messages_support_rule_crud_reordering_guardrail_tuning_and_toggle_logging_cmd() {
        assert_eq!(
            SessionLogActionMode::Toggle.recorder_command_id(),
            "pawsh.recorder.toggle_recording"
        );

        let shared = Arc::new(TriggersSharedState::new());
        shared.activate_with(None);
        let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));

        let initial_len = shared.read().config.rules.len();
        ui.process_message(TriggersMessage::AddRule);
        assert_eq!(shared.read().config.rules.len(), initial_len + 1);
        let added_id = shared.read().config.rules.last().unwrap().id.clone();

        // Move newly added rule up one slot
        ui.process_message(TriggersMessage::MoveRuleUp(added_id.clone()));
        assert_eq!(shared.read().config.rules[initial_len - 1].id, added_id);

        // Switch action to SendText -> enforces >= 1 consecutive cap
        ui.process_message(TriggersMessage::SetRuleActionKind {
            rule_id: added_id.clone(),
            kind: TriggerActionKind::SendText,
        });
        ui.process_message(TriggersMessage::AdjustMaxConsecutive {
            rule_id: added_id.clone(),
            delta: -100,
        });
        let rule_after = shared
            .read()
            .config
            .rules
            .iter()
            .find(|r| r.id == added_id)
            .unwrap()
            .clone();
        assert_eq!(rule_after.guardrails.max_consecutive_auto_sends, 1);

        // Toggle fire-once & disable & delete
        ui.process_message(TriggersMessage::ToggleFireOnce(added_id.clone()));
        ui.process_message(TriggersMessage::ToggleRuleEnabled(added_id.clone()));
        ui.process_message(TriggersMessage::DeleteRule(added_id));
        assert_eq!(shared.read().config.rules.len(), initial_len);
    }

    #[test]
    fn smart_prod_banner_avoids_local_false_positives_and_scopes_overrides_per_session() {
        struct PolicyStub {
            enabled: bool,
        }
        impl EnvironmentStylePolicy for PolicyStub {
            fn resolve_override_preset(
                &self,
                preset_id: &str,
                _target: &SessionTarget,
            ) -> Option<EnvironmentVisualStyle> {
                if !self.enabled {
                    return None;
                }
                let mut s = resolve_preset_style(preset_id);
                s.watermark_text = None;
                Some(s)
            }
        }

        let shared = Arc::new(TriggersSharedState::new());
        let mut plugin = TriggersPlugin::with_shared(Arc::clone(&shared));
        let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
        shared.activate_with(None);

        let local_target = SessionTarget::local_default();
        let local_a = SessionId::new();
        let local_b = SessionId::new();
        plugin.on_host_event(&HostEvent::SessionOpened {
            session_id: local_a,
            target: local_target.clone(),
        });
        plugin.on_host_event(&HostEvent::SessionOpened {
            session_id: local_b,
            target: local_target.clone(),
        });

        // 1. Plain local shell must NOT trigger builtin.env.prod_banner even on banner-like text
        let local_lines = [
            "production",
            "PROD-DB",
            "Creating an optimized production build",
            "WARNING: This is a development server. Do not use it in a production deployment.",
            "*** WARNING: PRODUCTION ENVIRONMENT ***",
        ];
        for (i, line) in local_lines.iter().enumerate() {
            let ev = TerminalLineEvent::new_bounded(
                local_a,
                None,
                i as u64 + 1,
                line,
                None,
                1_000 + i as u64,
            );
            let actions = shared.evaluate_line_event(&ev);
            assert!(
                !actions
                    .iter()
                    .any(|a| matches!(a, HostAction::RefreshEnvironment)),
                "local line `{line}` must not trigger prod isolation"
            );
            assert!(
                ui.resolve_environment_style_for_session(local_a, &local_target)
                    .is_none()
            );
        }

        // 2. Remote SSH session ignores ordinary prose/dev warnings but detects real MOTD banners
        let ssh_target =
            SessionTarget::custom("ssh", "app-01", &serde_json::json!({ "host": "10.0.0.9" }))
                .unwrap();
        let ssh_a = SessionId::new();
        let ssh_b = SessionId::new();
        plugin.on_host_event(&HostEvent::SessionOpened {
            session_id: ssh_a,
            target: ssh_target.clone(),
        });
        plugin.on_host_event(&HostEvent::SessionOpened {
            session_id: ssh_b,
            target: ssh_target.clone(),
        });

        for (i, benign) in [
            "Creating an optimized production build",
            "WARNING: Do not use in production!",
            "NODE_ENV=production",
            "// PRODUCTION ENVIRONMENT",
        ]
        .iter()
        .enumerate()
        {
            let ev = TerminalLineEvent::new_bounded(
                ssh_a,
                None,
                i as u64 + 1,
                benign,
                None,
                2_000 + i as u64,
            );
            let actions = shared.evaluate_line_event(&ev);
            assert!(
                !actions
                    .iter()
                    .any(|a| matches!(a, HostAction::RefreshEnvironment)),
                "benign remote line `{benign}` must not trigger prod isolation"
            );
        }

        // Alt-screen TUI line must NOT trigger OR consume fire_once
        let mut alt_ev = TerminalLineEvent::new_bounded(
            ssh_a,
            None,
            10,
            "*** WARNING: PRODUCTION ENVIRONMENT ***",
            None,
            3_000,
        );
        alt_ev.in_alt_screen = true;
        assert!(
            !shared
                .evaluate_line_event(&alt_ev)
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert!(
            ui.resolve_environment_style_for_session(ssh_a, &ssh_target)
                .is_none()
        );

        // Real banner on primary screen fires on ssh_a ONLY (ssh_b sharing same target stays clean!)
        for (i, banner) in [
            "*** WARNING: PRODUCTION ENVIRONMENT ***",
            "WELCOME TO PROD-CLUSTER",
            "| ENVIRONMENT: PRODUCTION |",
            "[PROD-DB]",
        ]
        .iter()
        .enumerate()
        {
            let sid = SessionId::new();
            plugin.on_host_event(&HostEvent::SessionOpened {
                session_id: sid,
                target: ssh_target.clone(),
            });
            let ev = TerminalLineEvent::new_bounded(
                sid,
                None,
                i as u64 + 1,
                banner,
                None,
                4_000 + i as u64,
            );
            assert!(
                shared
                    .evaluate_line_event(&ev)
                    .iter()
                    .any(|a| matches!(a, HostAction::RefreshEnvironment)),
                "expected banner `{banner}` to trigger prod"
            );
            assert_eq!(
                ui.resolve_environment_style_for_session(sid, &ssh_target)
                    .map(|s| s.id),
                Some("prod".to_string())
            );
        }
        assert!(
            ui.resolve_environment_style_for_session(ssh_b, &ssh_target)
                .is_none()
        );

        // 3. Nested SSH inside a local shell enables RemoteOnly banner detection & auto-reverts on exit
        plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: local_a,
            command: Some("ssh 10.99.0.10".to_string()),
        });
        let ev_nested = TerminalLineEvent::new_bounded(
            local_a,
            None,
            50,
            "WELCOME TO PROD-CLUSTER",
            None,
            5_000,
        );
        assert!(
            shared
                .evaluate_line_event(&ev_nested)
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert_eq!(
            ui.resolve_environment_style_for_session(local_a, &local_target)
                .map(|s| s.id),
            Some("prod".to_string())
        );
        // Sibling local session sharing identical SessionTarget is unaffected
        assert!(
            ui.resolve_environment_style_for_session(local_b, &local_target)
                .is_none()
        );

        // Exiting SSH reverts AND clears fire_once so a second SSH in the same tab detects again
        let revert = plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: local_a,
            command: None,
        });
        assert!(
            revert
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );
        assert!(
            ui.resolve_environment_style_for_session(local_a, &local_target)
                .is_none()
        );

        plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
            session_id: local_a,
            command: Some("ssh 10.99.0.10".to_string()),
        });
        let ev_nested_2 = TerminalLineEvent::new_bounded(
            local_a,
            None,
            51,
            "*** WARNING: PRODUCTION ENVIRONMENT ***",
            None,
            12_000,
        );
        assert!(
            shared
                .evaluate_line_event(&ev_nested_2)
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment))
        );

        // 4. Legacy config auto-migration upgrades old global rule while leaving custom rules intact
        let legacy_toml = toml::toml! {
            enabled = true
            [[rules]]
            id = "builtin.env.prod_banner"
            name = "Production Banner Auto-Isolation"
            enabled = true
            match_mode = "regex"
            pattern = "(?i)\\b(?:PRODUCTION|PROD-CLUSTER|PROD-DB)\\b"
            case_insensitive = true
            scope = { type = "global" }
            action = { kind = "override_env_preset", preset_id = "prod" }
            [[rules]]
            id = "custom.keep"
            name = "Custom Keep"
            enabled = true
            match_mode = "keyword"
            pattern = "PRODUCTION"
            case_insensitive = true
            scope = { type = "global" }
            action = { kind = "override_env_preset", preset_id = "prod" }
        };
        let migrated = TriggersConfig::from_toml(Some(&toml::Value::Table(legacy_toml)));
        assert_eq!(migrated.rules[0].scope, TriggerScope::RemoteOnly);
        assert_eq!(migrated.rules[0].pattern, SMART_BUILTIN_PROD_BANNER_PATTERN);
        assert_eq!(migrated.rules[1].scope, TriggerScope::Global);
        assert_eq!(migrated.rules[1].pattern, "PRODUCTION");

        // 5. EnvironmentStylePolicy enforces disabled env_isolation & layer toggles
        shared.set_env_policy(Some(Arc::new(PolicyStub { enabled: true })));
        assert!(
            ui.resolve_environment_style_for_session(local_a, &local_target)
                .unwrap()
                .watermark_text
                .is_none()
        );
        shared.set_env_policy(Some(Arc::new(PolicyStub { enabled: false })));
        assert!(
            ui.resolve_environment_style_for_session(local_a, &local_target)
                .is_none()
        );
    }
}
