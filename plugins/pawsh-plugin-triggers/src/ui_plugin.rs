//! GPUI 0.3 UI companion plugin (`TriggersUiPlugin`) for `pawsh.triggers`.

use crate::captured_output::{
    render_captured_output_panel, render_captured_output_titlebar_button,
};
use crate::engine::{
    TriggerAction, TriggerActionKind, TriggerMatchMode, TriggerRule, TriggerScope, TriggerScopeKind,
};
use crate::guardrails::{
    MAX_CONSECUTIVE_CAP, MAX_COOLDOWN_MS, MAX_PER_MINUTE_CAP, TriggerGuardrails,
};
use crate::highlight_overlay::{compute_highlight_frame_geometry, render_highlight_overlay};
use crate::i18n::TriggersKey;
use crate::script_action::{
    MAX_SCRIPT_TIMEOUT_MS, MIN_SCRIPT_TIMEOUT_MS, execute_confirmed_script,
};
use crate::settings_tab;
use crate::state::{
    MAX_BADGE_TTL_MS, MIN_BADGE_TTL_MS, TriggerAuditEntry, TriggerEditField, TriggerFireOutcome,
    TriggerRuleEditor, TriggersConfig, TriggersMessage, TriggersSharedState, parse_csv_patterns,
};
use crate::webhook::{
    MAX_WEBHOOK_DEBOUNCE_MS, MIN_WEBHOOK_DEBOUNCE_MS, WebhookAuthMode, send_webhook_request,
};
use crate::{
    ACTIONS, CAPABILITIES, CMD_OPEN_MANAGER, CMD_TOGGLE_CAPTURED_OUTPUT, CMD_TOGGLE_ENABLED,
    PLUGIN_ID, TAB_TRIGGERS,
};
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, FontWeight, IntoElement, Keystroke, ParentElement,
    SharedString, Styled, SystemNotification, Task, Window, div, px,
};
use pawsh_core::{EnvironmentVisualStyle, PluginId, SessionId, SessionTarget};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, NotificationUrgency, PluginCapabilities,
    SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor, TerminalBarDock,
    TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{Button, ButtonVariant, ControlSize, TextEditOutcome, Toast, Tone};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormKeyDispatch, HostActionSink, IconName, PaneOverlayContext, TabSummary, UiPlugin,
    ViewportScaleMetrics, WorkspaceRenderView, contrast_fg_for, is_escape_key, render_icon,
    rgb_to_hsla,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;
use zeroize::Zeroizing;

/// GPUI 0.3 UI companion plugin for `pawsh.triggers`.
pub struct TriggersUiPlugin {
    shared: Arc<TriggersSharedState>,
    refresh_task: Option<Task<()>>,
}

impl TriggersUiPlugin {
    pub fn with_shared(shared: Arc<TriggersSharedState>) -> Self {
        Self {
            shared,
            refresh_task: None,
        }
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

    fn focused_field_is_mounted(&self, view: &WorkspaceRenderView<'_>) -> bool {
        let Some(field) = self.shared.read().focused_field else {
            return false;
        };
        match view.active_settings_sub_section {
            None => true,
            Some(settings_tab::SUB_TESTER) => matches!(
                field,
                TriggerEditField::TesterLine | TriggerEditField::TesterHost
            ),
            Some(settings_tab::SUB_RULES) => !matches!(
                field,
                TriggerEditField::TesterLine | TriggerEditField::TesterHost
            ),
            Some(_) => false,
        }
    }

    fn captured_search_is_interactive(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let guard = self.shared.read();
        guard.active && guard.captured_output.panel_open && guard.captured_output.search_focused
    }

    /// Handles subscribed host lifecycle events without requiring GPUI window access.
    pub(crate) fn process_host_event(&self, event: &HostEvent) -> Vec<HostAction> {
        if matches!(
            event,
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_)
        ) {
            let mut guard = self.shared.write();
            if guard.captured_output.search_focused {
                guard.captured_output.search_focused = false;
                return vec![HostAction::NotifyPluginUi];
            }
        }
        if matches!(event, HostEvent::LocaleChanged(_)) {
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }

    fn ensure_refresh_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.refresh_task.is_some() || cx.is_test() {
            return;
        }
        let notify = self.shared.ui_notify();
        let rev = self.shared.ui_revision_handle();
        let shared = Arc::clone(&self.shared);
        self.refresh_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let mut last_rev = rev.load(Ordering::Acquire);
            loop {
                let mut fut = std::pin::pin!(notify.notified());
                fut.as_mut().enable();
                if !shared.is_active() {
                    break;
                }
                let cur_rev = rev.load(Ordering::Acquire);
                if cur_rev != last_rev {
                    last_rev = cur_rev;
                    if cx.update(|window, _| window.refresh()).is_err() {
                        break;
                    }
                    continue;
                }
                let now_ms = pawsh_core::time::unix_epoch_ms();
                if let Some(delay) = shared.next_overlay_timer_delay(now_ms) {
                    let timer = cx.background_executor().timer(delay);
                    tokio::select! {
                        biased;
                        () = fut => {}
                        () = timer => {
                            shared.prune_expired_overlays(pawsh_core::time::unix_epoch_ms());
                            if cx.update(|window, _| window.refresh()).is_err() {
                                break;
                            }
                        }
                    }
                } else {
                    fut.await;
                }
            }
        }));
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

    fn spawn_async_webhooks(&self) {
        let requests = self.shared.drain_pending_webhooks();
        if requests.is_empty() {
            return;
        }
        let Some(rt) = self.shared.tokio_handle() else {
            // Surface cleanly if runtime is unavailable (e.g. stripped headless unit test)
            let mut guard = self.shared.write();
            for req in requests {
                guard.record_audit(TriggerAuditEntry {
                    timestamp_ms: pawsh_core::time::unix_epoch_ms(),
                    rule_id: req.payload.rule_id,
                    rule_name: req.payload.trigger_name,
                    session_id: req.session_id,
                    session_label: req.payload.session_title,
                    matched_excerpt: req.payload.line_excerpt,
                    action_summary: "Webhook skipped: async runtime unavailable".to_string(),
                    outcome: TriggerFireOutcome::Fired,
                });
            }
            return;
        };

        for req in requests {
            let shared = Arc::clone(&self.shared);
            rt.spawn(async move {
                let res =
                    send_webhook_request(&req, &shared.webhook_vault, &shared.webhook_limiter)
                        .await;
                let summary = match res {
                    Ok(code) => format!("Webhook HTTP {code} delivered"),
                    Err(err) => {
                        tracing::warn!(
                            rule_id = %req.payload.rule_id,
                            error = %err,
                            "trigger webhook delivery failed"
                        );
                        format!("Webhook error: {err}")
                    }
                };
                {
                    let mut guard = shared.write();
                    guard.record_audit(TriggerAuditEntry {
                        timestamp_ms: pawsh_core::time::unix_epoch_ms(),
                        rule_id: req.payload.rule_id,
                        rule_name: req.payload.trigger_name,
                        session_id: req.session_id,
                        session_label: req.payload.session_title,
                        matched_excerpt: req.payload.line_excerpt,
                        action_summary: summary,
                        outcome: TriggerFireOutcome::Fired,
                    });
                }
                shared.bump_ui_revision();
            });
        }
    }

    fn spawn_confirmed_script(&self, request_id: &str) {
        let Some(pending) = self.shared.take_pending_script_by_id(request_id) else {
            return;
        };
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let shared = Arc::clone(&self.shared);
        let Some(rt) = self.shared.tokio_handle() else {
            self.shared.write().record_audit(TriggerAuditEntry {
                timestamp_ms: now_ms,
                rule_id: pending.rule_id,
                rule_name: pending.rule_name,
                session_id: pending.session_id,
                session_label: pending.session_label,
                matched_excerpt: pending.matched_excerpt,
                action_summary: "RunScript skipped: async runtime unavailable".to_string(),
                outcome: TriggerFireOutcome::Fired,
            });
            self.shared.bump_ui_revision();
            return;
        };
        rt.spawn(async move {
            let summary = match execute_confirmed_script(&pending, now_ms).await {
                Ok(outcome) => {
                    if outcome.timed_out {
                        format!(
                            "RunScript timed out ({}ms): {}",
                            outcome.duration_ms,
                            pending.command_summary()
                        )
                    } else if let Some(err) = outcome.error {
                        format!("RunScript error: {err}")
                    } else {
                        let code = outcome.exit_code.unwrap_or(-1);
                        format!(
                            "RunScript exit {code} ({}ms): {}",
                            outcome.duration_ms,
                            pending.command_summary()
                        )
                    }
                }
                Err(err) => format!("RunScript rejected: {err}"),
            };
            {
                let mut guard = shared.write();
                guard.record_audit(TriggerAuditEntry {
                    timestamp_ms: pawsh_core::time::unix_epoch_ms(),
                    rule_id: pending.rule_id,
                    rule_name: pending.rule_name,
                    session_id: pending.session_id,
                    session_label: pending.session_label,
                    matched_excerpt: pending.matched_excerpt,
                    action_summary: summary,
                    outcome: TriggerFireOutcome::Fired,
                });
            }
            shared.bump_ui_revision();
        });
    }

    fn spawn_keychain_secret_op(&self, rule_id: String, save_secret: Option<Zeroizing<String>>) {
        let shared = Arc::clone(&self.shared);
        let Some(rt) = self.shared.tokio_handle() else {
            self.shared.write().record_audit(TriggerAuditEntry {
                timestamp_ms: pawsh_core::time::unix_epoch_ms(),
                rule_id,
                rule_name: "Webhook Keychain".to_string(),
                session_id: SessionId::new(),
                session_label: "settings".to_string(),
                matched_excerpt: String::new(),
                action_summary: "Keychain secret update failed: async runtime unavailable"
                    .to_string(),
                outcome: TriggerFireOutcome::Fired,
            });
            self.shared.bump_ui_revision();
            return;
        };
        let is_save = save_secret.is_some();
        rt.spawn(async move {
            let res = if let Some(secret) = save_secret {
                shared
                    .webhook_vault
                    .store_secret(&rule_id, secret)
                    .await
                    .map(|()| true)
            } else {
                shared
                    .webhook_vault
                    .delete_secret(&rule_id)
                    .await
                    .map(|()| false)
            };
            match res {
                Ok(present) => {
                    shared.write().webhook_secret_hints.insert(rule_id, present);
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to update webhook secret in OS keychain");
                    let op = if is_save { "save" } else { "delete" };
                    shared.write().record_audit(TriggerAuditEntry {
                        timestamp_ms: pawsh_core::time::unix_epoch_ms(),
                        rule_id,
                        rule_name: "Webhook Keychain".to_string(),
                        session_id: SessionId::new(),
                        session_label: "settings".to_string(),
                        matched_excerpt: String::new(),
                        action_summary: format!("Keychain secret {op} failed: {err}"),
                        outcome: TriggerFireOutcome::Fired,
                    });
                }
            }
            shared.bump_ui_revision();
        });
    }

    fn probe_webhook_secret_hint(&self, rule_id: String) {
        let shared = Arc::clone(&self.shared);
        let Some(rt) = self.shared.tokio_handle() else {
            return;
        };
        rt.spawn(async move {
            if let Ok(present) = shared.webhook_vault.has_secret(&rule_id).await {
                shared.write().webhook_secret_hints.insert(rule_id, present);
                shared.bump_ui_revision();
            }
        });
    }

    /// Pure message handler callable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: TriggersMessage) -> Vec<HostAction> {
        let mut persist_and_rebuild = false;
        let mut refresh_env = false;
        let mut extra_actions: Vec<HostAction> = Vec::new();

        {
            let mut guard = self.shared.write();
            match msg {
                TriggersMessage::FlushNotifications | TriggersMessage::FlushWebhooks => {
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
                TriggersMessage::AdjustScriptTimeout { rule_id, delta_ms } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::RunScript { timeout_ms, .. } = &mut r.action
                    {
                        *timeout_ms = timeout_ms
                            .saturating_add_signed(delta_ms)
                            .clamp(MIN_SCRIPT_TIMEOUT_MS, MAX_SCRIPT_TIMEOUT_MS);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ConfirmPendingScript(_)
                | TriggersMessage::SaveWebhookSecretToKeychain(_)
                | TriggersMessage::DeleteWebhookSecretFromKeychain(_) => {}
                TriggersMessage::CancelPendingScript(request_id) => {
                    guard
                        .pending_scripts
                        .retain(|_, p| p.request_id != request_id);
                }
                TriggersMessage::SetWebhookAuthMode {
                    rule_id,
                    kind_index,
                } => {
                    let hdr = guard
                        .editor
                        .as_ref()
                        .filter(|e| e.rule_id == rule_id)
                        .map_or_default(|e| e.webhook_header.text().to_string());
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::SendWebhook { auth_mode, .. } = &mut r.action
                    {
                        *auth_mode = WebhookAuthMode::from_kind_index(kind_index, &hdr);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleWebhookRedact(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::SendWebhook { redact_secrets, .. } = &mut r.action
                    {
                        *redact_secrets = !*redact_secrets;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::AdjustWebhookDebounce { rule_id, delta_ms } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::SendWebhook { debounce_ms, .. } = &mut r.action
                    {
                        *debounce_ms = debounce_ms
                            .saturating_add_signed(delta_ms)
                            .clamp(MIN_WEBHOOK_DEBOUNCE_MS, MAX_WEBHOOK_DEBOUNCE_MS);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleWebhookSecretReveal => {
                    if let Some(ed) = guard.editor.as_mut() {
                        ed.webhook_secret_revealed = !ed.webhook_secret_revealed;
                    }
                }
                TriggersMessage::SetInlinePreset { rule_id, preset } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightInline { preset: p, .. } = &mut r.action
                    {
                        *p = preset;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleInlineBold(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightInline { bold, .. } = &mut r.action
                    {
                        *bold = !*bold;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleInlineItalic(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightInline { italic, .. } = &mut r.action
                    {
                        *italic = !*italic;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleInlineUnderline(rule_id) => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::HighlightInline { underline, .. } = &mut r.action
                    {
                        *underline = !*underline;
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::SetCaptureColor { rule_id, color_hex } => {
                    if let Some(r) = guard.config.rules.iter_mut().find(|r| r.id == rule_id)
                        && let TriggerAction::CaptureOutput { color_hex: hex, .. } = &mut r.action
                    {
                        *hex = Some(color_hex);
                        persist_and_rebuild = true;
                    }
                }
                TriggersMessage::ToggleCapturedPanel => {
                    guard.captured_output.panel_open = !guard.captured_output.panel_open;
                    if !guard.captured_output.panel_open {
                        guard.captured_output.search_focused = false;
                    }
                }
                TriggersMessage::CloseCapturedPanel => {
                    guard.captured_output.panel_open = false;
                    guard.captured_output.search_focused = false;
                }
                TriggersMessage::FocusCapturedSearch(focused) => {
                    guard.captured_output.search_focused = focused;
                }
                TriggersMessage::SetCapturedSearchSelection { anchor, cursor } => {
                    guard.captured_output.search_focused = true;
                    guard.captured_output.search.set_selection(anchor, cursor);
                }
                TriggersMessage::ClearCapturedSearch => {
                    guard.captured_output.search.clear();
                }
                TriggersMessage::ToggleCapturedSessionFilter => {
                    guard.captured_output.active_session_only =
                        !guard.captured_output.active_session_only;
                }
                TriggersMessage::CopyAllCaptured(active_sid) => {
                    let text = guard.captured_output.format_filtered_for_copy(active_sid);
                    if !text.is_empty() {
                        extra_actions.push(HostAction::WriteClipboard(text));
                    }
                }
                TriggersMessage::ClearCaptured => {
                    guard.captured_output.clear();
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
                TriggersMessage::SetFieldText { field, text } => {
                    guard.focused_field = Some(field);
                    match field {
                        TriggerEditField::TesterLine => {
                            guard.tester_line.set_text(text);
                        }
                        TriggerEditField::TesterHost => {
                            guard.tester_host.set_text(text);
                        }
                        other => {
                            if let Some(ed) = guard.editor.as_mut()
                                && let Some(edit) = ed.edit_for_mut(other)
                            {
                                edit.set_text(text);
                                drop(guard);
                                return self.sync_editor_into_rule_and_save();
                            }
                        }
                    }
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
                    guard.pending_scripts.clear();
                    self.shared.webhook_limiter.clear();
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
                TriggersMessage::DismissBadge(sid) => {
                    guard.session_badges.remove(&sid);
                }
                TriggersMessage::DismissToast(sid) => {
                    guard.session_toasts.remove(&sid);
                }
            }
        }

        let mut actions = extra_actions;
        if persist_and_rebuild {
            self.shared.rebuild_engine();
            let save = ACTIONS.save_config(self.shared.read().config.to_toml());
            actions.push(save);
            actions.push(HostAction::RefreshHighlighter);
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
        vec![
            save,
            HostAction::RefreshHighlighter,
            HostAction::NotifyPluginUi,
        ]
    }
}

impl UiPlugin for TriggersUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        20
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            self.shared.activate_with(config);
        }
        self.ensure_refresh_task(window, cx);
        vec![HostAction::RefreshHighlighter]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.refresh_task = None;
        self.shared.deactivate();
        vec![
            HostAction::RefreshEnvironment,
            HostAction::RefreshHighlighter,
            HostAction::NotifyPluginUi,
        ]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<TriggersMessage>() else {
            return Vec::new();
        };
        self.ensure_refresh_task(window, cx);
        match *msg {
            TriggersMessage::FlushNotifications => {
                self.flush_system_notifications(cx);
                vec![HostAction::NotifyPluginUi]
            }
            TriggersMessage::FlushWebhooks => {
                self.spawn_async_webhooks();
                vec![HostAction::NotifyPluginUi]
            }
            TriggersMessage::ConfirmPendingScript(req_id) => {
                self.spawn_confirmed_script(&req_id);
                vec![HostAction::NotifyPluginUi]
            }
            TriggersMessage::SaveWebhookSecretToKeychain(rule_id) => {
                let secret = {
                    let mut guard = self.shared.write();
                    let text = guard
                        .editor
                        .as_mut()
                        .filter(|e| e.rule_id == rule_id)
                        .map_or_default(|e| {
                            let s = e.webhook_secret_draft.text().to_string();
                            e.webhook_secret_draft.zeroize_and_clear();
                            e.webhook_secret_revealed = false;
                            s
                        });
                    Zeroizing::new(text)
                };
                if !secret.trim().is_empty() {
                    self.spawn_keychain_secret_op(rule_id, Some(secret));
                }
                vec![HostAction::NotifyPluginUi]
            }
            TriggersMessage::DeleteWebhookSecretFromKeychain(rule_id) => {
                self.spawn_keychain_secret_op(rule_id, None);
                vec![HostAction::NotifyPluginUi]
            }
            TriggersMessage::ToggleExpandRule(rule_id) => {
                let actions =
                    self.process_message(TriggersMessage::ToggleExpandRule(rule_id.clone()));
                self.probe_webhook_secret_hint(rule_id);
                actions
            }
            other => self.process_message(other),
        }
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.captured_search_is_interactive(view)
            || (Self::tab_is_interactive(view) && self.focused_field_is_mounted(view))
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
        if !self.shared.read().pending_webhooks.is_empty() {
            self.spawn_async_webhooks();
        }
        self.process_host_event(event)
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
            CMD_TOGGLE_CAPTURED_OUTPUT => {
                self.process_message(TriggersMessage::ToggleCapturedPanel)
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
        if self.captured_search_is_interactive(view) {
            if is_escape_key(keystroke) {
                self.shared.write().captured_output.search_focused = false;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            let outcome = self
                .shared
                .write()
                .captured_output
                .search
                .handle_keystroke(keystroke, cx, false);
            return match outcome {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    Some(vec![HostAction::NotifyPluginUi])
                }
                TextEditOutcome::Ignored => None,
            };
        }

        if !Self::tab_is_interactive(view) || !self.focused_field_is_mounted(view) {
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

        let is_secret = field == TriggerEditField::WebhookSecret;
        let outcome = {
            let mut guard = self.shared.write();
            let edit = match field {
                TriggerEditField::TesterLine => &mut guard.tester_line,
                TriggerEditField::TesterHost => &mut guard.tester_host,
                other => guard.editor.as_mut()?.edit_for_mut(other)?,
            };
            edit.handle_keystroke(keystroke, cx, is_secret)
        };

        match outcome {
            TextEditOutcome::TextChanged => {
                if is_secret {
                    Some(vec![HostAction::NotifyPluginUi])
                } else if matches!(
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
        if self.captured_search_is_interactive(view) {
            let guard = self.shared.read();
            return Some(FormKeyDispatch::handle_copy(
                &guard.captured_output.search,
                false,
            ));
        }
        if !Self::tab_is_interactive(view) || !self.focused_field_is_mounted(view) {
            return None;
        }
        let guard = self.shared.read();
        let field = guard.focused_field?;
        let is_secret = field == TriggerEditField::WebhookSecret;
        let edit = match field {
            TriggerEditField::TesterLine => &guard.tester_line,
            TriggerEditField::TesterHost => &guard.tester_host,
            other => guard.editor.as_ref()?.edit_for(other)?,
        };
        Some(FormKeyDispatch::handle_copy(edit, is_secret))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if self.captured_search_is_interactive(view) {
            let mut guard = self.shared.write();
            FormKeyDispatch::handle_paste(&mut guard.captured_output.search, text);
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if !Self::tab_is_interactive(view) || !self.focused_field_is_mounted(view) {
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
        if field == TriggerEditField::WebhookSecret {
            Some(vec![HostAction::NotifyPluginUi])
        } else if matches!(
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

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.triggers.captured_output".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: TriggersKey::CapturedPanelTitle.key().to_string(),
            icon_path: Some(IconName::Flag.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right || !self.shared.is_active() {
            return Vec::new();
        }
        let (open, count) = {
            let guard = self.shared.read();
            (
                guard.captured_output.panel_open,
                guard.captured_output.len(),
            )
        };
        vec![render_captured_output_titlebar_button(
            open, count, view, sink,
        )]
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if dock != TerminalBarDock::Bottom || !self.shared.is_active() {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.captured_output.panel_open {
            return Vec::new();
        }
        vec![render_captured_output_panel(
            &guard.captured_output,
            view,
            sink,
        )]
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

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        if tab_id == TAB_TRIGGERS {
            Some(TriggersKey::SettingsTabDesc.key().to_string())
        } else {
            None
        }
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_TRIGGERS || !self.shared.is_active() {
            return Vec::new();
        }
        settings_tab::build_triggers_sub_sections(&self.shared, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TRIGGERS || !self.shared.is_active() {
            return None;
        }
        Some(settings_tab::render_triggers_overview_header(
            &self.shared,
            view,
            sink,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TRIGGERS || !self.shared.is_active() {
            return None;
        }
        Some(settings_tab::render_triggers_sub_section(
            &self.shared,
            sub_section_id,
            view,
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {
        self.shared.write().focused_field = None;
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionRules.key())
                .with_anchor(settings_tab::SUB_RULES)
                .with_keywords([
                    TriggersKey::MasterTitle.key(),
                    TriggersKey::ActionAddRule.key(),
                    TriggersKey::FieldPattern.key(),
                    TriggersKey::FieldActionType.key(),
                    TriggersKey::FieldSendText.key(),
                    TriggersKey::FieldNotifyTitle.key(),
                    TriggersKey::FieldBadgeText.key(),
                    TriggersKey::FieldEnvPreset.key(),
                    TriggersKey::FieldScriptProgram.key(),
                    TriggersKey::FieldWebhookUrl.key(),
                    TriggersKey::FieldInlinePreset.key(),
                    TriggersKey::CapturedPanelTitle.key(),
                    TriggersKey::FieldGuardrails.key(),
                    TriggersKey::FieldCooldownMs.key(),
                    "trigger",
                    "automation",
                    "webhook",
                    "script",
                    "highlight",
                    "captured",
                    "regex",
                ]),
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionTester.key())
                .with_anchor(settings_tab::SUB_TESTER)
                .with_keywords([
                    TriggersKey::TesterLineLabel.key(),
                    TriggersKey::TesterHostLabel.key(),
                    TriggersKey::ActionTestRun.key(),
                    "tester",
                    "sample",
                    "match",
                ]),
            SettingsSearchItem::new(TAB_TRIGGERS, TriggersKey::SectionAudit.key())
                .with_anchor(settings_tab::SUB_AUDIT)
                .with_keywords([
                    TriggersKey::ActionClearLog.key(),
                    TriggersKey::ActionResetGuardrails.key(),
                    "audit",
                    "log",
                    "guardrails",
                    "rate limit",
                ]),
        ];
        if let Some(rt) = self.shared.try_read() {
            for rule in &rt.config.rules {
                items.push(
                    SettingsSearchItem::new(TAB_TRIGGERS, rule.name.clone())
                        .with_anchor(settings_tab::SUB_RULES)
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
        let inset_right = ctx.scrollbar_inset_px.max(0.0) + 10.0;
        let active_badge = self.shared.active_badge_for(ctx.session_id, now_ms);
        let highlight_geo = compute_highlight_frame_geometry(
            f32::from(ctx.pane_bounds.size.width),
            ctx.scrollbar_inset_px,
            view.scale(),
            active_badge.is_some(),
        );

        // 1. Temporary highlight border + top-right alert pill badge (with TTL & click-to-dismiss)
        if let Some(badge) = active_badge {
            elements.push(render_highlight_overlay(
                ctx,
                &badge,
                highlight_geo,
                view,
                sink,
            ));
        }

        // 2. Explicit Confirmation Banner for `TriggerAction::RunScript` (with TTL countdown!)
        if let Some(pending) = self
            .shared
            .active_pending_script_for(ctx.session_id, now_ms)
        {
            let theme = view.theme.as_ref();
            let ct = &theme.components;
            let motion = view.effective_motion();
            let remaining_secs = pending.expires_at_ms.saturating_sub(now_ms).div_ceil(1_000);
            let confirm_sink = Rc::clone(sink);
            let cancel_sink = Rc::clone(sink);
            let req_id_ok = pending.request_id.clone();
            let req_id_cancel = pending.request_id.clone();
            let pane_metrics =
                ViewportScaleMetrics::new(ctx.pane_bounds.size, view.viewport_metrics().scale);
            let banner_w = if pane_metrics.viewport_width_px() > 40.0 {
                pane_metrics.clamp_width_px(420.0, 220.0, 420.0, inset_right + 16.0)
            } else {
                pane_metrics.scale.to_px(380.0)
            };

            elements.push(
                div()
                    .absolute()
                    .top(px(highlight_geo.script_banner_top))
                    .right(px(inset_right))
                    .w(banner_w)
                    .p(px(10.0))
                    .rounded(px(ct.radius_md))
                    .bg(ct.popover_bg)
                    .border_1()
                    .border_color(theme.warning)
                    .shadow(ct.control_shadow())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(render_icon(IconName::ShieldAlert, 14.0, theme.warning))
                                    .child(
                                        div()
                                            .text_size(ui_rem(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(ct.text)
                                            .truncate()
                                            .child(view.fmt(TriggersKey::script_banner_title(
                                                &pending.rule_name,
                                            ))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(ui_rem(10.5))
                                    .text_color(theme.warning)
                                    .child(format!("{remaining_secs}s")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(7.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(ct.elevated)
                            .text_size(ui_rem(11.0))
                            .text_color(ct.text)
                            .truncate()
                            .child(pending.command_summary()),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.0))
                            .child(
                                Button::new(
                                    "trig-script-cancel",
                                    view.msg(TriggersKey::ScriptBannerCancel),
                                    ct,
                                )
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Xs)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    cancel_sink(
                                        ACTIONS.message(TriggersMessage::CancelPendingScript(
                                            req_id_cancel.clone(),
                                        )),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                Button::new(
                                    "trig-script-confirm",
                                    view.msg(TriggersKey::ScriptBannerRun),
                                    ct,
                                )
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Xs)
                                .icon(IconName::Play)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    confirm_sink(
                                        ACTIONS.message(TriggersMessage::ConfirmPendingScript(
                                            req_id_ok.clone(),
                                        )),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .into_any_element(),
            );
        }

        // 3. Transient trigger notification toast banner (bottom-right)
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
mod sub_menu_tests {
    use super::*;
    use gpui_kit::size;
    use pawsh_core::{I18nRegistry, Locale, TabId, ThemeTone, WindowId};
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{
        ActiveSessionsDisplay, ChromeLayoutState, MotionPolicy, ResolvedTheme, TerminalSettings,
        host_action_sink,
    };

    #[test]
    fn triggers_sub_menus_anchors_and_focus_gating_work() {
        let shared = Arc::new(TriggersSharedState::default());
        shared.activate_with(None);
        let mut ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));

        let theme = ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        let i18n = reg.snapshot();
        let terminal_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});

        let make_view = |sub: Option<&'static str>| WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TRIGGERS),
            active_settings_sub_section: sub,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let overview = make_view(None);
        assert!(
            ui.settings_tab_description(TAB_TRIGGERS, &overview)
                .is_some()
        );
        assert!(ui.settings_tab_description("other", &overview).is_none());

        let subs = ui.settings_sub_sections(TAB_TRIGGERS, &overview);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["rules", "tester", "audit"]);
        assert!(
            ui.render_settings_overview_header(TAB_TRIGGERS, &overview, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_tab(TAB_TRIGGERS, &overview, &sink)
                .is_some()
        );
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_TRIGGERS, id, &overview, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&overview) {
            assert!(
                item.anchor_id.as_deref().is_some_and(|a| ids.contains(&a)),
                "search item {} must target a valid sub-section anchor",
                item.title
            );
        }

        // Unfocused settings tab must NOT capture input (e.g. on SubMenu overview).
        assert!(!ui.wants_input(&overview));

        // Tester field only captures input when on tester or flat view, never on rules/audit.
        shared.write().focused_field = Some(TriggerEditField::TesterLine);
        assert!(ui.wants_input(&make_view(Some("tester"))));
        assert!(!ui.wants_input(&make_view(Some("rules"))));
        assert!(!ui.wants_input(&make_view(Some("audit"))));

        // clear_settings_input_focus resets focus cleanly.
        ui.clear_settings_input_focus();
        assert!(shared.read().focused_field.is_none());
        assert!(!ui.wants_input(&overview));
    }
}
