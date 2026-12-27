//! Append-only, secret-redacted, size-rotated JSONL audit log for AI Agent Mode actions.
//!
//! Security & durability guarantees:
//! - Stored at `<config_root>/ai-agent-audit.jsonl` with owner-only `0o600` permissions on Unix.
//! - Every `target`, `rationale`, and `outcome` string is passed through P1.5
//!   [`pawsh_core::SecretRedactor`] BEFORE serialization — raw secrets NEVER touch disk.
//! - Size-capped rotation (`DEFAULT_MAX_AUDIT_LOG_BYTES` = 2 MiB): when appending would exceed
//!   the cap, atomically rotates to `ai-agent-audit.jsonl.1` (preserving `0o600` permissions)
//!   and starts a fresh active log file.
//! - All disk I/O runs off the GPUI UI thread.

use crate::safety::CommandHazardLevel;
use pawsh_core::SecretRedactor;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Canonical audit log filename inside Pawsh's `<config_root>` directory.
pub const AGENT_AUDIT_LOG_FILENAME: &str = "ai-agent-audit.jsonl";
/// Default maximum byte size of the active audit log file before rotating to `.1` (2 MiB).
pub const DEFAULT_MAX_AUDIT_LOG_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum recent audit entries loaded into the UI summary panel.
pub const DEFAULT_RECENT_AUDIT_LIMIT: usize = 30;
/// Maximum total bytes read when loading recent audit entries to bound memory.
const MAX_READ_AUDIT_BYTES: usize = 4 * 1024 * 1024;

/// High-level category of an audited AI Agent step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStepKind {
    RunCommand,
    ReadFile,
    McpTool,
    Complete,
}

impl AgentStepKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunCommand => "run_command",
            Self::ReadFile => "read_file",
            Self::McpTool => "mcp_tool",
            Self::Complete => "complete",
        }
    }
}

/// Explicit user or policy decision recorded for every Agent step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentUserDecision {
    Approved,
    Rejected,
    Cancelled,
    TimedOut,
    Blocked,
}

impl AgentUserDecision {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Blocked => "blocked",
        }
    }
}

/// Structured append-only JSONL record written to `<config_root>/ai-agent-audit.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAuditEntry {
    pub timestamp_ms: i64,
    pub timestamp_iso: String,
    pub run_id: String,
    pub step_index: usize,
    pub step_kind: AgentStepKind,
    pub target: String,
    #[serde(default)]
    pub rationale: String,
    pub hazard_level: CommandHazardLevel,
    pub env_tag: String,
    pub decision: AgentUserDecision,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub redacted_secrets_count: usize,
}

/// Parameters for constructing a P1.5-redacted [`AgentAuditEntry`].
#[derive(Clone, Copy, Debug)]
pub struct AgentAuditEntrySpec<'a> {
    pub run_id: &'a str,
    pub step_index: usize,
    pub step_kind: AgentStepKind,
    pub target: &'a str,
    pub rationale: &'a str,
    pub hazard_level: CommandHazardLevel,
    pub env_tag: &'a str,
    pub decision: AgentUserDecision,
    pub outcome: &'a str,
    pub exit_code: Option<i32>,
    pub extra_redacted_count: usize,
}

impl AgentAuditEntry {
    /// Constructs a timestamped audit entry with all free-text fields scrubbed by `redactor`.
    pub fn new_redacted(spec: AgentAuditEntrySpec<'_>, redactor: &SecretRedactor) -> Self {
        let now = jiff::Timestamp::now();
        let timestamp_ms = now.as_millisecond();
        let timestamp_iso = now.to_string();

        let target_res = redactor.redact_detailed(spec.target);
        let rationale_res = redactor.redact_detailed(spec.rationale);
        let outcome_res = redactor.redact_detailed(spec.outcome);
        let total_redacted = spec
            .extra_redacted_count
            .saturating_add(target_res.redacted_count)
            .saturating_add(rationale_res.redacted_count)
            .saturating_add(outcome_res.redacted_count);

        Self {
            timestamp_ms,
            timestamp_iso,
            run_id: spec.run_id.to_string(),
            step_index: spec.step_index,
            step_kind: spec.step_kind,
            target: clip_audit_field(&target_res.text, 1024),
            rationale: clip_audit_field(&rationale_res.text, 512),
            hazard_level: spec.hazard_level,
            env_tag: spec.env_tag.to_string(),
            decision: spec.decision,
            outcome: clip_audit_field(&outcome_res.text, 512),
            exit_code: spec.exit_code,
            redacted_secrets_count: total_redacted,
        }
    }

    fn redacted_clone(&self, redactor: &SecretRedactor) -> Self {
        let target_res = redactor.redact_detailed(&self.target);
        let rationale_res = redactor.redact_detailed(&self.rationale);
        let outcome_res = redactor.redact_detailed(&self.outcome);
        Self {
            timestamp_ms: self.timestamp_ms,
            timestamp_iso: self.timestamp_iso.clone(),
            run_id: self.run_id.clone(),
            step_index: self.step_index,
            step_kind: self.step_kind,
            target: clip_audit_field(&target_res.text, 1024),
            rationale: clip_audit_field(&rationale_res.text, 512),
            hazard_level: self.hazard_level,
            env_tag: self.env_tag.clone(),
            decision: self.decision,
            outcome: clip_audit_field(&outcome_res.text, 512),
            exit_code: self.exit_code,
            redacted_secrets_count: self
                .redacted_secrets_count
                .saturating_add(target_res.redacted_count)
                .saturating_add(rationale_res.redacted_count)
                .saturating_add(outcome_res.redacted_count),
        }
    }
}

/// Errors returned by audit log read/write/rotation operations.
#[derive(Debug, Error)]
pub enum AuditLogError {
    #[error("audit log I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("audit log JSON serialization error: {0}")]
    Codec(#[from] serde_json::Error),
}

/// Resolves the canonical audit log path `<config_root>/ai-agent-audit.jsonl`.
pub fn agent_audit_log_path(config_root: &Path) -> PathBuf {
    config_root.join(AGENT_AUDIT_LOG_FILENAME)
}

/// Resolves the single rotated backup archive path `<config_root>/ai-agent-audit.jsonl.1`.
pub fn rotated_audit_log_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".1");
    PathBuf::from(os)
}

/// Appends one P1.5-redacted JSONL record to `path` with `0o600` Unix permissions and
/// size-capped rotation (`max_bytes`).
pub fn append_audit_entry(
    path: &Path,
    entry: &AgentAuditEntry,
    redactor: &SecretRedactor,
    max_bytes: u64,
) -> Result<(), AuditLogError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let safe_entry = entry.redacted_clone(redactor);
    let mut line = serde_json::to_vec(&safe_entry)?;
    line.push(b'\n');

    let effective_cap = max_bytes.max(512);
    if let Ok(meta) = fs::metadata(path)
        && meta.len().saturating_add(line.len() as u64) > effective_cap
    {
        rotate_audit_file(path)?;
    }

    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(path)?;
    file.write_all(&line)?;
    file.flush()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }

    Ok(())
}

fn rotate_audit_file(path: &Path) -> Result<(), std::io::Error> {
    let archive = rotated_audit_log_path(path);
    let existing = fs::read(path)?;
    pawsh_core::fs::atomic_write_with_mode(&archive, &existing, Some(0o600))?;
    pawsh_core::fs::atomic_write_with_mode(path, b"", Some(0o600))?;
    Ok(())
}

/// Reads up to `limit` most recent [`AgentAuditEntry`] records from `path` (newest first).
pub fn read_recent_audit_entries(
    path: &Path,
    limit: usize,
) -> Result<Vec<AgentAuditEntry>, AuditLogError> {
    if limit == 0 || !path.exists() {
        return Ok(Vec::new());
    }
    let meta = fs::metadata(path)?;
    let bytes = if meta.len() > MAX_READ_AUDIT_BYTES as u64 {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = fs::File::open(path)?;
        let offset = meta.len().saturating_sub(MAX_READ_AUDIT_BYTES as u64);
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::with_capacity(MAX_READ_AUDIT_BYTES);
        f.read_to_end(&mut buf)?;
        buf
    } else {
        fs::read(path)?
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut entries = Vec::new();
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<AgentAuditEntry>(trimmed) {
            entries.push(entry);
            if entries.len() >= limit {
                break;
            }
        }
    }
    Ok(entries)
}

/// Removes both active and rotated audit log files cleanly.
pub fn clear_audit_log(path: &Path) -> Result<(), AuditLogError> {
    for target in [path.to_path_buf(), rotated_audit_log_path(path)] {
        match fs::remove_file(&target) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(AuditLogError::Io(err)),
        }
    }
    Ok(())
}

/// Opens the audit log file (creating an empty private file first if missing) using the OS viewer.
pub fn open_audit_log_in_os(path: &Path) -> Result<(), std::io::Error> {
    if !path.exists() {
        pawsh_core::fs::atomic_write_with_mode(path, b"", Some(0o600))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
        Ok(())
    }
}

fn clip_audit_field(raw: &str, max_chars: usize) -> String {
    let single_line = raw.replace(['\r', '\n'], " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut clipped: String = trimmed.chars().take(max_chars).collect();
    clipped.push('…');
    clipped
}
