//! Approval-gated AI Agent Mode, bounded step executors, structured JSONL audit log,
//! bilingual catalog, and GPUI 0.3 panel UI for `pawsh.ai`.

pub mod audit;
pub mod executor;
#[cfg(test)]
mod hardening_tests;
pub mod i18n;
pub mod ops;
pub mod state_machine;
#[cfg(test)]
mod tests;
pub mod ui;

pub use audit::{
    AGENT_AUDIT_LOG_FILENAME, AgentAuditEntry, AgentAuditEntrySpec, AgentStepKind,
    AgentUserDecision, AuditLogError, DEFAULT_MAX_AUDIT_LOG_BYTES, DEFAULT_RECENT_AUDIT_LIMIT,
    agent_audit_log_path, append_audit_entry, clear_audit_log, open_audit_log_in_os,
    read_recent_audit_entries, rotated_audit_log_path,
};
pub use executor::{
    AgentExecError, McpToolExecParams, execute_mcp_tool_bounded,
    execute_mcp_tool_bounded_with_timeout, execute_read_file_bounded, execute_run_command_bounded,
    resolve_and_validate_read_file_path,
};
pub use i18n::AiAgentKey;
pub use state_machine::{
    AgentApprovalError, AgentApprovalInput, AgentModelResponse, AgentParseError,
    AgentProposedAction, AgentRunState, AgentRunStatus, AgentStepOutcome, AgentStepRecord,
    DEFAULT_READ_FILE_MAX_LINES, DEFAULT_STEP_TIMEOUT_SECS, MAX_COMMAND_OUTPUT_BYTES,
    MAX_READ_FILE_BYTES, MAX_READ_FILE_LINES, PreparedAgentStep, build_agent_system_prompt,
    parse_agent_model_response, prepare_mcp_tool_step, prepare_run_command_step,
    validate_step_approval,
};
