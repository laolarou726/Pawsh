//! Approval-gated AI Agent Mode state machine, strict structured-response parser, and
//! non-negotiable zero-auto-execute approval gate.
//!
//! Safety invariants:
//! - Every proposed step (`RunCommand`, `ReadFile`, `McpTool`) MUST park in
//!   [`AgentRunStatus::AwaitingApproval`] and pass [`validate_step_approval`] with
//!   `explicit_approved == true` before any side effect can occur.
//! - `RunCommand` steps are classified via [`crate::safety::classify_command_hazard`] and enforce
//!   mandatory double-confirm + typed confirmation on `PROD` and `STAGING`.
//! - `McpTool` steps with [`McpToolPolicy::Deny`] are rejected immediately and never offered
//!   for approval.
//! - Runs stop IMMEDIATELY on: any step failure (non-zero exit code / I/O error / tool error),
//!   user Reject / Cancel / Stop, reaching `max_agent_steps`, or plugin hot-disable.

use crate::agent::audit::{AgentStepKind, AgentUserDecision};
use crate::config::{
    DEFAULT_MAX_AGENT_STEPS, EnvironmentTier, MAX_AGENT_STEPS, MIN_AGENT_STEPS, ShellKind, TargetOs,
};
use crate::mcp::{McpServerConfig, McpToolDescriptor, McpToolPolicy};
use crate::providers::ProviderChatMessage;
use crate::safety::{
    CommandHazardAssessment, CommandHazardLevel, classify_command_hazard, sanitize_proposed_command,
};
use crate::thinking::strip_reasoning_blocks;
use pawsh_core::SecretRedactor;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use thiserror::Error;
use uuid::Uuid;

/// Hard upper bound on a single `ReadFile` step read (64 KiB).
pub const MAX_READ_FILE_BYTES: usize = 64 * 1024;
/// Default number of lines returned by a `ReadFile` step when omitted by the model.
pub const DEFAULT_READ_FILE_MAX_LINES: usize = 200;
/// Maximum lines returned by a `ReadFile` step.
pub const MAX_READ_FILE_LINES: usize = 1_000;
/// Maximum bytes captured from a `RunCommand` step's stdout + stderr (64 KiB).
pub const MAX_COMMAND_OUTPUT_BYTES: usize = 64 * 1024;
/// Default execution timeout per approved step in seconds.
pub const DEFAULT_STEP_TIMEOUT_SECS: u64 = 30;

const MAX_COMMAND_LEN: usize = 4 * 1024;
const MAX_RATIONALE_LEN: usize = 2 * 1024;
const MAX_PATH_LEN: usize = 1024;
const MAX_SUMMARY_LEN: usize = 8 * 1024;
const MAX_ARGUMENTS_JSON_BYTES: usize = 64 * 1024;
const MAX_RAW_AGENT_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_PLAN_ITEMS: usize = 20;

const fn default_read_file_max_lines() -> usize {
    DEFAULT_READ_FILE_MAX_LINES
}

/// Structured next action proposed by the LLM during Agent Mode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum AgentProposedAction {
    RunCommand {
        command: String,
        #[serde(default)]
        rationale: String,
    },
    ReadFile {
        path: String,
        #[serde(default = "default_read_file_max_lines")]
        max_lines: usize,
        #[serde(default)]
        rationale: String,
    },
    McpTool {
        server: String,
        tool: String,
        #[serde(default)]
        arguments: Value,
        #[serde(default)]
        rationale: String,
    },
    Complete {
        summary: String,
    },
}

/// Top-level structured response expected from each Agent LLM turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentModelResponse {
    #[serde(default)]
    pub plan: Vec<String>,
    #[serde(flatten)]
    pub step: AgentProposedAction,
}

/// Errors produced when strictly parsing an Agent LLM turn response.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum AgentParseError {
    #[error("model returned an empty response")]
    EmptyResponse,
    #[error("model response was not valid structured JSON: {0}")]
    InvalidJson(String),
    #[error("proposed agent step is invalid: {0}")]
    InvalidStep(String),
    #[error("proposed agent payload exceeds safety size bounds: {0}")]
    PayloadTooLarge(String),
}

/// Strictly parses an LLM reply into an [`AgentModelResponse`] with bounded sizes and safe
/// error reporting (strips `<think>` blocks first; NEVER guesses or auto-runs raw text!).
pub fn parse_agent_model_response(raw: &str) -> Result<AgentModelResponse, AgentParseError> {
    let stripped = strip_reasoning_blocks(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return Err(AgentParseError::EmptyResponse);
    }
    if trimmed.len() > MAX_RAW_AGENT_RESPONSE_BYTES {
        return Err(AgentParseError::PayloadTooLarge(format!(
            "agent response exceeds {MAX_RAW_AGENT_RESPONSE_BYTES} bytes"
        )));
    }

    let json_slice = extract_json_object_slice(trimmed).ok_or_else(|| {
        AgentParseError::InvalidJson(
            "expected a single JSON object containing an 'action' field".to_string(),
        )
    })?;

    let mut parsed: AgentModelResponse = serde_json::from_str(json_slice)
        .map_err(|e| AgentParseError::InvalidJson(e.to_string()))?;

    parsed.plan = parsed
        .plan
        .into_iter()
        .map(|s| s.trim().chars().take(240).collect::<String>())
        .filter(|s| !s.is_empty())
        .take(MAX_PLAN_ITEMS)
        .collect();

    match &mut parsed.step {
        AgentProposedAction::RunCommand { command, rationale } => {
            *command = sanitize_proposed_command(command);
            if command.trim().is_empty() {
                return Err(AgentParseError::InvalidStep(
                    "run_command 'command' must not be empty".to_string(),
                ));
            }
            if command.len() > MAX_COMMAND_LEN {
                return Err(AgentParseError::PayloadTooLarge(format!(
                    "command exceeds {MAX_COMMAND_LEN} bytes"
                )));
            }
            *rationale = rationale.trim().chars().take(MAX_RATIONALE_LEN).collect();
        }
        AgentProposedAction::ReadFile {
            path,
            max_lines,
            rationale,
        } => {
            *path = path.trim().to_string();
            if path.is_empty() {
                return Err(AgentParseError::InvalidStep(
                    "read_file 'path' must not be empty".to_string(),
                ));
            }
            if path.len() > MAX_PATH_LEN || path.contains('\0') {
                return Err(AgentParseError::PayloadTooLarge(
                    "file path is invalid or exceeds length bound".to_string(),
                ));
            }
            *max_lines = (*max_lines).clamp(1, MAX_READ_FILE_LINES);
            *rationale = rationale.trim().chars().take(MAX_RATIONALE_LEN).collect();
        }
        AgentProposedAction::McpTool {
            server,
            tool,
            arguments,
            rationale,
        } => {
            *server = server.trim().to_string();
            *tool = tool.trim().to_string();
            if server.is_empty() || tool.is_empty() {
                return Err(AgentParseError::InvalidStep(
                    "mcp_tool requires non-empty 'server' and 'tool' names".to_string(),
                ));
            }
            if arguments.is_null() {
                *arguments = Value::Object(serde_json::Map::new());
            } else if !arguments.is_object() {
                return Err(AgentParseError::InvalidStep(
                    "mcp_tool 'arguments' must be a JSON object".to_string(),
                ));
            }
            let encoded_len = serde_json::to_vec(arguments).map_or(usize::MAX, |v| v.len());
            if encoded_len > MAX_ARGUMENTS_JSON_BYTES {
                return Err(AgentParseError::PayloadTooLarge(format!(
                    "mcp_tool arguments exceed {MAX_ARGUMENTS_JSON_BYTES} bytes"
                )));
            }
            *rationale = rationale.trim().chars().take(MAX_RATIONALE_LEN).collect();
        }
        AgentProposedAction::Complete { summary } => {
            *summary = summary.trim().chars().take(MAX_SUMMARY_LEN).collect();
            if summary.is_empty() {
                return Err(AgentParseError::InvalidStep(
                    "complete 'summary' must not be empty".to_string(),
                ));
            }
        }
    }

    Ok(parsed)
}

fn extract_json_object_slice(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    if let Some(fence_start) = trimmed.find("```") {
        let after_fence = &trimmed[fence_start + 3..];
        let content = after_fence
            .find('\n')
            .map_or(after_fence, |idx| &after_fence[idx + 1..]);
        if let Some(fence_end) = content.rfind("```") {
            let inside = content[..fence_end].trim();
            if inside.starts_with('{') && inside.ends_with('}') {
                return Some(inside);
            }
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (end > start).then_some(&trimmed[start..=end])
}

/// Fully analyzed step presented to the user in the approval card BEFORE execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedAgentStep {
    RunCommand {
        command: String,
        rationale: String,
        hazard: CommandHazardAssessment,
        env_tier: EnvironmentTier,
        cwd: Option<String>,
        is_local: bool,
        env_guard_active: bool,
    },
    ReadFile {
        requested_path: String,
        resolved_path: PathBuf,
        max_lines: usize,
        rationale: String,
        file_size_bytes: Option<u64>,
    },
    McpTool {
        server_id: String,
        server_name: String,
        tool: String,
        arguments: Value,
        redacted_arguments_preview: String,
        rationale: String,
        policy: McpToolPolicy,
    },
}

impl PreparedAgentStep {
    #[inline]
    pub const fn kind(&self) -> AgentStepKind {
        match self {
            Self::RunCommand { .. } => AgentStepKind::RunCommand,
            Self::ReadFile { .. } => AgentStepKind::ReadFile,
            Self::McpTool { .. } => AgentStepKind::McpTool,
        }
    }

    #[inline]
    pub const fn hazard_level(&self) -> CommandHazardLevel {
        match self {
            Self::RunCommand { hazard, .. } => hazard.level,
            Self::ReadFile { .. } => CommandHazardLevel::Safe,
            Self::McpTool { .. } => CommandHazardLevel::Caution,
        }
    }

    pub fn rationale(&self) -> &str {
        match self {
            Self::RunCommand { rationale, .. }
            | Self::ReadFile { rationale, .. }
            | Self::McpTool { rationale, .. } => rationale.as_str(),
        }
    }

    /// Returns a compact target identifier suitable for the audit log and step history.
    pub fn audit_target(&self) -> String {
        match self {
            Self::RunCommand { command, .. } => command.clone(),
            Self::ReadFile { resolved_path, .. } => resolved_path.display().to_string(),
            Self::McpTool {
                server_name,
                tool,
                redacted_arguments_preview,
                ..
            } => format!("{server_name}/{tool} {redacted_arguments_preview}"),
        }
    }

    /// Returns `true` when approving this step requires checking the elevated confirmation checkbox.
    #[inline]
    pub const fn requires_double_confirm(&self) -> bool {
        match self {
            Self::RunCommand { hazard, .. } => hazard.requires_double_confirm,
            Self::ReadFile { .. } | Self::McpTool { .. } => false,
        }
    }

    /// Returns the required typed confirmation phrase (e.g. `"PROD"` or `"STAGING"`), if any.
    pub fn required_typed_confirmation(&self) -> Option<&str> {
        match self {
            Self::RunCommand { hazard, .. } => hazard.requires_typed_confirmation.as_deref(),
            Self::ReadFile { .. } | Self::McpTool { .. } => None,
        }
    }
}

/// User-provided confirmation signals evaluated by [`validate_step_approval`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentApprovalInput {
    pub explicit_approved: bool,
    pub elevated_confirmed: bool,
    pub typed_confirmation: String,
}

/// Approval violations blocking execution of a [`PreparedAgentStep`].
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum AgentApprovalError {
    #[error("explicit user approval is required before executing any agent step")]
    ExplicitApprovalRequired,
    #[error("elevated or critical command requires checking the review confirmation box")]
    ElevatedConfirmationRequired,
    #[error("type '{expected}' to confirm running a command in this protected environment")]
    TypedConfirmationRequired { expected: String },
    #[error("local command execution is disabled when the active tab is a remote session")]
    RemoteSessionLocalExecBlocked,
    #[error("MCP tool '{tool}' on server '{server}' is denied by policy")]
    McpToolDenied { server: String, tool: String },
    #[error("no pending step awaiting approval")]
    NoPendingStep,
}

/// Enforces the non-negotiable approval contract for EVERY step kind.
///
/// Never permits auto-execution: requires `explicit_approved == true`, enforces `PROD`/`STAGING`
/// double-confirm (checkbox + typed confirmation), blocks local execution on remote sessions,
/// and blocks `McpToolPolicy::Deny`.
pub fn validate_step_approval(
    step: &PreparedAgentStep,
    input: &AgentApprovalInput,
) -> Result<(), AgentApprovalError> {
    if !input.explicit_approved {
        return Err(AgentApprovalError::ExplicitApprovalRequired);
    }
    match step {
        PreparedAgentStep::RunCommand {
            hazard, is_local, ..
        } => {
            if !*is_local {
                return Err(AgentApprovalError::RemoteSessionLocalExecBlocked);
            }
            if (hazard.requires_double_confirm || hazard.level == CommandHazardLevel::Critical)
                && !input.elevated_confirmed
            {
                return Err(AgentApprovalError::ElevatedConfirmationRequired);
            }
            if let Some(expected) = &hazard.requires_typed_confirmation
                && input.typed_confirmation.trim() != expected.trim()
            {
                return Err(AgentApprovalError::TypedConfirmationRequired {
                    expected: expected.clone(),
                });
            }
            Ok(())
        }
        PreparedAgentStep::ReadFile { .. } => Ok(()),
        PreparedAgentStep::McpTool {
            server_name,
            tool,
            policy,
            ..
        } => {
            if policy.is_denied() {
                return Err(AgentApprovalError::McpToolDenied {
                    server: server_name.clone(),
                    tool: tool.clone(),
                });
            }
            Ok(())
        }
    }
}

/// Redacted execution result of a single approved agent step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentStepOutcome {
    pub succeeded: bool,
    pub exit_code: Option<i32>,
    /// Strictly P1.5-redacted output / excerpt / tool result text.
    pub redacted_output: String,
    pub redacted_secrets_count: usize,
    pub error: Option<String>,
    pub timed_out: bool,
    pub duration_ms: u64,
}

impl AgentStepOutcome {
    pub fn audit_outcome_label(&self) -> String {
        if self.timed_out {
            "timed_out".to_string()
        } else if let Some(code) = self.exit_code {
            if code == 0 && self.succeeded {
                "ok (exit 0)".to_string()
            } else {
                format!("failed (exit {code})")
            }
        } else if self.succeeded {
            "ok".to_string()
        } else if let Some(err) = &self.error {
            format!("error: {err}")
        } else {
            "failed".to_string()
        }
    }
}

/// History entry for a completed, rejected, blocked, or failed step in an [`AgentRunState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentStepRecord {
    pub step_index: usize,
    pub kind: AgentStepKind,
    pub target_summary: String,
    pub rationale: String,
    pub hazard_level: CommandHazardLevel,
    pub env_tier: EnvironmentTier,
    pub decision: AgentUserDecision,
    pub outcome: Option<AgentStepOutcome>,
}

/// Lifecycle state of an active or finished AI Agent Mode run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AgentRunStatus {
    #[default]
    Idle,
    Planning,
    AwaitingApproval,
    ExecutingStep,
    Completed {
        summary: String,
    },
    StoppedByUser,
    StoppedOnFailure {
        reason: String,
    },
    StoppedMaxSteps {
        max_steps: usize,
    },
    StoppedPluginDisabled,
}

impl AgentRunStatus {
    #[inline]
    pub const fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Planning | Self::AwaitingApproval | Self::ExecutingStep
        )
    }
}

/// Deterministic state machine for a single approval-gated AI Agent Mode run.
#[derive(Clone, Debug)]
pub struct AgentRunState {
    pub run_id: String,
    pub goal: String,
    pub status: AgentRunStatus,
    pub max_steps: usize,
    pub plan: Vec<String>,
    pub steps: Vec<AgentStepRecord>,
    pub pending_step: Option<PreparedAgentStep>,
    pub executing_step: Option<PreparedAgentStep>,
    pub elevated_confirmed: bool,
    pub conversation_turns: Vec<ProviderChatMessage>,
    pub env_tier: EnvironmentTier,
}

impl Default for AgentRunState {
    fn default() -> Self {
        Self {
            run_id: String::new(),
            goal: String::new(),
            status: AgentRunStatus::Idle,
            max_steps: DEFAULT_MAX_AGENT_STEPS,
            plan: Vec::new(),
            steps: Vec::new(),
            pending_step: None,
            executing_step: None,
            elevated_confirmed: false,
            conversation_turns: Vec::new(),
            env_tier: EnvironmentTier::Local,
        }
    }
}

impl AgentRunState {
    /// Initializes a new Agent run in [`AgentRunStatus::Planning`] with P1.5-redacted goal text.
    pub fn start(
        goal: &str,
        max_steps: usize,
        env_tier: EnvironmentTier,
        redactor: &SecretRedactor,
    ) -> Self {
        let safe_goal = redactor.redact(goal.trim());
        let clamped_max = max_steps.clamp(MIN_AGENT_STEPS, MAX_AGENT_STEPS);
        Self {
            run_id: Uuid::new_v4().to_string(),
            goal: safe_goal.clone(),
            status: AgentRunStatus::Planning,
            max_steps: clamped_max,
            plan: Vec::new(),
            steps: Vec::new(),
            pending_step: None,
            executing_step: None,
            elevated_confirmed: false,
            conversation_turns: vec![ProviderChatMessage::user(format!("Goal:\n{safe_goal}"))],
            env_tier,
        }
    }

    /// Current 1-based step number for the next or pending step.
    #[inline]
    pub fn next_step_index(&self) -> usize {
        self.steps.len() + 1
    }

    /// Processes a parsed LLM response, transitioning either to `Completed`, `StoppedMaxSteps`,
    /// `StoppedOnFailure` (for denied MCP tools), or `AwaitingApproval` (NEVER executing!).
    pub fn apply_model_proposal(
        &mut self,
        raw_assistant_reply: &str,
        plan: Vec<String>,
        prepared_or_complete: Result<PreparedAgentStep, String>,
        redactor: &SecretRedactor,
    ) -> Option<AgentStepRecord> {
        if self.status != AgentRunStatus::Planning {
            return None;
        }
        if !plan.is_empty() {
            self.plan = plan;
        }
        self.conversation_turns.push(ProviderChatMessage::assistant(
            redactor.redact(raw_assistant_reply),
        ));

        match prepared_or_complete {
            Err(summary) => {
                let rec = AgentStepRecord {
                    step_index: self.next_step_index(),
                    kind: AgentStepKind::Complete,
                    target_summary: redactor.redact(&summary),
                    rationale: String::new(),
                    hazard_level: CommandHazardLevel::Safe,
                    env_tier: self.env_tier,
                    decision: AgentUserDecision::Approved,
                    outcome: Some(AgentStepOutcome {
                        succeeded: true,
                        exit_code: None,
                        redacted_output: redactor.redact(&summary),
                        redacted_secrets_count: 0,
                        error: None,
                        timed_out: false,
                        duration_ms: 0,
                    }),
                };
                self.steps.push(rec.clone());
                self.status = AgentRunStatus::Completed {
                    summary: redactor.redact(&summary),
                };
                Some(rec)
            }
            Ok(step) => {
                if self.steps.len() >= self.max_steps {
                    self.status = AgentRunStatus::StoppedMaxSteps {
                        max_steps: self.max_steps,
                    };
                    return None;
                }
                // Denied MCP tools are blocked unconditionally and halt the run cleanly.
                if let PreparedAgentStep::McpTool {
                    ref server_name,
                    ref tool,
                    policy: McpToolPolicy::Deny,
                    ..
                } = step
                {
                    let reason = format!(
                        "MCP tool '{tool}' on server '{server_name}' is blocked by Deny policy"
                    );
                    let rec = AgentStepRecord {
                        step_index: self.next_step_index(),
                        kind: AgentStepKind::McpTool,
                        target_summary: redactor.redact(&step.audit_target()),
                        rationale: redactor.redact(step.rationale()),
                        hazard_level: step.hazard_level(),
                        env_tier: self.env_tier,
                        decision: AgentUserDecision::Blocked,
                        outcome: Some(AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some(reason.clone()),
                            timed_out: false,
                            duration_ms: 0,
                        }),
                    };
                    self.steps.push(rec.clone());
                    self.status = AgentRunStatus::StoppedOnFailure { reason };
                    return Some(rec);
                }

                self.pending_step = Some(step);
                self.elevated_confirmed = false;
                self.status = AgentRunStatus::AwaitingApproval;
                None
            }
        }
    }

    /// Validates explicit user approval and transitions `AwaitingApproval` -> `ExecutingStep`.
    pub fn approve_pending_step(
        &mut self,
        input: &AgentApprovalInput,
    ) -> Result<(usize, PreparedAgentStep), AgentApprovalError> {
        if self.status != AgentRunStatus::AwaitingApproval {
            return Err(AgentApprovalError::NoPendingStep);
        }
        let Some(step) = self.pending_step.as_ref() else {
            return Err(AgentApprovalError::NoPendingStep);
        };
        validate_step_approval(step, input)?;
        let step = self
            .pending_step
            .take()
            .ok_or(AgentApprovalError::NoPendingStep)?;
        let step_index = self.next_step_index();
        self.executing_step = Some(step.clone());
        self.elevated_confirmed = false;
        self.status = AgentRunStatus::ExecutingStep;
        Ok((step_index, step))
    }

    /// Rejects the pending step and IMMEDIATELY stops the agent run.
    pub fn reject_pending_step(&mut self, redactor: &SecretRedactor) -> Option<AgentStepRecord> {
        let step = self.pending_step.take()?;
        let rec = AgentStepRecord {
            step_index: self.next_step_index(),
            kind: step.kind(),
            target_summary: redactor.redact(&step.audit_target()),
            rationale: redactor.redact(step.rationale()),
            hazard_level: step.hazard_level(),
            env_tier: self.env_tier,
            decision: AgentUserDecision::Rejected,
            outcome: None,
        };
        self.steps.push(rec.clone());
        self.elevated_confirmed = false;
        self.status = AgentRunStatus::StoppedByUser;
        Some(rec)
    }

    /// Cancels an active run (Stop button, Esc, or plugin hot-disable).
    pub fn stop_run(
        &mut self,
        plugin_disabled: bool,
        redactor: &SecretRedactor,
    ) -> Option<AgentStepRecord> {
        let active_step = self
            .pending_step
            .take()
            .or_else(|| self.executing_step.take());
        let rec = active_step.map(|step| {
            let r = AgentStepRecord {
                step_index: self.next_step_index(),
                kind: step.kind(),
                target_summary: redactor.redact(&step.audit_target()),
                rationale: redactor.redact(step.rationale()),
                hazard_level: step.hazard_level(),
                env_tier: self.env_tier,
                decision: AgentUserDecision::Cancelled,
                outcome: None,
            };
            self.steps.push(r.clone());
            r
        });
        self.elevated_confirmed = false;
        if self.status.is_active() || plugin_disabled {
            self.status = if plugin_disabled {
                AgentRunStatus::StoppedPluginDisabled
            } else {
                AgentRunStatus::StoppedByUser
            };
        }
        rec
    }

    /// Records the execution outcome of an approved step, stopping immediately on failure or
    /// max-steps exhaustion, or appending redacted observation feedback and entering `Planning`.
    ///
    /// Returns `(step_record, should_continue_planning)`.
    pub fn finish_executing_step(
        &mut self,
        outcome: &AgentStepOutcome,
        redactor: &SecretRedactor,
    ) -> Option<(AgentStepRecord, bool)> {
        let step = self.executing_step.take()?;
        let decision = if outcome.timed_out {
            AgentUserDecision::TimedOut
        } else {
            AgentUserDecision::Approved
        };
        let target_summary = redactor.redact(&step.audit_target());
        let rationale = redactor.redact(step.rationale());
        let safe_output = redactor.redact(&outcome.redacted_output);
        let safe_error = outcome.error.as_deref().map(|e| redactor.redact(e));
        let clean_outcome = AgentStepOutcome {
            succeeded: outcome.succeeded,
            exit_code: outcome.exit_code,
            redacted_output: safe_output,
            redacted_secrets_count: outcome.redacted_secrets_count,
            error: safe_error.clone(),
            timed_out: outcome.timed_out,
            duration_ms: outcome.duration_ms,
        };
        let step_index = self.next_step_index();
        let rec = AgentStepRecord {
            step_index,
            kind: step.kind(),
            target_summary,
            rationale,
            hazard_level: step.hazard_level(),
            env_tier: self.env_tier,
            decision,
            outcome: Some(clean_outcome.clone()),
        };
        self.steps.push(rec.clone());

        // STOP CONDITION 1: Any step failure (non-zero exit code / I/O error / tool error / timeout)
        if !clean_outcome.succeeded {
            let reason = safe_error.unwrap_or_else(|| clean_outcome.audit_outcome_label());
            self.status = AgentRunStatus::StoppedOnFailure { reason };
            return Some((rec, false));
        }

        // STOP CONDITION 2: Reached max_agent_steps budget
        if self.steps.len() >= self.max_steps {
            self.status = AgentRunStatus::StoppedMaxSteps {
                max_steps: self.max_steps,
            };
            return Some((rec, false));
        }

        // Feed P1.5-redacted observation back into the next LLM planning turn.
        let obs = redactor.redact(&format_step_observation(step_index, &step, &clean_outcome));
        self.conversation_turns.push(ProviderChatMessage::user(obs));
        self.status = AgentRunStatus::Planning;
        Some((rec, true))
    }

    /// Marks the run stopped on a planning / LLM / parse error.
    pub fn fail_planning(&mut self, reason: impl Into<String>) {
        self.pending_step = None;
        self.executing_step = None;
        self.elevated_confirmed = false;
        self.status = AgentRunStatus::StoppedOnFailure {
            reason: reason.into(),
        };
    }
}

/// Builds a `PreparedAgentStep::RunCommand` with `safety.rs` hazard classification.
pub fn prepare_run_command_step(
    command: &str,
    rationale: &str,
    env_tier: EnvironmentTier,
    cwd: Option<String>,
    is_local: bool,
    env_guard_active: bool,
) -> PreparedAgentStep {
    let cleaned = sanitize_proposed_command(command);
    let hazard = classify_command_hazard(&cleaned, env_tier);
    PreparedAgentStep::RunCommand {
        command: cleaned,
        rationale: rationale.to_string(),
        hazard,
        env_tier,
        cwd,
        is_local,
        env_guard_active: env_guard_active || env_tier.is_elevated(),
    }
}

/// Builds a `PreparedAgentStep::McpTool` resolving server config, policy (`Ask`/`Deny`), and
/// P1.5-redacted arguments JSON preview.
pub fn prepare_mcp_tool_step(
    servers: &[McpServerConfig],
    server_query: &str,
    tool: &str,
    arguments: Value,
    rationale: &str,
    redactor: &SecretRedactor,
) -> Result<PreparedAgentStep, String> {
    let q = server_query.trim();
    let Some(server) = servers
        .iter()
        .find(|s| s.id == q || s.name.eq_ignore_ascii_case(q))
    else {
        return Err(format!("MCP server '{q}' is not configured"));
    };
    if !server.enabled {
        return Err(format!(
            "MCP server '{}' is currently disabled",
            server.name
        ));
    }
    let policy = server.policy_for_tool(tool);
    let redacted_value = redact_json_value(&arguments, redactor);
    let raw_args =
        serde_json::to_string_pretty(&redacted_value).unwrap_or_else(|_| "{}".to_string());
    let redacted_arguments_preview = redactor.redact(&raw_args);
    Ok(PreparedAgentStep::McpTool {
        server_id: server.id.clone(),
        server_name: server.name.clone(),
        tool: tool.to_string(),
        arguments,
        redacted_arguments_preview,
        rationale: rationale.to_string(),
        policy,
    })
}

/// Recursively scrubs string leaves in a JSON value BEFORE serialization so JSON string escaping
/// (e.g. `\"password\": \"...\"`) can never prevent [`SecretRedactor`] from matching secrets.
fn redact_json_value(value: &Value, redactor: &SecretRedactor) -> Value {
    match value {
        Value::String(s) => Value::String(redactor.redact(s)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| redact_json_value(v, redactor))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), redact_json_value(v, redactor)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Formats the strict system prompt instructing the LLM to emit exactly ONE structured JSON step.
pub fn build_agent_system_prompt<S: std::hash::BuildHasher>(
    shell: &ShellKind,
    os: TargetOs,
    env_tier: EnvironmentTier,
    cwd: Option<&str>,
    max_steps: usize,
    servers: &[McpServerConfig],
    discovered_tools: &HashMap<String, Vec<McpToolDescriptor>, S>,
) -> String {
    use std::fmt::Write as _;

    let cwd_str = cwd.unwrap_or("(unknown)");
    let mut mcp_section = String::new();
    for server in servers.iter().filter(|s| s.enabled) {
        let Some(tools) = discovered_tools.get(&server.id) else {
            continue;
        };
        let allowed_tools: Vec<&McpToolDescriptor> = tools
            .iter()
            .filter(|t| !server.policy_for_tool(&t.name).is_denied())
            .collect();
        if allowed_tools.is_empty() {
            continue;
        }
        let _ = writeln!(mcp_section, "\nMCP Server '{}':", server.name);
        for t in allowed_tools {
            let desc: String = t.description.chars().take(160).collect();
            let _ = writeln!(mcp_section, "  - {} : {desc}", t.name);
        }
    }
    if mcp_section.is_empty() {
        mcp_section.push_str(" (none enabled/discovered)");
    }

    format!(
        "You are Pawsh's approval-gated AI Terminal Agent for shell '{}' on OS '{}' (environment: {}, CWD: '{}'). \
Every single step you propose MUST be reviewed and explicitly approved by the human operator before running. \
Maximum step budget for this run: {max_steps}. \
Respond ONLY with a single valid JSON object (no surrounding prose) matching ONE of these exact schemas:\n\
1) {{\"plan\": [string], \"action\": \"run_command\", \"command\": string, \"rationale\": string}}\n\
2) {{\"plan\": [string], \"action\": \"read_file\", \"path\": string, \"max_lines\": number, \"rationale\": string}}\n\
3) {{\"plan\": [string], \"action\": \"mcp_tool\", \"server\": string, \"tool\": string, \"arguments\": object, \"rationale\": string}}\n\
4) {{\"plan\": [string], \"action\": \"complete\", \"summary\": string}}\n\
Prefer read-only inspection first. Keep commands minimal, safe, and non-destructive — especially in {}. \
Available MCP tools:{mcp_section}",
        shell.as_prompt_str(),
        os.as_prompt_str(),
        env_tier.label(),
        cwd_str,
        env_tier.label(),
    )
}

fn format_step_observation(
    step_index: usize,
    step: &PreparedAgentStep,
    outcome: &AgentStepOutcome,
) -> String {
    let header = match step {
        PreparedAgentStep::RunCommand { command, .. } => format!(
            "Step {step_index} Result (run_command: `{command}`, exit_code: {:?}):",
            outcome.exit_code
        ),
        PreparedAgentStep::ReadFile { resolved_path, .. } => format!(
            "Step {step_index} Result (read_file: `{}`):",
            resolved_path.display()
        ),
        PreparedAgentStep::McpTool {
            server_name, tool, ..
        } => format!("Step {step_index} Result (mcp_tool: `{server_name}/{tool}`):"),
    };
    let output_body = if outcome.redacted_output.trim().is_empty() {
        "(no output)".to_string()
    } else {
        outcome.redacted_output.clone()
    };
    format!("{header}\n{output_body}\n\nPropose the next single JSON step or complete.")
}
