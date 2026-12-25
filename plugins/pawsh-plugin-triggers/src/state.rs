//! Shared runtime state, `TerminalOutputObserver`, `SyncContributor` ("triggers"),
//! per-session TTL badges, environment preset overrides, audit log, and editor state
//! for `pawsh.triggers`.

use crate::PLUGIN_ID;
use crate::engine::{
    LEGACY_BUILTIN_PROD_BANNER_PATTERN, SMART_BUILTIN_PROD_BANNER_PATTERN, SessionLogActionMode,
    SessionMatchMetadata, TriggerAction, TriggerActionKind, TriggerMatch, TriggerMatchMode,
    TriggerMatcherEngine, TriggerRule, TriggerScope, TriggerScopeKind, render_send_text_bytes,
};
use crate::guardrails::{
    GuardrailDecision, GuardrailStatusSnapshot, GuardrailTracker, SuppressionReason,
};
use parking_lot::RwLock;
use pawsh_core::{
    EnvironmentVisualStyle, PluginId, RgbColor, SessionId, SessionTarget, parse_hex_color,
};
use pawsh_plugin_api::{
    CommandId, EnvironmentStylePolicy, HostAction, NotificationUrgency, ObserverInterest,
    ServiceRegistry, SyncContributor, SyncScopeDescriptor, TerminalLineEvent,
    TerminalOutputObserver, TerminalOutputObserverRegistry,
};
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SYNC_SCOPE_ID: &str = "triggers";
pub const SYNC_SCHEMA_VERSION: u32 = 1;
pub const MAX_AUDIT_ENTRIES: usize = 100;
pub const MIN_BADGE_TTL_MS: u64 = 500;
pub const MAX_BADGE_TTL_MS: u64 = 300_000;
pub const DEFAULT_TOAST_TTL_MS: u64 = 6_000;

/// Returns current Unix epoch milliseconds (non-panicking monotonic fallback).
pub fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Persisted configuration stored under `[plugins.settings."pawsh.triggers"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TriggersConfig {
    pub enabled: bool,
    pub rules: Vec<TriggerRule>,
}

impl Default for TriggersConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: TriggerRule::builtin_defaults(),
        }
    }
}

impl TriggersConfig {
    pub fn empty() -> Self {
        Self {
            enabled: true,
            rules: Vec::new(),
        }
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let Some(raw) = value else {
            return Self::default();
        };
        let mut parsed: Self = raw.clone().try_into().unwrap_or_default();
        parsed.migrate_legacy_builtins();
        parsed.clamp();
        parsed
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Automatically upgrades the legacy overly-broad `builtin.env.prod_banner` rule (global
    /// scope + bare `PRODUCTION` regex) without touching user-customized rules.
    pub fn migrate_legacy_builtins(&mut self) {
        for rule in &mut self.rules {
            if rule.id == "builtin.env.prod_banner"
                && rule.pattern == LEGACY_BUILTIN_PROD_BANNER_PATTERN
                && rule.scope == TriggerScope::Global
            {
                rule.pattern = SMART_BUILTIN_PROD_BANNER_PATTERN.to_string();
                rule.scope = TriggerScope::RemoteOnly;
            }
        }
    }

    pub fn clamp(&mut self) {
        for r in &mut self.rules {
            let is_send = r.action.is_send_text();
            r.guardrails = r.guardrails.clamped(is_send);
            if let TriggerAction::HighlightBadge { ttl_ms, .. } = &mut r.action {
                *ttl_ms = (*ttl_ms).clamp(MIN_BADGE_TTL_MS, MAX_BADGE_TTL_MS);
            }
        }
    }
}

/// Active temporary highlight / tab badge applied to a terminal session with TTL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveSessionBadge {
    pub rule_id: String,
    pub label: String,
    pub color: RgbColor,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

impl ActiveSessionBadge {
    pub const fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

/// Structured desktop notification queued by a trigger for GPUI system notification dispatch
/// and transient in-pane toast display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerNotificationEvent {
    pub tag: String,
    pub session_id: SessionId,
    pub rule_id: String,
    pub title: String,
    pub body: String,
    pub urgency: NotificationUrgency,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

/// Outcome recorded for a matched trigger evaluation in the audit log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerFireOutcome {
    Fired,
    Suppressed(SuppressionReason),
}

/// Single entry in the bounded trigger firing audit log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerAuditEntry {
    pub timestamp_ms: u64,
    pub rule_id: String,
    pub rule_name: String,
    pub session_id: SessionId,
    pub session_label: String,
    pub matched_excerpt: String,
    pub action_summary: String,
    pub outcome: TriggerFireOutcome,
}

/// Live tester output for a single matched rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleTestResult {
    pub rule_id: String,
    pub rule_name: String,
    pub matched_text: String,
    pub captures: Vec<(String, String)>,
    pub preview_action: String,
}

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
}

impl TriggerRuleEditor {
    pub fn from_rule(rule: &TriggerRule) -> Self {
        let scope_csv = rule.scope.patterns().join(", ");
        let (send_text, notify_title, notify_body, badge_text) = match &rule.action {
            TriggerAction::SendText { text, .. } => (
                text.clone(),
                "Trigger Matched".to_string(),
                "$0".to_string(),
                "ALERT".to_string(),
            ),
            TriggerAction::Notify {
                title_template,
                body_template,
                ..
            } => (
                "yes\\r".to_string(),
                title_template.clone(),
                body_template.clone(),
                "ALERT".to_string(),
            ),
            TriggerAction::HighlightBadge { badge_text, .. } => (
                "yes\\r".to_string(),
                "Trigger Matched".to_string(),
                "$0".to_string(),
                badge_text.clone(),
            ),
            TriggerAction::OverrideEnvPreset { .. }
            | TriggerAction::ToggleSessionLogging { .. } => (
                "yes\\r".to_string(),
                "Trigger Matched".to_string(),
                "$0".to_string(),
                "ALERT".to_string(),
            ),
        };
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
            TriggerEditField::TesterLine | TriggerEditField::TesterHost => None,
        }
    }

    /// Syncs current text input fields back into `rule`.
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
            TriggerAction::OverrideEnvPreset { .. }
            | TriggerAction::ToggleSessionLogging { .. } => {}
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
    SetFieldSelection {
        field: TriggerEditField,
        anchor: Option<usize>,
        cursor: usize,
    },
    RunRuleTester,
    ResetGuardrails,
    ClearAuditLog,
    ResetDefaults,
    DismissToast(SessionId),
}

/// Per-session environment preset override applied strictly to the single matching session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionEnvOverride {
    pub preset_id: String,
    pub rule_id: String,
    /// `true` when triggered while a local shell ran a nested remote command (`ssh`, etc.), so
    /// exiting back to the local shell auto-reverts the override and clears `fire_once`.
    pub from_nested_remote: bool,
}

/// Mutable state container synchronized across domain plugin, `TerminalOutputObserver`,
/// `SyncContributor`, and GPUI UI plugin.
pub struct TriggersRuntime {
    pub active: bool,
    pub config: TriggersConfig,
    pub guardrails: GuardrailTracker,

    // Session identity & deduplication tracking
    pub sessions: HashMap<SessionId, SessionMatchMetadata>,
    pub last_evaluated_seq: HashMap<SessionId, (u64, u64)>,

    // Live trigger side-effect states (strictly session-scoped — never shared across targets!)
    pub session_badges: HashMap<SessionId, ActiveSessionBadge>,
    pub session_env_overrides: HashMap<SessionId, SessionEnvOverride>,
    pub pending_notifications: VecDeque<TriggerNotificationEvent>,
    pub session_toasts: HashMap<SessionId, TriggerNotificationEvent>,
    pub audit_log: VecDeque<TriggerAuditEntry>,

    // Settings UI state
    pub expanded_rule_id: Option<String>,
    pub editor: Option<TriggerRuleEditor>,
    pub focused_field: Option<TriggerEditField>,
    pub tester_line: TextEditState,
    pub tester_host: TextEditState,
    pub tester_results: Vec<RuleTestResult>,
    pub tester_ran: bool,
}

impl Default for TriggersRuntime {
    fn default() -> Self {
        Self {
            active: false,
            config: TriggersConfig::default(),
            guardrails: GuardrailTracker::new(),
            sessions: HashMap::new(),
            last_evaluated_seq: HashMap::new(),
            session_badges: HashMap::new(),
            session_env_overrides: HashMap::new(),
            pending_notifications: VecDeque::new(),
            session_toasts: HashMap::new(),
            audit_log: VecDeque::new(),
            expanded_rule_id: None,
            editor: None,
            focused_field: None,
            tester_line: TextEditState::new("[sudo] password for ops:"),
            tester_host: TextEditState::default(),
            tester_results: Vec::new(),
            tester_ran: false,
        }
    }
}

impl TriggersRuntime {
    pub fn save_config_action(&self) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: self.config.to_toml(),
        }
    }

    pub fn record_audit(&mut self, entry: TriggerAuditEntry) {
        self.audit_log.push_front(entry);
        while self.audit_log.len() > MAX_AUDIT_ENTRIES {
            self.audit_log.pop_back();
        }
    }

    pub fn forget_session(&mut self, session_id: SessionId) {
        self.sessions.remove(&session_id);
        self.last_evaluated_seq.remove(&session_id);
        self.session_badges.remove(&session_id);
        self.session_env_overrides.remove(&session_id);
        self.session_toasts.remove(&session_id);
        self.guardrails.forget_session(session_id);
    }

    pub fn prune_expired_visuals(&mut self, now_ms: u64) {
        self.session_badges.retain(|_, b| !b.is_expired(now_ms));
        self.session_toasts.retain(|_, t| now_ms < t.expires_at_ms);
    }
}

/// Thread-safe shared bridge holding both lock-free [`TriggerMatcherEngine`] and mutable [`TriggersRuntime`].
pub struct TriggersSharedState {
    pub engine: TriggerMatcherEngine,
    inner: RwLock<TriggersRuntime>,
    observers: RwLock<Option<Arc<TerminalOutputObserverRegistry>>>,
    env_policy: RwLock<Option<Arc<dyn EnvironmentStylePolicy>>>,
    env_policy_dirty: AtomicBool,
    interest_bits: AtomicU8,
    has_pending_auto_sends: AtomicBool,
}

impl Default for TriggersSharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl TriggersSharedState {
    pub fn new() -> Self {
        Self {
            engine: TriggerMatcherEngine::new(),
            inner: RwLock::new(TriggersRuntime::default()),
            observers: RwLock::new(None),
            env_policy: RwLock::new(None),
            env_policy_dirty: AtomicBool::new(false),
            interest_bits: AtomicU8::new(ObserverInterest::EMPTY.bits()),
            has_pending_auto_sends: AtomicBool::new(false),
        }
    }

    /// Binds the optional [`EnvironmentStylePolicy`] service from `pawsh.env_isolation`.
    pub fn set_env_policy(&self, policy: Option<Arc<dyn EnvironmentStylePolicy>>) {
        *self.env_policy.write() = policy;
    }

    /// Marks the cached [`EnvironmentStylePolicy`] reference stale after `pawsh.env_isolation`
    /// is enabled dynamically.
    #[inline]
    pub fn mark_env_policy_dirty(&self) {
        self.env_policy_dirty.store(true, Ordering::Release);
    }

    /// Atomically consumes the dirty flag for [`Self::sync_env_policy`].
    #[inline]
    pub fn take_env_policy_dirty(&self) -> bool {
        self.env_policy_dirty.swap(false, Ordering::AcqRel)
    }

    /// Refreshes the cached [`EnvironmentStylePolicy`] handle from `services`.
    pub fn sync_env_policy(&self, services: &ServiceRegistry) {
        let next = services
            .get::<Arc<dyn EnvironmentStylePolicy>>()
            .map(|s| Arc::clone(&*s));
        *self.env_policy.write() = next;
    }

    /// Binds Core's [`TerminalOutputObserverRegistry`] so toggling triggers or editing rules
    /// dynamically refreshes global PTY line-observer interest.
    pub fn set_observer_registry(&self, observers: Option<Arc<TerminalOutputObserverRegistry>>) {
        *self.observers.write() = observers;
    }

    /// Lock-free current [`ObserverInterest`] (`LINE` only when active, enabled, and >= 1 compiled rule).
    #[inline]
    pub fn observer_interest(&self) -> ObserverInterest {
        ObserverInterest::from_bits_truncate(self.interest_bits.load(Ordering::Acquire))
    }

    fn sync_observer_interest(&self, active: bool, enabled: bool, compiled_count: usize) {
        let next = if active && enabled && compiled_count > 0 {
            ObserverInterest::LINE
        } else {
            ObserverInterest::EMPTY
        }
        .bits();
        let prev = self.interest_bits.swap(next, Ordering::AcqRel);
        if prev != next
            && let Some(obs) = self.observers.read().clone()
        {
            obs.refresh_interest();
        }
    }

    #[inline]
    pub fn clear_pending_auto_sends(&self) {
        self.has_pending_auto_sends.store(false, Ordering::Release);
    }

    pub fn read(&self) -> parking_lot::RwLockReadGuard<'_, TriggersRuntime> {
        self.inner.read()
    }

    pub fn try_read(&self) -> Option<parking_lot::RwLockReadGuard<'_, TriggersRuntime>> {
        self.inner.try_read()
    }

    pub fn write(&self) -> parking_lot::RwLockWriteGuard<'_, TriggersRuntime> {
        self.inner.write()
    }

    pub fn is_active(&self) -> bool {
        self.inner.read().active
    }

    pub fn activate_with(&self, raw_config: Option<&toml::Value>) {
        let (enabled, compiled_count) = {
            let mut guard = self.inner.write();
            guard.config = TriggersConfig::from_toml(raw_config);
            guard.active = true;
            self.engine.set_enabled(guard.config.enabled);
            let count = self.engine.rebuild(&guard.config.rules);
            (guard.config.enabled, count)
        };
        self.sync_observer_interest(true, enabled, compiled_count);
    }

    pub fn deactivate(&self) {
        {
            let mut guard = self.inner.write();
            guard.active = false;
            guard.focused_field = None;
            guard.editor = None;
            guard.expanded_rule_id = None;
            guard.session_badges.clear();
            guard.session_env_overrides.clear();
            guard.pending_notifications.clear();
            guard.session_toasts.clear();
            guard.last_evaluated_seq.clear();
            guard.guardrails.reset_all();
            self.engine.set_enabled(false);
        }
        self.has_pending_auto_sends.store(false, Ordering::Release);
        self.sync_observer_interest(false, false, 0);
        *self.observers.write() = None;
        *self.env_policy.write() = None;
        self.env_policy_dirty.store(false, Ordering::Release);
    }

    pub fn apply_config(&self, config: TriggersConfig) {
        let (active, enabled, compiled_count) = {
            let mut guard = self.inner.write();
            guard.config = config;
            guard.config.migrate_legacy_builtins();
            guard.config.clamp();
            self.engine.set_enabled(guard.config.enabled);
            let count = self.engine.rebuild(&guard.config.rules);
            (guard.active, guard.config.enabled, count)
        };
        self.sync_observer_interest(active, enabled, compiled_count);
    }

    pub fn rebuild_engine(&self) {
        let (active, enabled, compiled_count) = {
            let guard = self.inner.read();
            self.engine.set_enabled(guard.config.enabled);
            let count = self.engine.rebuild(&guard.config.rules);
            (guard.active, guard.config.enabled, count)
        };
        self.sync_observer_interest(active, enabled, compiled_count);
    }

    pub fn register_session(&self, session_id: SessionId, target: &SessionTarget) {
        let mut guard = self.inner.write();
        guard
            .sessions
            .insert(session_id, SessionMatchMetadata::from_target(target));
    }

    /// Updates nested remote command tracking for `session_id`; when exiting back to a local
    /// shell, auto-reverts any nested-remote environment override and clears its `fire_once` lock.
    pub fn update_running_command(
        &self,
        session_id: SessionId,
        command: Option<&str>,
    ) -> Vec<HostAction> {
        let mut guard = self.inner.write();
        let mut reverted = false;
        let entry = guard.sessions.entry(session_id).or_default();
        if let Some(cmd) = command
            && let Some(ctx) = pawsh_core::parse_interactive_remote_command(cmd)
        {
            entry.in_remote_command = true;
            entry.active_remote_host = ctx.target_candidates.first().cloned();
        } else {
            entry.in_remote_command = false;
            entry.active_remote_host = None;
            if let Some(ov) = guard.session_env_overrides.get(&session_id)
                && ov.from_nested_remote
                && let Some(removed) = guard.session_env_overrides.remove(&session_id)
            {
                guard
                    .guardrails
                    .clear_fire_once(session_id, &removed.rule_id);
                reverted = true;
            }
        }
        drop(guard);
        if reverted {
            vec![
                HostAction::RefreshEnvironment,
                HostAction::RefreshSessionVisuals,
                HostAction::NotifyPluginUi,
            ]
        } else {
            Vec::new()
        }
    }

    pub fn update_session_title(&self, session_id: SessionId, title: &str) {
        let mut guard = self.inner.write();
        let entry = guard.sessions.entry(session_id).or_default();
        entry.title = Some(title.to_string());
        if entry.label.is_empty() {
            entry.label = title.to_string();
        }
    }

    pub fn update_session_hostname(&self, session_id: SessionId, hostname: &str) {
        if hostname.trim().is_empty() {
            return;
        }
        let mut guard = self.inner.write();
        let entry = guard.sessions.entry(session_id).or_default();
        entry.hostname = Some(hostname.trim().to_string());
    }

    pub fn notify_user_input(&self, session_id: SessionId) {
        if !self.has_pending_auto_sends.load(Ordering::Acquire) {
            return;
        }
        let mut guard = self.inner.write();
        guard.guardrails.on_user_input(session_id);
        if !guard.guardrails.has_consecutive_auto_sends() {
            self.has_pending_auto_sends.store(false, Ordering::Release);
        }
    }

    /// Evaluates a bounded completed terminal line event non-blockingly and returns the
    /// resulting [`HostAction`]s.
    ///
    /// Deduplicates `(session_id, line_seq, timestamp_ms)` so driving triggers through both
    /// `TerminalOutputObserver` and `HookFlags::ON_LINE_OUTPUT` via `PluginHost::dispatch_line_output`
    /// evaluates each line **exactly once**.
    pub fn evaluate_line_event(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        if !self.engine.is_enabled() || event.text.is_empty() {
            return Vec::new();
        }

        // Fast metadata lookup + O(1) duplicate suppression before releasing read/write lock
        let (meta, now_ms) = {
            let mut guard = self.inner.write();
            if !guard.active || !guard.config.enabled {
                return Vec::new();
            }
            if (event.line_seq != 0 || event.timestamp_ms != 0)
                && guard.last_evaluated_seq.get(&event.session_id)
                    == Some(&(event.line_seq, event.timestamp_ms))
            {
                return Vec::new();
            }
            guard
                .last_evaluated_seq
                .insert(event.session_id, (event.line_seq, event.timestamp_ms));
            let meta = guard
                .sessions
                .get(&event.session_id)
                .cloned()
                .unwrap_or_default();
            let ts = if event.timestamp_ms > 0 {
                event.timestamp_ms
            } else {
                current_unix_ms()
            };
            (meta, ts)
        };

        // Lock-free microsecond two-stage Aho-Corasick + RegexSet evaluation!
        let matches = self.engine.evaluate_line(&event.text, &meta);
        if matches.is_empty() {
            return Vec::new();
        }

        let mut actions = Vec::new();
        let mut queued_notify = false;
        let mut env_changed = false;
        let mut ui_dirty = false;
        let session_label = meta.display_label().to_string();
        let excerpt = truncate_preview(&event.text, 120);

        let mut guard = self.inner.write();
        guard.prune_expired_visuals(now_ms);

        for m in matches {
            // Skip `OverrideEnvPreset` before consuming `fire_once` or writing audit entries
            // when inside an alternate-screen TUI (`vim`, `less`, `man`) or when the built-in
            // banner rule would clobber an explicit SSH host environment tag.
            if matches!(m.rule.action, TriggerAction::OverrideEnvPreset { .. })
                && (event.in_alt_screen
                    || (m.rule.id == "builtin.env.prod_banner"
                        && meta.has_explicit_env
                        && !meta.in_remote_command))
            {
                continue;
            }

            let decision = guard.guardrails.check_and_record(
                &m.rule.id,
                event.session_id,
                m.rule.action.is_send_text(),
                &m.rule.guardrails,
                now_ms,
            );

            match decision {
                GuardrailDecision::Suppressed(reason) => {
                    guard.record_audit(TriggerAuditEntry {
                        timestamp_ms: now_ms,
                        rule_id: m.rule.id.clone(),
                        rule_name: m.rule.name.clone(),
                        session_id: event.session_id,
                        session_label: session_label.clone(),
                        matched_excerpt: excerpt.clone(),
                        action_summary: summarize_action_preview(&m),
                        outcome: TriggerFireOutcome::Suppressed(reason),
                    });
                    ui_dirty = true;
                    continue;
                }
                GuardrailDecision::Allow => {}
            }

            let summary = match &m.rule.action {
                TriggerAction::SendText {
                    text,
                    append_newline,
                    mask_in_log,
                } => {
                    let bytes = render_send_text_bytes(&m, text, *append_newline);
                    self.has_pending_auto_sends.store(true, Ordering::Release);
                    if !bytes.is_empty() {
                        actions.push(HostAction::SendSessionInput {
                            session_id: event.session_id,
                            bytes: bytes.clone(),
                        });
                    }
                    if *mask_in_log {
                        format!("SendText [redacted, {}B]", bytes.len())
                    } else {
                        format!(
                            "SendText {}B: {:?}",
                            bytes.len(),
                            String::from_utf8_lossy(&bytes)
                        )
                    }
                }
                TriggerAction::Notify {
                    title_template,
                    body_template,
                    urgency,
                } => {
                    let title = non_empty_or(m.expand_captures(title_template), &m.rule.name);
                    let body = non_empty_or(m.expand_captures(body_template), &excerpt);
                    let notif = TriggerNotificationEvent {
                        tag: format!("pawsh.trigger.{}.{}", m.rule.id, now_ms),
                        session_id: event.session_id,
                        rule_id: m.rule.id.clone(),
                        title: title.clone(),
                        body,
                        urgency: *urgency,
                        created_at_ms: now_ms,
                        expires_at_ms: now_ms.saturating_add(DEFAULT_TOAST_TTL_MS),
                    };
                    guard.session_toasts.insert(event.session_id, notif.clone());
                    guard.pending_notifications.push_back(notif);
                    queued_notify = true;
                    ui_dirty = true;
                    format!("Notify ({urgency:?}): {title}")
                }
                TriggerAction::HighlightBadge {
                    badge_text,
                    color_hex,
                    ttl_ms,
                } => {
                    let label = non_empty_or(m.expand_captures(badge_text), "ALERT");
                    let color =
                        parse_hex_color(color_hex).unwrap_or_else(|_| RgbColor::new(239, 68, 68));
                    let ttl = (*ttl_ms).clamp(MIN_BADGE_TTL_MS, MAX_BADGE_TTL_MS);
                    guard.session_badges.insert(
                        event.session_id,
                        ActiveSessionBadge {
                            rule_id: m.rule.id.clone(),
                            label: label.clone(),
                            color,
                            created_at_ms: now_ms,
                            expires_at_ms: now_ms.saturating_add(ttl),
                        },
                    );
                    ui_dirty = true;
                    format!("Badge \"{label}\" ({ttl}ms)")
                }
                TriggerAction::OverrideEnvPreset { preset_id } => {
                    let from_nested_remote = meta
                        .transport_id
                        .eq_ignore_ascii_case(pawsh_core::LOCAL_TRANSPORT_ID)
                        && meta.in_remote_command;
                    let style_label = resolve_preset_style(preset_id).label;
                    guard.session_env_overrides.insert(
                        event.session_id,
                        SessionEnvOverride {
                            preset_id: preset_id.clone(),
                            rule_id: m.rule.id.clone(),
                            from_nested_remote,
                        },
                    );
                    env_changed = true;
                    ui_dirty = true;
                    format!("Env Override -> {style_label}")
                }
                TriggerAction::ToggleSessionLogging { mode } => {
                    let cmd = mode.recorder_command_id();
                    actions.push(HostAction::InvokeCommand(CommandId::new(cmd)));
                    ui_dirty = true;
                    format!("Session Logging -> {cmd}")
                }
            };

            guard.record_audit(TriggerAuditEntry {
                timestamp_ms: now_ms,
                rule_id: m.rule.id.clone(),
                rule_name: m.rule.name,
                session_id: event.session_id,
                session_label: session_label.clone(),
                matched_excerpt: excerpt.clone(),
                action_summary: summary,
                outcome: TriggerFireOutcome::Fired,
            });
        }
        drop(guard);

        if queued_notify {
            actions.push(HostAction::plugin_message(
                PLUGIN_ID,
                TriggersMessage::FlushNotifications,
            ));
        }
        if env_changed {
            actions.push(HostAction::RefreshEnvironment);
            actions.push(HostAction::RefreshSessionVisuals);
        }
        if ui_dirty {
            actions.push(HostAction::NotifyPluginUi);
        }
        actions
    }

    /// Runs the compiled engine against a sample line and optional sample host without firing
    /// real PTY/notification actions or mutating guardrail counters.
    pub fn test_sample_line(&self, line: &str, sample_host: &str) -> Vec<RuleTestResult> {
        let meta = SessionMatchMetadata::from_sample_host(sample_host);
        let compiled = self.engine.snapshot();
        compiled
            .evaluate_line(line, &meta)
            .into_iter()
            .map(|m| {
                let mut captures = Vec::new();
                for (idx, val) in m.numbered_groups.iter().enumerate().skip(1) {
                    if let Some(v) = val {
                        captures.push((format!("${idx}"), v.clone()));
                    }
                }
                for (k, v) in &m.named_groups {
                    captures.push((format!("${{{k}}}"), v.clone()));
                }
                let preview_action = summarize_action_preview(&m);
                RuleTestResult {
                    rule_id: m.rule.id,
                    rule_name: m.rule.name,
                    matched_text: m.matched_text,
                    captures,
                    preview_action,
                }
            })
            .collect()
    }

    pub fn active_badge_for(
        &self,
        session_id: SessionId,
        now_ms: u64,
    ) -> Option<ActiveSessionBadge> {
        self.inner
            .read()
            .session_badges
            .get(&session_id)
            .filter(|b| !b.is_expired(now_ms))
            .cloned()
    }

    pub fn active_toast_for(
        &self,
        session_id: SessionId,
        now_ms: u64,
    ) -> Option<TriggerNotificationEvent> {
        self.inner
            .read()
            .session_toasts
            .get(&session_id)
            .filter(|t| now_ms < t.expires_at_ms)
            .cloned()
    }

    pub fn env_override_for_session(
        &self,
        session_id: SessionId,
    ) -> Option<EnvironmentVisualStyle> {
        self.inner
            .read()
            .session_env_overrides
            .get(&session_id)
            .map(|ov| resolve_preset_style(&ov.preset_id))
    }

    /// Resolves a session-scoped trigger environment override through the active
    /// [`EnvironmentStylePolicy`] (from `pawsh.env_isolation`) when present, respecting master
    /// toggles, layer switches, disabled rules, and explicit per-host opt-out.
    pub fn resolve_session_env_style(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if target
            .payload
            .get("environment")
            .and_then(|v| v.as_object())
            .and_then(|env_obj| env_obj.get("enabled"))
            .and_then(serde_json::Value::as_bool)
            == Some(false)
        {
            return None;
        }
        let preset_id = self
            .inner
            .read()
            .session_env_overrides
            .get(&session_id)
            .map(|ov| ov.preset_id.clone())?;
        let policy = self.env_policy.read().clone();
        if let Some(policy) = policy {
            policy.resolve_override_preset(&preset_id, target)
        } else {
            Some(resolve_preset_style(&preset_id))
        }
    }

    pub fn drain_pending_notifications(&self) -> Vec<TriggerNotificationEvent> {
        self.inner.write().pending_notifications.drain(..).collect()
    }

    pub fn guardrail_status(&self) -> GuardrailStatusSnapshot {
        self.inner.read().guardrails.status_snapshot()
    }
}

/// Resolves an environment preset string (`prod`, `staging`, `dev`, `testing`, `sandbox`, or custom)
/// into an [`EnvironmentVisualStyle`].
pub fn resolve_preset_style(preset_id: &str) -> EnvironmentVisualStyle {
    if let Some(builtin) = EnvironmentVisualStyle::preset(preset_id) {
        return builtin;
    }
    let clean = preset_id.trim();
    let label = if clean.is_empty() {
        "ENV".to_string()
    } else {
        clean.to_ascii_uppercase()
    };
    EnvironmentVisualStyle {
        id: clean.to_ascii_lowercase(),
        label: label.clone(),
        titlebar_tint: Some(RgbColor::from_u32(0x2563EB)),
        titlebar_tint_alpha: 0.18,
        border_color: Some(RgbColor::from_u32(0x3B82F6)),
        border_width_px: 1.5,
        watermark_text: Some(label),
        watermark_opacity: 0.045,
        tab_accent: Some(RgbColor::from_u32(0x60A5FA)),
        require_broadcast_confirm: false,
    }
}

fn non_empty_or(candidate: String, fallback: &str) -> String {
    if candidate.trim().is_empty() {
        fallback.to_string()
    } else {
        candidate
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub fn summarize_action_preview(m: &TriggerMatch) -> String {
    match &m.rule.action {
        TriggerAction::SendText {
            text,
            append_newline,
            mask_in_log,
        } => {
            let bytes = render_send_text_bytes(m, text, *append_newline);
            if *mask_in_log {
                format!("SendText [redacted, {}B]", bytes.len())
            } else {
                format!("SendText: {:?}", String::from_utf8_lossy(&bytes))
            }
        }
        TriggerAction::Notify {
            title_template,
            body_template,
            urgency,
        } => {
            let t = m.expand_captures(title_template);
            let b = m.expand_captures(body_template);
            format!("Notify ({urgency:?}): {t} — {b}")
        }
        TriggerAction::HighlightBadge {
            badge_text,
            color_hex,
            ttl_ms,
        } => {
            let label = m.expand_captures(badge_text);
            format!("Badge \"{label}\" ({color_hex}, {ttl_ms}ms)")
        }
        TriggerAction::OverrideEnvPreset { preset_id } => {
            format!("Env Preset -> {}", preset_id.to_ascii_uppercase())
        }
        TriggerAction::ToggleSessionLogging { mode } => {
            format!("Session Logging -> {}", mode.recorder_command_id())
        }
    }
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
        let save = self.shared.read().save_config_action();
        Ok(vec![save, HostAction::NotifyPluginUi])
    }
}
