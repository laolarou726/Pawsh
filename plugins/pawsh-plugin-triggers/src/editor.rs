//! Inline rule editor draft, UI message enum, `TerminalOutputObserver`, and
//! `SyncContributor` (`"triggers"`) for `pawsh.triggers`.

use crate::PLUGIN_ID;
use crate::engine::{
    SessionLogActionMode, TriggerAction, TriggerActionKind, TriggerMatchMode, TriggerRule,
    TriggerScope, TriggerScopeKind,
};
use crate::inline_highlight::InlineHighlightPreset;
use crate::script_action::{format_static_args, parse_static_args};
use crate::state::{SYNC_SCHEMA_VERSION, SYNC_SCOPE_ID, TriggersConfig, TriggersSharedState};
use crate::webhook::WebhookAuthMode;
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{
    HostAction, NotificationUrgency, ObserverInterest, SyncContributor, SyncScopeDescriptor,
    TerminalLineEvent, TerminalOutputObserver,
};
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Which text input inside the Triggers Manager settings tab currently has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TriggerEditField {
    TesterLine,
    TesterHost,
    RuleName,
    RulePattern,
    RulePrefilter,
    RuleScopePatterns,
    SendText,
    NotifyTitle,
    NotifyBody,
    BadgeText,
    ScriptProgram,
    ScriptArgs,
    WebhookUrl,
    WebhookHeader,
    WebhookSecret,
    CaptureLabel,
}

/// Active inline editor draft for an expanded [`TriggerRule`].
#[derive(Clone, Debug)]
pub struct TriggerRuleEditor {
    pub rule_id: String,
    pub name: TextEditState,
    pub pattern: TextEditState,
    pub prefilter: TextEditState,
    pub scope_patterns: TextEditState,
    pub send_text: TextEditState,
    pub notify_title: TextEditState,
    pub notify_body: TextEditState,
    pub badge_text: TextEditState,
    pub script_program: TextEditState,
    pub script_args: TextEditState,
    pub webhook_url: TextEditState,
    pub webhook_header: TextEditState,
    pub webhook_secret_draft: TextEditState,
    pub webhook_secret_revealed: bool,
    pub capture_label: TextEditState,
}

impl Drop for TriggerRuleEditor {
    fn drop(&mut self) {
        self.webhook_secret_draft.zeroize_and_clear();
    }
}

impl TriggerRuleEditor {
    pub fn from_rule(rule: &TriggerRule) -> Self {
        let scope_csv = rule.scope.patterns().join(", ");
        let mut send_text = "yes\\r".to_string();
        let mut notify_title = "Trigger Matched".to_string();
        let mut notify_body = "$0".to_string();
        let mut badge_text = "ALERT".to_string();
        let mut script_program = String::new();
        let mut script_args = String::new();
        let mut webhook_url = String::new();
        let mut webhook_header = "X-Webhook-Token".to_string();
        let mut capture_label = "CAPTURED".to_string();

        match &rule.action {
            TriggerAction::SendText { text, .. } => send_text.clone_from(text),
            TriggerAction::Notify {
                title_template,
                body_template,
                ..
            } => {
                notify_title.clone_from(title_template);
                notify_body.clone_from(body_template);
            }
            TriggerAction::HighlightBadge { badge_text: bt, .. } => badge_text.clone_from(bt),
            TriggerAction::RunScript { program, args, .. } => {
                script_program.clone_from(program);
                script_args = format_static_args(args);
            }
            TriggerAction::SendWebhook { url, auth_mode, .. } => {
                webhook_url.clone_from(url);
                if let WebhookAuthMode::CustomHeader { header_name } = auth_mode {
                    webhook_header.clone_from(header_name);
                }
            }
            TriggerAction::CaptureOutput { label_template, .. } => {
                capture_label.clone_from(label_template);
            }
            TriggerAction::OverrideEnvPreset { .. }
            | TriggerAction::ToggleSessionLogging { .. }
            | TriggerAction::HighlightInline { .. } => {}
        }

        Self {
            rule_id: rule.id.clone(),
            name: TextEditState::new(rule.name.clone()),
            pattern: TextEditState::new(rule.pattern.clone()),
            prefilter: TextEditState::new(rule.prefilter_keyword.clone().unwrap_or_default()),
            scope_patterns: TextEditState::new(scope_csv),
            send_text: TextEditState::new(send_text),
            notify_title: TextEditState::new(notify_title),
            notify_body: TextEditState::new(notify_body),
            badge_text: TextEditState::new(badge_text),
            script_program: TextEditState::new(script_program),
            script_args: TextEditState::new(script_args),
            webhook_url: TextEditState::new(webhook_url),
            webhook_header: TextEditState::new(webhook_header),
            webhook_secret_draft: TextEditState::default(),
            webhook_secret_revealed: false,
            capture_label: TextEditState::new(capture_label),
        }
    }

    pub fn edit_for(&self, field: TriggerEditField) -> Option<&TextEditState> {
        match field {
            TriggerEditField::RuleName => Some(&self.name),
            TriggerEditField::RulePattern => Some(&self.pattern),
            TriggerEditField::RulePrefilter => Some(&self.prefilter),
            TriggerEditField::RuleScopePatterns => Some(&self.scope_patterns),
            TriggerEditField::SendText => Some(&self.send_text),
            TriggerEditField::NotifyTitle => Some(&self.notify_title),
            TriggerEditField::NotifyBody => Some(&self.notify_body),
            TriggerEditField::BadgeText => Some(&self.badge_text),
            TriggerEditField::ScriptProgram => Some(&self.script_program),
            TriggerEditField::ScriptArgs => Some(&self.script_args),
            TriggerEditField::WebhookUrl => Some(&self.webhook_url),
            TriggerEditField::WebhookHeader => Some(&self.webhook_header),
            TriggerEditField::WebhookSecret => Some(&self.webhook_secret_draft),
            TriggerEditField::CaptureLabel => Some(&self.capture_label),
            TriggerEditField::TesterLine | TriggerEditField::TesterHost => None,
        }
    }

    pub fn edit_for_mut(&mut self, field: TriggerEditField) -> Option<&mut TextEditState> {
        match field {
            TriggerEditField::RuleName => Some(&mut self.name),
            TriggerEditField::RulePattern => Some(&mut self.pattern),
            TriggerEditField::RulePrefilter => Some(&mut self.prefilter),
            TriggerEditField::RuleScopePatterns => Some(&mut self.scope_patterns),
            TriggerEditField::SendText => Some(&mut self.send_text),
            TriggerEditField::NotifyTitle => Some(&mut self.notify_title),
            TriggerEditField::NotifyBody => Some(&mut self.notify_body),
            TriggerEditField::BadgeText => Some(&mut self.badge_text),
            TriggerEditField::ScriptProgram => Some(&mut self.script_program),
            TriggerEditField::ScriptArgs => Some(&mut self.script_args),
            TriggerEditField::WebhookUrl => Some(&mut self.webhook_url),
            TriggerEditField::WebhookHeader => Some(&mut self.webhook_header),
            TriggerEditField::WebhookSecret => Some(&mut self.webhook_secret_draft),
            TriggerEditField::CaptureLabel => Some(&mut self.capture_label),
            TriggerEditField::TesterLine | TriggerEditField::TesterHost => None,
        }
    }

    /// Syncs current text input fields back into `rule` (webhook secrets stay strictly in Keychain!).
    pub fn apply_to_rule(&self, rule: &mut TriggerRule) {
        let trimmed_name = self.name.text().trim();
        rule.name = if trimmed_name.is_empty() {
            "Custom Trigger".to_string()
        } else {
            trimmed_name.to_string()
        };
        rule.pattern = self.pattern.text().to_string();
        let pf = self.prefilter.text().trim();
        rule.prefilter_keyword = (!pf.is_empty()).then(|| pf.to_string());
        if let TriggerScope::Scoped { patterns } = &mut rule.scope {
            *patterns = parse_csv_patterns(self.scope_patterns.text());
        }
        match &mut rule.action {
            TriggerAction::SendText { text, .. } => {
                *text = self.send_text.text().to_string();
            }
            TriggerAction::Notify {
                title_template,
                body_template,
                ..
            } => {
                *title_template = self.notify_title.text().to_string();
                *body_template = self.notify_body.text().to_string();
            }
            TriggerAction::HighlightBadge { badge_text, .. } => {
                *badge_text = self.badge_text.text().to_string();
            }
            TriggerAction::RunScript { program, args, .. } => {
                *program = self.script_program.text().trim().to_string();
                *args = parse_static_args(self.script_args.text());
            }
            TriggerAction::SendWebhook { url, auth_mode, .. } => {
                *url = self.webhook_url.text().trim().to_string();
                if let WebhookAuthMode::CustomHeader { header_name } = auth_mode {
                    let h = self.webhook_header.text().trim();
                    *header_name = if h.is_empty() {
                        "X-Webhook-Token".to_string()
                    } else {
                        h.to_string()
                    };
                }
            }
            TriggerAction::CaptureOutput { label_template, .. } => {
                *label_template = self.capture_label.text().to_string();
            }
            TriggerAction::OverrideEnvPreset { .. }
            | TriggerAction::ToggleSessionLogging { .. }
            | TriggerAction::HighlightInline { .. } => {}
        }
    }
}

pub fn parse_csv_patterns(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum TriggersMessage {
    FlushNotifications,
    SetMasterEnabled(bool),
    AddRule,
    DeleteRule(String),
    ToggleRuleEnabled(String),
    MoveRuleUp(String),
    MoveRuleDown(String),
    ToggleExpandRule(String),
    SetRuleMatchMode {
        rule_id: String,
        mode: TriggerMatchMode,
    },
    ToggleRuleCaseInsensitive(String),
    SetRuleScopeKind {
        rule_id: String,
        kind: TriggerScopeKind,
    },
    SetRuleActionKind {
        rule_id: String,
        kind: TriggerActionKind,
    },
    ToggleSendAppendNewline(String),
    ToggleSendMaskInLog(String),
    SetNotifyUrgency {
        rule_id: String,
        urgency: NotificationUrgency,
    },
    SetBadgeColor {
        rule_id: String,
        color_hex: String,
    },
    SetBadgeTtl {
        rule_id: String,
        ttl_ms: u64,
    },
    SetEnvPreset {
        rule_id: String,
        preset_id: String,
    },
    SetLogMode {
        rule_id: String,
        mode: SessionLogActionMode,
    },
    AdjustCooldown {
        rule_id: String,
        delta_ms: i64,
    },
    AdjustMaxPerMin {
        rule_id: String,
        delta: i32,
    },
    AdjustMaxConsecutive {
        rule_id: String,
        delta: i32,
    },
    ToggleFireOnce(String),
    ToggleStopOnMatch(String),
    FocusField(Option<TriggerEditField>),
    SetFieldText {
        field: TriggerEditField,
        text: String,
    },
    SetFieldSelection {
        field: TriggerEditField,
        anchor: Option<usize>,
        cursor: usize,
    },
    RunRuleTester,
    ResetGuardrails,
    ClearAuditLog,
    ResetDefaults,
    DismissBadge(SessionId),
    DismissToast(SessionId),
    // RunScript action & explicit confirmation banner
    AdjustScriptTimeout {
        rule_id: String,
        delta_ms: i64,
    },
    ConfirmPendingScript(String),
    CancelPendingScript(String),
    // SendWebhook action & OS Keychain secret actions
    SetWebhookAuthMode {
        rule_id: String,
        kind_index: usize,
    },
    ToggleWebhookRedact(String),
    AdjustWebhookDebounce {
        rule_id: String,
        delta_ms: i64,
    },
    SaveWebhookSecretToKeychain(String),
    DeleteWebhookSecretFromKeychain(String),
    ToggleWebhookSecretReveal,
    FlushWebhooks,
    // HighlightInline action settings
    SetInlinePreset {
        rule_id: String,
        preset: InlineHighlightPreset,
    },
    ToggleInlineBold(String),
    ToggleInlineItalic(String),
    ToggleInlineUnderline(String),
    // CaptureOutput action & iTerm2-style panel
    SetCaptureColor {
        rule_id: String,
        color_hex: String,
    },
    ToggleCapturedPanel,
    CloseCapturedPanel,
    FocusCapturedSearch(bool),
    SetCapturedSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearCapturedSearch,
    ToggleCapturedSessionFilter,
    CopyAllCaptured(Option<SessionId>),
    ClearCaptured,
}

/// Non-blocking [`TerminalOutputObserver`] registered via
/// `PluginActivateContext::register_output_observer`.
pub struct TriggerOutputObserver {
    shared: Arc<TriggersSharedState>,
}

impl TriggerOutputObserver {
    pub fn new(shared: Arc<TriggersSharedState>) -> Self {
        Self { shared }
    }
}

impl TerminalOutputObserver for TriggerOutputObserver {
    #[inline]
    fn interest(&self) -> ObserverInterest {
        self.shared.observer_interest()
    }

    fn on_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        if !self.interest().contains(ObserverInterest::LINE) {
            return Vec::new();
        }
        self.shared.evaluate_line_event(event)
    }
}

/// Versioned sync bundle for `pawsh-plugin-cloud-sync`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggersSyncBundle {
    pub schema_version: u32,
    pub enabled: bool,
    pub rules: Vec<TriggerRule>,
}

/// [`SyncContributor`] registered under scope `"triggers"`.
pub struct TriggersSyncContributor {
    shared: Arc<TriggersSharedState>,
}

impl TriggersSyncContributor {
    pub fn new(shared: Arc<TriggersSharedState>) -> Self {
        Self { shared }
    }
}

impl SyncContributor for TriggersSyncContributor {
    fn descriptor(&self) -> SyncScopeDescriptor {
        SyncScopeDescriptor {
            scope_id: SYNC_SCOPE_ID.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: "triggers.sync.label".to_string(),
            sensitive: true,
            schema_version: SYNC_SCHEMA_VERSION,
        }
    }

    fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
        let guard = self.shared.read();
        let bundle = TriggersSyncBundle {
            schema_version: SYNC_SCHEMA_VERSION,
            enabled: guard.config.enabled,
            rules: guard.config.rules.clone(),
        };
        serde_json::to_vec(&bundle)
            .map_err(|e| format!("failed to serialize triggers sync bundle: {e}"))
    }

    fn import_sync_payload(&self, payload: &[u8]) -> Result<Vec<HostAction>, String> {
        let bundle: TriggersSyncBundle = serde_json::from_slice(payload)
            .map_err(|e| format!("invalid triggers sync payload JSON: {e}"))?;
        if bundle.schema_version != SYNC_SCHEMA_VERSION {
            return Err(format!(
                "unsupported triggers sync schema version {}",
                bundle.schema_version
            ));
        }
        let cfg = TriggersConfig {
            enabled: bundle.enabled,
            rules: bundle.rules,
        };
        self.shared.apply_config(cfg);
        let save = HostAction::save_plugin_config(PLUGIN_ID, self.shared.read().config.to_toml());
        Ok(vec![save, HostAction::NotifyPluginUi])
    }
}
