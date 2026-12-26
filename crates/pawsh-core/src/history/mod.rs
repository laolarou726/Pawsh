//! Pawsh-owned pure-Rust (`redb`) command history store, first-run shell history importer,
//! privacy & P1.5 secret redaction policy, fish-style ghost text autosuggestion ranker, and
//! Ctrl+R fuzzy search engine.
//!
//! Lives in Layer 0 (`pawsh-core`) so `pawsh-app`, `pawsh-plugin-intellisense`, and
//! `pawsh-plugin-cloud-sync` share one clean source of truth with zero Core→Plugin or
//! Plugin→Plugin coupling and full `--no-default-features` support.

pub mod importer;
pub mod query;
pub mod store;

#[cfg(test)]
mod tests;

pub use importer::{
    ImportedShellEntry, ShellHistoryKind, discover_shell_history_paths,
    discover_shell_history_paths_from, import_shell_histories_from_paths, parse_bash_history,
    parse_fish_history, parse_powershell_history, parse_zsh_history, unmeta_zsh_bytes,
};
pub use query::{
    GhostSuggestion, GhostTextContext, HistoryDateFilter, HistoryFilter, HistoryMatch,
    compute_ghost_suggestion, format_relative_time_en, format_relative_time_zh_cn, next_ghost_word,
    search_history,
};
pub use store::{
    HistoryDatabase, HistoryImportReport, HistoryMergeStats, HistoryService, HistoryServiceConfig,
    HistoryStoreError, HistorySyncSnapshot,
};

use crate::redaction::SecretRedactor;
use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default filename for Pawsh's embedded `redb` command history database.
pub const HISTORY_DB_FILENAME: &str = "history.redb";
/// Default maximum number of history records retained before pruning oldest entries.
pub const DEFAULT_MAX_HISTORY_ENTRIES: usize = 100_000;
/// Minimum allowed retention cap.
pub const MIN_HISTORY_ENTRIES: usize = 100;
/// Maximum allowed retention cap.
pub const MAX_HISTORY_ENTRIES: usize = 1_000_000;
/// Maximum UTF-8 byte length of a single recorded command (prevents huge pasted blobs).
pub const MAX_HISTORY_COMMAND_BYTES: usize = 16 * 1024;
/// Maximum records exported in a single Cloud Sync history snapshot.
pub const MAX_SYNC_HISTORY_RECORDS: usize = 10_000;
/// Current schema version for [`HistorySyncSnapshot`].
pub const HISTORY_SYNC_SCHEMA_VERSION: u32 = 1;

/// A single persisted Pawsh command history record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryRecord {
    /// Monotonic primary key in the local `redb` database.
    pub id: u64,
    /// Redacted command text (guaranteed scrubbed through P1.5 [`SecretRedactor`]).
    pub command: String,
    /// Working directory when the command executed (empty when unknown).
    #[serde(default)]
    pub cwd: String,
    /// Host or session target identifier (e.g. `"local"`, `"prod-api"`, `"user@host"`).
    #[serde(default)]
    pub host: String,
    /// Shell name or dialect (e.g. `"zsh"`, `"bash"`, `"fish"`, `"pwsh"`).
    #[serde(default)]
    pub shell: String,
    /// Exit status code reported via OSC 133 `D` (or `None` when unknown / imported).
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Command wall-clock duration in milliseconds (if known).
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// Execution start/finish timestamp in Unix epoch milliseconds.
    pub timestamp_ms: i64,
}

impl HistoryRecord {
    /// Deterministic deduplication key used for idempotent Cloud Sync merges across machines.
    ///
    /// Ignores the machine-local monotonic `id` so merging snapshots A→B→A or importing the same
    /// shell history on two machines never duplicates records.
    #[must_use]
    pub fn dedup_key(&self) -> HistoryDedupKey {
        HistoryDedupKey {
            timestamp_ms: self.timestamp_ms,
            command: self.command.clone(),
            cwd: self.cwd.clone(),
            host: self.host.clone(),
            shell: self.shell.clone(),
            exit_code: self.exit_code,
        }
    }

    /// Returns `true` when the command is known to have failed (`exit_code != Some(0)`).
    #[inline]
    #[must_use]
    pub const fn is_failed(&self) -> bool {
        matches!(self.exit_code, Some(code) if code != 0)
    }

    /// Returns `true` when the command is known to have succeeded (`exit_code == Some(0)`).
    #[inline]
    #[must_use]
    pub const fn is_success(&self) -> bool {
        matches!(self.exit_code, Some(0))
    }
}

/// Content-based deduplication identity for [`HistoryRecord`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HistoryDedupKey {
    pub timestamp_ms: i64,
    pub command: String,
    pub cwd: String,
    pub host: String,
    pub shell: String,
    pub exit_code: Option<i32>,
}

/// Input payload submitted when recording a newly executed or imported command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHistoryEntry {
    /// Raw command text BEFORE trimming/redaction (preserves leading `' '` for space-prefix skip).
    pub raw_command: String,
    /// Explicit override indicating the raw terminal input began with ASCII space `' '` even if
    /// an upstream extractor already trimmed leading whitespace.
    pub started_with_space: bool,
    pub cwd: String,
    pub host: String,
    pub shell: String,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub timestamp_ms: i64,
}

impl NewHistoryEntry {
    /// Convenience constructor deriving `started_with_space` directly from `raw_command`.
    #[must_use]
    pub fn new(
        raw_command: impl Into<String>,
        cwd: impl Into<String>,
        host: impl Into<String>,
        shell: impl Into<String>,
        exit_code: Option<i32>,
        duration_ms: Option<u64>,
        timestamp_ms: i64,
    ) -> Self {
        let raw = raw_command.into();
        let started_with_space = raw.starts_with(' ');
        Self {
            raw_command: raw,
            started_with_space,
            cwd: cwd.into(),
            host: host.into(),
            shell: shell.into(),
            exit_code,
            duration_ms,
            timestamp_ms,
        }
    }
}

/// Validation error returned when compiling a user-supplied history exclude regex pattern.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum HistoryPatternError {
    #[error("history exclude regex pattern cannot be empty")]
    EmptyPattern,
    #[error("invalid history exclude regex `{pattern}`: {reason}")]
    InvalidRegex { pattern: String, reason: String },
}

/// Validates a user-supplied history exclude regex pattern without panicking.
pub fn validate_exclude_pattern(pattern: &str) -> Result<(), HistoryPatternError> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(HistoryPatternError::EmptyPattern);
    }
    Regex::new(trimmed)
        .map(|_| ())
        .map_err(|err| HistoryPatternError::InvalidRegex {
            pattern: trimmed.to_string(),
            reason: err.to_string(),
        })
}

/// Privacy & mandatory secret-redaction policy enforced on EVERY history write and shell import.
///
/// # Security Invariants
/// - Mandatory P1.5 [`SecretRedactor::builtin_only`] runs on EVERY accepted command BEFORE it can
///   be persisted to `redb` or cached in memory — secrets are never stored in plaintext.
/// - Commands whose raw input begins with ASCII `' '` are skipped when `ignore_space_prefix` is
///   enabled (default `true`).
/// - User-configured exclude regex patterns skip matching commands cleanly without panicking.
#[derive(Clone, Debug)]
pub struct HistoryPrivacyPolicy {
    pub enabled: bool,
    pub ignore_space_prefix: bool,
    exclude_patterns_raw: Vec<String>,
    exclude_rules: Vec<Regex>,
    redactor: SecretRedactor,
}

impl Default for HistoryPrivacyPolicy {
    fn default() -> Self {
        Self::new_lossy(true, true, &[])
    }
}

impl HistoryPrivacyPolicy {
    /// Builds a privacy policy, compiling all valid exclude regexes and logging warnings for any
    /// invalid patterns without panicking.
    #[must_use]
    pub fn new_lossy(
        enabled: bool,
        ignore_space_prefix: bool,
        exclude_patterns: &[String],
    ) -> Self {
        let mut raw = Vec::with_capacity(exclude_patterns.len());
        let mut compiled = Vec::with_capacity(exclude_patterns.len());
        for pat in exclude_patterns {
            let trimmed = pat.trim();
            if trimmed.is_empty() {
                continue;
            }
            match Regex::new(trimmed) {
                Ok(re) => {
                    raw.push(trimmed.to_string());
                    compiled.push(re);
                }
                Err(err) => {
                    tracing::warn!(
                        pattern = trimmed,
                        error = %err,
                        "skipping invalid command history exclude regex"
                    );
                }
            }
        }
        Self {
            enabled,
            ignore_space_prefix,
            exclude_patterns_raw: raw,
            exclude_rules: compiled,
            // Mandatory P1.5 secret redaction: always enabled unconditionally.
            redactor: SecretRedactor::builtin_only(),
        }
    }

    /// Strictly validates and compiles every exclude pattern, returning [`HistoryPatternError`] on
    /// the first invalid regex.
    pub fn try_new(
        enabled: bool,
        ignore_space_prefix: bool,
        exclude_patterns: &[String],
    ) -> Result<Self, HistoryPatternError> {
        let mut raw = Vec::with_capacity(exclude_patterns.len());
        let mut compiled = Vec::with_capacity(exclude_patterns.len());
        for pat in exclude_patterns {
            let trimmed = pat.trim();
            if trimmed.is_empty() {
                return Err(HistoryPatternError::EmptyPattern);
            }
            let re = Regex::new(trimmed).map_err(|err| HistoryPatternError::InvalidRegex {
                pattern: trimmed.to_string(),
                reason: err.to_string(),
            })?;
            raw.push(trimmed.to_string());
            compiled.push(re);
        }
        Ok(Self {
            enabled,
            ignore_space_prefix,
            exclude_patterns_raw: raw,
            exclude_rules: compiled,
            redactor: SecretRedactor::builtin_only(),
        })
    }

    /// Returns the compiled exclude regex count.
    #[inline]
    #[must_use]
    pub fn exclude_rule_count(&self) -> usize {
        self.exclude_rules.len()
    }

    /// Returns the raw exclude patterns currently active.
    #[inline]
    #[must_use]
    pub fn exclude_patterns(&self) -> &[String] {
        &self.exclude_patterns_raw
    }

    /// Evaluates whether `entry` should be recorded and returns the sanitized, P1.5-redacted
    /// command text ready for persistence, or `None` when filtered out by privacy controls.
    #[must_use]
    pub fn prepare_command(&self, entry: &NewHistoryEntry) -> Option<String> {
        if !self.enabled {
            return None;
        }
        if self.ignore_space_prefix
            && (entry.started_with_space || entry.raw_command.starts_with(' '))
        {
            return None;
        }
        let trimmed = entry.raw_command.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_HISTORY_COMMAND_BYTES {
            return None;
        }
        // Check exclude patterns against the raw command before redaction so patterns matching
        // raw tokens (e.g. `^mysql\s+-p` or `secret`) still exclude the entry cleanly.
        if self.exclude_rules.iter().any(|re| re.is_match(trimmed)) {
            return None;
        }
        let redacted = self.redactor.redact(trimmed);
        let final_cmd = redacted.trim();
        if final_cmd.is_empty() {
            return None;
        }
        // Also check exclude patterns against the redacted text in case a rule targets it.
        if self.exclude_rules.iter().any(|re| re.is_match(final_cmd)) {
            return None;
        }
        Some(final_cmd.to_string())
    }

    /// Runs mandatory P1.5 secret redaction directly on a command string (used defensively during
    /// Cloud Sync export/import so secrets never traverse or enter storage in plaintext).
    #[must_use]
    pub fn redact_command_mandatory(command: &str) -> String {
        SecretRedactor::builtin_only().redact(command)
    }
}
