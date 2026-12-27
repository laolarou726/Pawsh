//! Decoupled SSH Host-Group discovery, command hazard classification, mandatory PROD/STAGING
//! safety gating, bounded concurrent execution (reusing live SSH sessions or opening bounded
//! exec sessions with timeout & cancel), P1.5 secret redaction, and report generation for
//! `pawsh.snippets`.
//!
//! Discovers saved SSH hosts strictly via `ServiceRegistry` (`RwLock<Vec<SshProfile>>` and
//! `SshSessionRegistry` from Layer-2 `pawsh-ssh`) with ZERO compile-time coupling to
//! `pawsh-plugin-ssh`.

use parking_lot::RwLock;
use pawsh_core::{SecretRedactor, SessionId};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandExecutionInterceptor, CommandInterceptDecision, GuardSeverity,
};
use pawsh_ssh::{
    EnvironmentPreset, LiveSshSession, ProfileId, ProfileJumpHostResolver, SshClient,
    SshConnectOptions, SshProfile, SshSessionRegistry,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore, watch};

/// Default bounded concurrent host executions per run.
pub const DEFAULT_GROUP_CONCURRENCY: usize = 4;
/// Maximum allowed concurrent host executions per run.
pub const MAX_GROUP_CONCURRENCY: usize = 8;
/// Default per-host connect + exec timeout in seconds.
pub const DEFAULT_HOST_TIMEOUT_SECS: u64 = 30;
/// Minimum per-host timeout in seconds.
pub const MIN_HOST_TIMEOUT_SECS: u64 = 5;
/// Maximum per-host timeout in seconds.
pub const MAX_HOST_TIMEOUT_SECS: u64 = 300;
/// Maximum bytes retained per stream (`stdout` / `stderr`) per host.
pub const MAX_HOST_OUTPUT_BYTES: usize = 64 * 1024;
/// Virtual group name for saved SSH hosts without an explicit folder/group.
pub const UNGROUPED_HOST_GROUP: &str = "Ungrouped";

/// Resolved environment tier of a target SSH host.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostEnvTier {
    Prod,
    Staging,
    #[default]
    Dev,
    Testing,
    Sandbox,
    Other(String),
}

impl HostEnvTier {
    #[inline]
    pub const fn is_elevated(&self) -> bool {
        matches!(self, Self::Prod | Self::Staging)
    }

    #[inline]
    pub const fn is_prod(&self) -> bool {
        matches!(self, Self::Prod)
    }

    #[inline]
    pub const fn is_staging(&self) -> bool {
        matches!(self, Self::Staging)
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Prod => "PROD",
            Self::Staging => "STAGING",
            Self::Dev => "DEV",
            Self::Testing => "TEST",
            Self::Sandbox => "SANDBOX",
            Self::Other(s) => s.as_str(),
        }
    }

    pub fn env_tag_slug(&self) -> &str {
        match self {
            Self::Prod => "prod",
            Self::Staging => "staging",
            Self::Dev => "dev",
            Self::Testing => "testing",
            Self::Sandbox => "sandbox",
            Self::Other(s) => s.as_str(),
        }
    }

    /// Resolves environment tier from an [`SshProfile`], respecting explicit environment tags
    /// first and conservatively inferring PROD/STAGING from host/group naming conventions so
    /// untagged production hosts never silently bypass safety guards.
    pub fn from_profile(profile: &SshProfile) -> Self {
        if let Some(tag) = profile.environment.as_ref().filter(|e| e.enabled) {
            return match &tag.preset {
                EnvironmentPreset::Production => Self::Prod,
                EnvironmentPreset::Staging => Self::Staging,
                EnvironmentPreset::Development => Self::Dev,
                EnvironmentPreset::Testing => Self::Testing,
                EnvironmentPreset::Sandbox => Self::Sandbox,
                EnvironmentPreset::Custom(name) => {
                    let lower = name.trim().to_ascii_lowercase();
                    if lower.contains("prod") {
                        Self::Prod
                    } else if lower.contains("stag") {
                        Self::Staging
                    } else {
                        Self::Other(name.clone())
                    }
                }
            };
        }

        let haystacks = [
            profile.name.as_str(),
            profile.host.as_str(),
            profile.group.as_deref().unwrap_or(""),
        ];
        for h in haystacks {
            if matches_env_token(h, &["prod", "production", "prd"]) {
                return Self::Prod;
            }
        }
        for h in haystacks {
            if matches_env_token(h, &["staging", "stage", "stg"]) {
                return Self::Staging;
            }
        }
        Self::Dev
    }
}

fn matches_env_token(haystack: &str, tokens: &[&str]) -> bool {
    let lower = haystack.to_ascii_lowercase();
    for segment in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tokens.contains(&segment) {
            return true;
        }
    }
    false
}

/// Resolved target host belonging to an SSH host group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostGroupMember {
    pub profile_id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub group: Option<String>,
    pub env_tier: HostEnvTier,
    pub has_live_session: bool,
    pub profile: Option<SshProfile>,
}

impl HostGroupMember {
    pub fn display_address(&self) -> String {
        if self.port == 22 {
            if self.username.is_empty() {
                self.host.clone()
            } else {
                format!("{}@{}", self.username, self.host)
            }
        } else if self.username.is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("{}@{}:{}", self.username, self.host, self.port)
        }
    }
}

/// Discovered SSH host group / folder and its resolved member hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostGroupInfo {
    pub group_name: String,
    pub hosts: Vec<HostGroupMember>,
}

impl HostGroupInfo {
    pub fn live_count(&self) -> usize {
        self.hosts.iter().filter(|h| h.has_live_session).count()
    }

    pub fn prod_count(&self) -> usize {
        self.hosts.iter().filter(|h| h.env_tier.is_prod()).count()
    }

    pub fn staging_count(&self) -> usize {
        self.hosts
            .iter()
            .filter(|h| h.env_tier.is_staging())
            .count()
    }
}

/// Discovers SSH host groups from the shared `SshProfile` snapshot and checks which members
/// already have connected sessions in `live_sessions`.
pub fn discover_host_groups(
    profiles: &[SshProfile],
    live_sessions: Option<&SshSessionRegistry>,
) -> Vec<HostGroupInfo> {
    let mut seen_ids = HashSet::new();
    let mut grouped: BTreeMap<String, Vec<HostGroupMember>> = BTreeMap::new();

    for profile in profiles {
        let pid = profile.id.as_str().to_string();
        if !seen_ids.insert(pid.clone()) {
            continue;
        }
        let has_live_session = live_sessions.is_some_and(|reg| {
            reg.find_by_profile(&profile.id)
                .iter()
                .any(LiveSshSession::is_connected)
        });
        let group_key = profile
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map_or_else(|| UNGROUPED_HOST_GROUP.to_string(), ToString::to_string);

        let member = HostGroupMember {
            profile_id: pid,
            name: profile.display_name(),
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            group: profile.group.clone(),
            env_tier: HostEnvTier::from_profile(profile),
            has_live_session,
            profile: Some(profile.clone()),
        };
        grouped.entry(group_key).or_default().push(member);
    }

    let mut groups: Vec<HostGroupInfo> = grouped
        .into_iter()
        .map(|(group_name, mut hosts)| {
            hosts.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            });
            HostGroupInfo { group_name, hosts }
        })
        .collect();

    groups.sort_by(|a, b| {
        let a_ungrouped = a.group_name == UNGROUPED_HOST_GROUP;
        let b_ungrouped = b.group_name == UNGROUPED_HOST_GROUP;
        a_ungrouped.cmp(&b_ungrouped).then_with(|| {
            a.group_name
                .to_ascii_lowercase()
                .cmp(&b.group_name.to_ascii_lowercase())
        })
    });
    groups
}

/// Four-tier command hazard severity assigned during host-group pre-flight checks.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SnippetHazardLevel {
    #[default]
    Safe,
    Caution,
    Dangerous,
    Critical,
}

impl SnippetHazardLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Caution => "caution",
            Self::Dangerous => "dangerous",
            Self::Critical => "critical",
        }
    }

    pub const fn escalate(self) -> Self {
        match self {
            Self::Safe => Self::Caution,
            Self::Caution => Self::Dangerous,
            Self::Dangerous | Self::Critical => Self::Critical,
        }
    }
}

struct HazardPattern {
    regex: Regex,
    level: SnippetHazardLevel,
    reason: &'static str,
}

static SNIPPET_HAZARD_PATTERNS: OnceLock<Vec<HazardPattern>> = OnceLock::new();

fn hazard_patterns() -> &'static [HazardPattern] {
    SNIPPET_HAZARD_PATTERNS.get_or_init(|| {
        let specs: &[(&str, SnippetHazardLevel, &str)] = &[
            (
                r"(?i)\brm\s+(?:(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|-[a-z]*r\b\s+-[a-z]*f|-[a-z]*f\b\s+-[a-z]*r|--recursive\s+--force|--force\s+--recursive)(?:\s+--[a-z0-9-]+)*)\s+(/($|\s|\*)|~|\$HOME\b)",
                SnippetHazardLevel::Critical,
                "Catastrophic recursive root or home deletion",
            ),
            (
                r"(?i)\b(mkfs(\.[a-z0-9]+)?|fdisk|parted)\b|\bdd\b[^\r\n;|&]*\b(if=|of=/dev/)",
                SnippetHazardLevel::Critical,
                "Low-level disk or filesystem overwrite",
            ),
            (
                r"(?i)\b(drop\s+table|drop\s+database|truncate\s+table)\b",
                SnippetHazardLevel::Critical,
                "Destructive SQL schema or table drop",
            ),
            (
                r"(?i)\b(shutdown|reboot|poweroff|halt|Stop-Computer|Restart-Computer)\b",
                SnippetHazardLevel::Critical,
                "Host power-off or reboot command",
            ),
            (
                r"(?i)\bterraform\s+destroy\b",
                SnippetHazardLevel::Critical,
                "Infrastructure teardown (terraform destroy)",
            ),
            (
                r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:",
                SnippetHazardLevel::Critical,
                "Shell fork bomb",
            ),
            (
                r"(?i)(curl|wget)[^\r\n|]+\|\s*(sudo\s+)?(sh|bash|zsh|pwsh|iex)\b",
                SnippetHazardLevel::Critical,
                "Piping remote script directly into shell",
            ),
            (
                r"(?i)\brm\s+(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|-[a-z]*r\b\s+-[a-z]*f|-[a-z]*f\b\s+-[a-z]*r|--recursive\s+--force|--force\s+--recursive)\b",
                SnippetHazardLevel::Dangerous,
                "Recursive forced file deletion",
            ),
            (
                r"(?i)\bkubectl\s+delete\b",
                SnippetHazardLevel::Dangerous,
                "Kubernetes resource deletion",
            ),
            (
                r"(?i)\b(sudo|doas|su\s+-)\b",
                SnippetHazardLevel::Dangerous,
                "Privileged superuser execution",
            ),
            (
                r"(?i)\b(systemctl\s+(stop|disable|restart|mask)|kill\s+-9|killall|pkill)\b",
                SnippetHazardLevel::Dangerous,
                "Service or process termination",
            ),
            (
                r"(?i)\bdocker\s+(rm\s+-f|system\s+prune|volume\s+prune)\b",
                SnippetHazardLevel::Dangerous,
                "Forced container or Docker volume pruning",
            ),
            (
                r"(?i)\b(rm|mv|cp|mkdir|rmdir|chmod|chown|sed\s+-i|tee\s+)\b|>>?\s*[^\s&]",
                SnippetHazardLevel::Caution,
                "Filesystem or state modification",
            ),
            (
                r"(?i)\b(apt(-get)?|dnf|yum|apk|pacman|brew|npm|pip3?)\s+(install|remove|uninstall|upgrade)\b",
                SnippetHazardLevel::Caution,
                "Package manager mutation",
            ),
        ];
        specs
            .iter()
            .filter_map(|&(pat, level, reason)| {
                Regex::new(pat).ok().map(|regex| HazardPattern {
                    regex,
                    level,
                    reason,
                })
            })
            .collect()
    })
}

/// Pre-flight safety & env-isolation assessment for executing a snippet on a host group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostGroupSafetyAssessment {
    pub hazard_level: SnippetHazardLevel,
    pub reasons: Vec<String>,
    pub prod_host_count: usize,
    pub staging_host_count: usize,
    /// `true` whenever elevated environments (`PROD`/`STAGING`) or `Dangerous`/`Critical` hazard applies.
    pub requires_checkbox_confirm: bool,
    /// Mandatory typed phrase (`"PROD"` or `"STAGING"`, or interceptor phrase) when elevated.
    pub required_typed_phrase: Option<String>,
    /// Set when an active `CommandExecutionInterceptor` unconditionally blocks execution.
    pub blocked_reason: Option<String>,
}

/// Guard rejection returned when pre-flight confirmation requirements are not satisfied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostGroupGuardError {
    EmptyCommand,
    NoTargetHosts,
    BlockedByPolicy(String),
    CheckboxConfirmationRequired,
    TypedConfirmationMismatch { expected: String },
}

impl std::fmt::Display for HostGroupGuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyCommand => write!(f, "Command cannot be empty"),
            Self::NoTargetHosts => write!(f, "Select a host group containing at least one host"),
            Self::BlockedByPolicy(reason) => write!(f, "Blocked by safety policy: {reason}"),
            Self::CheckboxConfirmationRequired => {
                write!(
                    f,
                    "Explicit confirmation checkbox is required before execution"
                )
            }
            Self::TypedConfirmationMismatch { expected } => {
                write!(
                    f,
                    "Type \"{expected}\" to confirm execution on protected hosts"
                )
            }
        }
    }
}

impl std::error::Error for HostGroupGuardError {}

/// Classifies command hazards, counts protected `PROD`/`STAGING` hosts, and consults any
/// registered [`CommandExecutionInterceptor`] (e.g. `pawsh.env_isolation`) across every target.
pub fn assess_host_group_execution(
    rendered_command: &str,
    members: &[HostGroupMember],
    interceptor: Option<&dyn CommandExecutionInterceptor>,
) -> HostGroupSafetyAssessment {
    let mut hazard_level = SnippetHazardLevel::Safe;
    let mut reasons = Vec::new();

    for rule in hazard_patterns() {
        if rule.regex.is_match(rendered_command) {
            if rule.level > hazard_level {
                hazard_level = rule.level;
            }
            if !reasons.iter().any(|r| r == rule.reason) {
                reasons.push(rule.reason.to_string());
            }
        }
    }

    let prod_host_count = members.iter().filter(|m| m.env_tier.is_prod()).count();
    let staging_host_count = members.iter().filter(|m| m.env_tier.is_staging()).count();

    if prod_host_count > 0 {
        hazard_level = hazard_level.escalate().max(SnippetHazardLevel::Caution);
        reasons.push(format!(
            "Targets {prod_host_count} protected PROD host(s) — typed confirmation required"
        ));
    } else if staging_host_count > 0 {
        hazard_level = hazard_level.max(SnippetHazardLevel::Caution);
        reasons.push(format!(
            "Targets {staging_host_count} protected STAGING host(s) — typed confirmation required"
        ));
    }

    let mut required_typed_phrase = if prod_host_count > 0 {
        Some("PROD".to_string())
    } else if staging_host_count > 0 {
        Some("STAGING".to_string())
    } else {
        None
    };

    let mut blocked_reason: Option<String> = None;

    if let Some(guard_svc) = interceptor {
        for member in members {
            let ctx = CommandExecutionContext {
                session_id: SessionId::new(),
                pane_id: None,
                command: rendered_command.to_string(),
                cwd: None,
                transport_id: "ssh".to_string(),
                session_label: member.name.clone(),
                env_tag: Some(member.env_tier.env_tag_slug().to_string()),
                from_paste: true,
            };
            match guard_svc.evaluate(&ctx) {
                CommandInterceptDecision::Allow => {}
                CommandInterceptDecision::Confirm {
                    reason,
                    severity,
                    require_typed_confirmation,
                    ..
                } => {
                    let mapped = match severity {
                        GuardSeverity::Warning => SnippetHazardLevel::Caution,
                        GuardSeverity::High => SnippetHazardLevel::Dangerous,
                        GuardSeverity::Critical => SnippetHazardLevel::Critical,
                    };
                    if mapped > hazard_level {
                        hazard_level = mapped;
                    }
                    if !reasons.iter().any(|r| r == &reason) {
                        reasons.push(reason);
                    }
                    if required_typed_phrase.is_none()
                        && let Some(phrase) = require_typed_confirmation
                        && !phrase.trim().is_empty()
                    {
                        required_typed_phrase = Some(phrase);
                    }
                }
                CommandInterceptDecision::Block { reason, .. } => {
                    hazard_level = SnippetHazardLevel::Critical;
                    if blocked_reason.is_none() {
                        blocked_reason = Some(reason.clone());
                    }
                    if !reasons.iter().any(|r| r == &reason) {
                        reasons.push(reason);
                    }
                }
            }
        }
    }

    let requires_checkbox_confirm = prod_host_count > 0
        || staging_host_count > 0
        || hazard_level >= SnippetHazardLevel::Dangerous
        || required_typed_phrase.is_some();

    HostGroupSafetyAssessment {
        hazard_level,
        reasons,
        prod_host_count,
        staging_host_count,
        requires_checkbox_confirm,
        required_typed_phrase,
        blocked_reason,
    }
}

/// Validates pre-flight confirmation state. Cannot be bypassed before spawning execution!
pub fn validate_preflight_confirmation(
    rendered_command: &str,
    members: &[HostGroupMember],
    assessment: &HostGroupSafetyAssessment,
    checkbox_confirmed: bool,
    typed_confirmation: &str,
) -> Result<(), HostGroupGuardError> {
    if rendered_command.trim().is_empty() {
        return Err(HostGroupGuardError::EmptyCommand);
    }
    if members.is_empty() {
        return Err(HostGroupGuardError::NoTargetHosts);
    }
    if let Some(reason) = &assessment.blocked_reason {
        return Err(HostGroupGuardError::BlockedByPolicy(reason.clone()));
    }
    if assessment.requires_checkbox_confirm && !checkbox_confirmed {
        return Err(HostGroupGuardError::CheckboxConfirmationRequired);
    }
    if let Some(expected) = &assessment.required_typed_phrase
        && !typed_confirmation
            .trim()
            .eq_ignore_ascii_case(expected.trim())
    {
        return Err(HostGroupGuardError::TypedConfirmationMismatch {
            expected: expected.clone(),
        });
    }
    Ok(())
}

/// Lifecycle state of a single host inside a Host-Group snippet execution run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostExecStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
}

impl HostExecStatus {
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::TimedOut | Self::Cancelled
        )
    }

    pub const fn is_retryable_failure(self) -> bool {
        matches!(self, Self::Failed | Self::TimedOut | Self::Cancelled)
    }
}

/// Filter chips shown in the searchable Host-Group Execution Summary Panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostResultFilter {
    #[default]
    All,
    Succeeded,
    Failed,
    Running,
}

impl HostResultFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Succeeded, Self::Failed, Self::Running];

    pub fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Succeeded => 1,
            Self::Failed => 2,
            Self::Running => 3,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Succeeded,
            2 => Self::Failed,
            3 => Self::Running,
            _ => Self::All,
        }
    }
}

/// Collected per-host execution outcome (with bounded & P1.5-redacted stdout/stderr).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostExecResult {
    pub profile_id: String,
    pub host_name: String,
    pub host_address: String,
    pub env_tier: HostEnvTier,
    pub status: HostExecStatus,
    pub reused_live_session: bool,
    pub exit_code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub redacted_count: usize,
    pub error_message: Option<String>,
    pub duration_ms: u64,
}

impl HostExecResult {
    pub fn pending(member: &HostGroupMember) -> Self {
        Self {
            profile_id: member.profile_id.clone(),
            host_name: member.name.clone(),
            host_address: member.display_address(),
            env_tier: member.env_tier.clone(),
            status: HostExecStatus::Pending,
            reused_live_session: member.has_live_session,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            redacted_count: 0,
            error_message: None,
            duration_ms: 0,
        }
    }
}

/// Execution parameters validated by pre-flight confirmation.
#[derive(Clone, Debug)]
pub struct HostGroupExecutionPlan {
    pub snippet_id: String,
    pub snippet_title: String,
    pub group_name: String,
    pub rendered_command: String,
    pub members: Vec<HostGroupMember>,
    pub max_concurrency: usize,
    pub per_host_timeout: Duration,
    pub redact_output: bool,
}

/// Point-in-time read-only snapshot of an active or completed Host-Group execution run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostGroupRunSnapshot {
    pub run_id: u64,
    pub snippet_id: String,
    pub snippet_title: String,
    pub group_name: String,
    pub rendered_command: String,
    pub redact_output: bool,
    pub started_unix_ms: u64,
    pub finished_unix_ms: Option<u64>,
    pub cancelled: bool,
    pub results: Vec<HostExecResult>,
}

impl HostGroupRunSnapshot {
    pub fn total_count(&self) -> usize {
        self.results.len()
    }

    pub fn succeeded_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.status == HostExecStatus::Succeeded)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.status.is_retryable_failure())
            .count()
    }

    pub fn running_count(&self) -> usize {
        self.results
            .iter()
            .filter(|r| matches!(r.status, HostExecStatus::Running | HostExecStatus::Pending))
            .count()
    }

    pub fn total_redacted_secrets(&self) -> usize {
        self.results.iter().map(|r| r.redacted_count).sum()
    }

    pub fn is_finished(&self) -> bool {
        self.finished_unix_ms.is_some() || self.results.iter().all(|r| r.status.is_terminal())
    }
}

/// Filters `snapshot.results` by free-text query (host name, address, stdout, stderr, error)
/// and status filter chip.
pub fn filter_host_results<'a>(
    snapshot: &'a HostGroupRunSnapshot,
    query: &str,
    status_filter: HostResultFilter,
) -> Vec<(usize, &'a HostExecResult)> {
    let q = query.trim().to_ascii_lowercase();
    snapshot
        .results
        .iter()
        .enumerate()
        .filter(|(_, res)| {
            let status_ok = match status_filter {
                HostResultFilter::All => true,
                HostResultFilter::Succeeded => res.status == HostExecStatus::Succeeded,
                HostResultFilter::Failed => res.status.is_retryable_failure(),
                HostResultFilter::Running => {
                    matches!(
                        res.status,
                        HostExecStatus::Running | HostExecStatus::Pending
                    )
                }
            };
            if !status_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            res.host_name.to_ascii_lowercase().contains(&q)
                || res.host_address.to_ascii_lowercase().contains(&q)
                || res.stdout.to_ascii_lowercase().contains(&q)
                || res.stderr.to_ascii_lowercase().contains(&q)
                || res
                    .error_message
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains(&q))
        })
        .collect()
}

/// Raw single-host outcome returned by [`HostExecBackend::exec_on_host`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendHostOutcome {
    pub reused_live_session: bool,
    pub exit_code: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub error_message: Option<String>,
}

/// Decoupled single-host execution backend (live SSH implementation + deterministic test stubs).
pub trait HostExecBackend: Send + Sync + 'static {
    fn exec_on_host<'a>(
        &'a self,
        member: &'a HostGroupMember,
        command: &'a str,
        timeout: Duration,
        cancel_rx: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = BackendHostOutcome> + Send + 'a>>;
}

/// Production SSH execution backend reusing live sessions from [`SshSessionRegistry`] or
/// opening a bounded standalone [`SshClient::connect`] exec session and deterministically
/// disconnecting afterward so zero sockets leak.
pub struct SshHostExecBackend {
    session_registry: Option<Arc<SshSessionRegistry>>,
    all_profiles: Vec<SshProfile>,
}

impl SshHostExecBackend {
    pub fn new(
        session_registry: Option<Arc<SshSessionRegistry>>,
        all_profiles: Vec<SshProfile>,
    ) -> Self {
        Self {
            session_registry,
            all_profiles,
        }
    }
}

impl HostExecBackend for SshHostExecBackend {
    fn exec_on_host<'a>(
        &'a self,
        member: &'a HostGroupMember,
        command: &'a str,
        timeout: Duration,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = BackendHostOutcome> + Send + 'a>> {
        let registry = self.session_registry.clone();
        let all_profiles = self.all_profiles.clone();
        Box::pin(async move {
            if *cancel_rx.borrow() {
                return BackendHostOutcome {
                    reused_live_session: false,
                    exit_code: None,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    timed_out: false,
                    error_message: Some("Cancelled".to_string()),
                };
            }

            // 1. Attempt to reuse an already connected LiveSshSession for this profile.
            let profile_id = ProfileId::from_slug(member.profile_id.clone());
            let live_opt = registry.as_ref().and_then(|reg| {
                reg.find_by_profile(&profile_id)
                    .into_iter()
                    .find(LiveSshSession::is_connected)
            });

            let (session, reused_live_session, disconnect_after) = if let Some(live) = live_opt {
                (live, true, false)
            } else {
                let Some(profile) = member.profile.clone() else {
                    return BackendHostOutcome {
                        reused_live_session: false,
                        exit_code: None,
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                        timed_out: false,
                        error_message: Some("SSH profile details unavailable".to_string()),
                    };
                };
                let opts = SshConnectOptions {
                    connect_timeout: timeout,
                    jump_resolver: Arc::new(ProfileJumpHostResolver::new(all_profiles)),
                    ..Default::default()
                };

                let connect_fut = SshClient::connect(profile, opts);
                let connected = tokio::select! {
                    res = tokio::time::timeout(timeout, connect_fut) => {
                        match res {
                            Ok(Ok(sess)) => Ok(sess),
                            Ok(Err(err)) => Err((false, err.to_string())),
                            Err(_) => Err((true, format!("SSH connect timed out after {}s", timeout.as_secs()))),
                        }
                    }
                    () = wait_cancelled(&mut cancel_rx) => {
                        return BackendHostOutcome {
                            reused_live_session: false,
                            exit_code: None,
                            stdout: Vec::new(),
                            stderr: Vec::new(),
                            timed_out: false,
                            error_message: Some("Cancelled".to_string()),
                        };
                    }
                };
                match connected {
                    Ok(sess) => (sess, false, true),
                    Err((timed_out, msg)) => {
                        return BackendHostOutcome {
                            reused_live_session: false,
                            exit_code: None,
                            stdout: Vec::new(),
                            stderr: Vec::new(),
                            timed_out,
                            error_message: Some(msg),
                        };
                    }
                }
            };

            let exec_fut = session.exec_oneshot(command, timeout);
            let outcome = tokio::select! {
                res = tokio::time::timeout(timeout, exec_fut) => {
                    match res {
                        Ok(Ok(out)) => BackendHostOutcome {
                            reused_live_session,
                            exit_code: out.exit_status,
                            stdout: out.stdout,
                            stderr: out.stderr,
                            timed_out: false,
                            error_message: None,
                        },
                        Ok(Err(err)) => {
                            let err_str = err.to_string();
                            let is_timeout =
                                err_str.to_ascii_lowercase().contains("timed out")
                                    || err_str.to_ascii_lowercase().contains("timeout");
                            BackendHostOutcome {
                                reused_live_session,
                                exit_code: None,
                                stdout: Vec::new(),
                                stderr: Vec::new(),
                                timed_out: is_timeout,
                                error_message: Some(err_str),
                            }
                        }
                        Err(_) => BackendHostOutcome {
                            reused_live_session,
                            exit_code: None,
                            stdout: Vec::new(),
                            stderr: Vec::new(),
                            timed_out: true,
                            error_message: Some(format!(
                                "Command timed out after {}s",
                                timeout.as_secs()
                            )),
                        },
                    }
                }
                () = wait_cancelled(&mut cancel_rx) => BackendHostOutcome {
                    reused_live_session,
                    exit_code: None,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    timed_out: false,
                    error_message: Some("Cancelled".to_string()),
                },
            };

            if disconnect_after {
                session.disconnect().await;
            }
            outcome
        })
    }
}

pub(crate) async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    loop {
        if *cancel_rx.borrow() {
            return;
        }
        if cancel_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Shared live run state updated incrementally from background Tokio tasks with event-driven
/// GPUI wakeup notifications (`ui_notify` + `revision`).
pub struct HostGroupRunTracker {
    snapshot: RwLock<HostGroupRunSnapshot>,
    members: Vec<HostGroupMember>,
    plan: HostGroupExecutionPlan,
    cancel_tx: watch::Sender<bool>,
    revision: Arc<AtomicU64>,
    notify: Arc<Notify>,
}

impl HostGroupRunTracker {
    pub fn new(run_id: u64, plan: HostGroupExecutionPlan) -> Self {
        let results = plan.members.iter().map(HostExecResult::pending).collect();
        let snapshot = HostGroupRunSnapshot {
            run_id,
            snippet_id: plan.snippet_id.clone(),
            snippet_title: plan.snippet_title.clone(),
            group_name: plan.group_name.clone(),
            rendered_command: plan.rendered_command.clone(),
            redact_output: plan.redact_output,
            started_unix_ms: pawsh_core::time::unix_epoch_ms(),
            finished_unix_ms: None,
            cancelled: false,
            results,
        };
        let (cancel_tx, _) = watch::channel(false);
        Self {
            snapshot: RwLock::new(snapshot),
            members: plan.members.clone(),
            plan,
            cancel_tx,
            revision: Arc::new(AtomicU64::new(1)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn snapshot(&self) -> HostGroupRunSnapshot {
        self.snapshot.read().clone()
    }

    pub fn plan(&self) -> &HostGroupExecutionPlan {
        &self.plan
    }

    pub fn members(&self) -> &[HostGroupMember] {
        &self.members
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn revision_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.revision)
    }

    pub fn notify_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    pub fn cancel_receiver(&self) -> watch::Receiver<bool> {
        self.cancel_tx.subscribe()
    }

    /// Cancels all pending and in-flight host executions immediately.
    pub fn cancel(&self) {
        let _ = self.cancel_tx.send(true);
        {
            let mut snap = self.snapshot.write();
            snap.cancelled = true;
            for r in &mut snap.results {
                if !r.status.is_terminal() {
                    r.status = HostExecStatus::Cancelled;
                    if r.error_message.is_none() {
                        r.error_message = Some("Cancelled".to_string());
                    }
                }
            }
            if snap.finished_unix_ms.is_none() {
                snap.finished_unix_ms = Some(pawsh_core::time::unix_epoch_ms());
            }
        }
        self.bump();
    }

    /// Marks every non-terminal host as failed with `reason` (used when background runtime
    /// startup fails so the summary panel never stays stuck in "Running").
    pub fn fail_all_pending(&self, reason: &str) {
        let _ = self.cancel_tx.send(true);
        {
            let mut snap = self.snapshot.write();
            for r in &mut snap.results {
                if !r.status.is_terminal() {
                    r.status = HostExecStatus::Failed;
                    r.error_message = Some(reason.to_string());
                }
            }
            if snap.finished_unix_ms.is_none() {
                snap.finished_unix_ms = Some(pawsh_core::time::unix_epoch_ms());
            }
        }
        self.bump();
    }

    /// Returns a retry [`HostGroupExecutionPlan`] containing ONLY failed / timed-out / cancelled members.
    pub fn retry_failed_plan(&self) -> Option<HostGroupExecutionPlan> {
        let snap = self.snapshot.read();
        let failed_ids: HashSet<&str> = snap
            .results
            .iter()
            .filter(|r| r.status.is_retryable_failure())
            .map(|r| r.profile_id.as_str())
            .collect();
        if failed_ids.is_empty() {
            return None;
        }
        let retry_members: Vec<HostGroupMember> = self
            .members
            .iter()
            .filter(|m| failed_ids.contains(m.profile_id.as_str()))
            .cloned()
            .collect();
        if retry_members.is_empty() {
            return None;
        }
        Some(HostGroupExecutionPlan {
            members: retry_members,
            ..self.plan.clone()
        })
    }

    fn bump(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.notify.notify_waiters();
    }
}

/// Executes `tracker`'s [`HostGroupExecutionPlan`] across all target hosts with bounded
/// concurrency (`Semaphore`), cancellation, per-host timeouts, bounded output, and P1.5 redaction.
pub async fn run_host_group_plan(
    tracker: Arc<HostGroupRunTracker>,
    backend: Arc<dyn HostExecBackend>,
) {
    let plan = tracker.plan().clone();
    let concurrency = plan.max_concurrency.clamp(1, MAX_GROUP_CONCURRENCY);
    let sem = Arc::new(Semaphore::new(concurrency));
    let redactor = Arc::new(SecretRedactor::new(plan.redact_output, &[]));

    let mut handles = Vec::with_capacity(plan.members.len());
    for (idx, member) in plan.members.into_iter().enumerate() {
        let sem = Arc::clone(&sem);
        let tracker_task = Arc::clone(&tracker);
        let backend_task = Arc::clone(&backend);
        let redactor_task = Arc::clone(&redactor);
        let command = plan.rendered_command.clone();
        let timeout = plan.per_host_timeout;
        let mut cancel_rx = tracker.cancel_receiver();

        handles.push(tokio::spawn(async move {
            let permit = tokio::select! {
                p = sem.acquire_owned() => match p {
                    Ok(permit) => permit,
                    Err(_) => return,
                },
                () = wait_cancelled(&mut cancel_rx) => {
                    mark_cancelled(&tracker_task, idx);
                    return;
                }
            };
            let _permit = permit;

            if *cancel_rx.borrow() {
                mark_cancelled(&tracker_task, idx);
                return;
            }

            {
                let mut snap = tracker_task.snapshot.write();
                if let Some(slot) = snap.results.get_mut(idx) {
                    slot.status = HostExecStatus::Running;
                }
            }
            tracker_task.bump();

            let start = Instant::now();
            let outcome = backend_task
                .exec_on_host(&member, &command, timeout, cancel_rx.clone())
                .await;
            let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

            let (stdout_raw, stdout_truncated) = bound_output_utf8(&outcome.stdout);
            let (stderr_raw, stderr_truncated) = bound_output_utf8(&outcome.stderr);

            let stdout_red = redactor_task.redact_detailed(&stdout_raw);
            let stderr_red = redactor_task.redact_detailed(&stderr_raw);
            let redacted_count = stdout_red
                .redacted_count
                .saturating_add(stderr_red.redacted_count);

            let status = if *cancel_rx.borrow() {
                HostExecStatus::Cancelled
            } else if outcome.timed_out {
                HostExecStatus::TimedOut
            } else if outcome.error_message.is_some() {
                HostExecStatus::Failed
            } else if outcome.exit_code.unwrap_or(0) == 0 {
                HostExecStatus::Succeeded
            } else {
                HostExecStatus::Failed
            };

            {
                let mut snap = tracker_task.snapshot.write();
                if let Some(slot) = snap.results.get_mut(idx) {
                    slot.status = status;
                    slot.reused_live_session = outcome.reused_live_session;
                    slot.exit_code = outcome.exit_code;
                    slot.stdout = stdout_red.text;
                    slot.stderr = stderr_red.text;
                    slot.stdout_truncated = stdout_truncated;
                    slot.stderr_truncated = stderr_truncated;
                    slot.redacted_count = redacted_count;
                    slot.error_message = outcome.error_message;
                    slot.duration_ms = duration_ms;
                }
            }
            tracker_task.bump();
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    {
        let mut snap = tracker.snapshot.write();
        if snap.finished_unix_ms.is_none() {
            snap.finished_unix_ms = Some(pawsh_core::time::unix_epoch_ms());
        }
    }
    tracker.bump();
}

fn mark_cancelled(tracker: &HostGroupRunTracker, idx: usize) {
    {
        let mut snap = tracker.snapshot.write();
        if let Some(slot) = snap.results.get_mut(idx)
            && !slot.status.is_terminal()
        {
            slot.status = HostExecStatus::Cancelled;
            slot.error_message = Some("Cancelled".to_string());
        }
    }
    tracker.bump();
}

fn bound_output_utf8(raw: &[u8]) -> (String, bool) {
    if raw.len() <= MAX_HOST_OUTPUT_BYTES {
        return (String::from_utf8_lossy(raw).into_owned(), false);
    }
    let slice = &raw[..MAX_HOST_OUTPUT_BYTES];
    (String::from_utf8_lossy(slice).into_owned(), true)
}

/// Formats a human-readable Markdown execution summary report (safe for clipboard & file export).
pub fn format_run_report_markdown(snap: &HostGroupRunSnapshot) -> String {
    let mut out = String::with_capacity(snap.results.len() * 256 + 256);
    let _ = writeln!(out, "# Host-Group Execution Report: {}", snap.snippet_title);
    let _ = writeln!(out);
    let _ = writeln!(out, "- **Host Group**: {}", snap.group_name);
    let _ = writeln!(out, "- **Command**: `{}`", snap.rendered_command);
    let _ = writeln!(
        out,
        "- **Summary**: {} succeeded, {} failed, {} total",
        snap.succeeded_count(),
        snap.failed_count(),
        snap.total_count()
    );
    if snap.total_redacted_secrets() > 0 {
        let _ = writeln!(
            out,
            "- **Secret Redaction**: {} secret(s) scrubbed",
            snap.total_redacted_secrets()
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "| Host | Address | Env | Status | Exit | Duration |");
    let _ = writeln!(out, "|---|---|---|---|---|---|");
    for r in &snap.results {
        let exit_str = r
            .exit_code
            .map_or_else(|| "-".to_string(), |c| c.to_string());
        let _ = writeln!(
            out,
            "| {} | {} | {} | {:?} | {} | {}ms |",
            r.host_name,
            r.host_address,
            r.env_tier.label(),
            r.status,
            exit_str,
            r.duration_ms
        );
    }
    for r in &snap.results {
        let _ = writeln!(out);
        let _ = writeln!(out, "## {} ({})", r.host_name, r.host_address);
        if let Some(err) = &r.error_message {
            let _ = writeln!(out, "**Error**: {err}");
        }
        if !r.stdout.trim().is_empty() {
            let _ = writeln!(out, "### stdout\n```\n{}\n```", r.stdout.trim_end());
        }
        if !r.stderr.trim().is_empty() {
            let _ = writeln!(out, "### stderr\n```\n{}\n```", r.stderr.trim_end());
        }
    }
    out
}

/// Formats the execution summary report as pretty JSON.
pub fn format_run_report_json(snap: &HostGroupRunSnapshot) -> Result<String, String> {
    serde_json::to_string_pretty(snap).map_err(|e| e.to_string())
}
