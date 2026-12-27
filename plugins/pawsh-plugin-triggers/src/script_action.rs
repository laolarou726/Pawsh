//! Sandboxed, confirmation-gated Run Script / Command trigger action for `pawsh.triggers`.
//!
//! Security invariants:
//! 1. **Explicit confirmation required**: Trigger matches NEVER spawn a process directly. They
//!    enqueue a [`PendingScriptConfirmation`] with a bounded TTL countdown (`30s`) surfaced as an
//!    interactive pane banner with explicit **Run Script** / **Cancel** controls.
//! 2. **Zero shell injection**: `program` and static `args` are executed directly via
//!    `tokio::process::Command::new(program).args(args)` — untrusted terminal output and regex
//!    capture groups are passed EXCLUSIVELY via sanitized `PAWSH_TRIGGER_*` environment variables,
//!    NEVER interpolated into `sh -c` or argv.
//! 3. **Bounded resources**: `stdin(Stdio::null())`, `kill_on_drop(true)`, clamped timeout
//!    (`1s..=60s`), bounded stdout/stderr (`16 KiB`), and P1.5 `SecretRedactor` scrubbing on logs.

use pawsh_core::{SecretRedactor, SessionId};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 10_000;
pub const MIN_SCRIPT_TIMEOUT_MS: u64 = 1_000;
pub const MAX_SCRIPT_TIMEOUT_MS: u64 = 60_000;
pub const SCRIPT_CONFIRM_TTL_MS: u64 = 30_000;
pub const MAX_ENV_VALUE_BYTES: usize = 4096;
pub const MAX_SCRIPT_OUTPUT_BYTES: usize = 16 * 1024;

/// Confirmation request queued when a `RunScript` trigger matches terminal output.
///
/// Must be explicitly approved by the user before [`execute_confirmed_script`] will run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScriptConfirmation {
    pub request_id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub session_id: SessionId,
    pub session_label: String,
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub timeout_ms: u64,
    pub env_vars: BTreeMap<String, String>,
    pub matched_excerpt: String,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

impl PendingScriptConfirmation {
    #[inline]
    pub const fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }

    /// Compact display summary of the command (`program arg1 arg2`).
    pub fn command_summary(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

/// Captured outcome of an explicitly confirmed, sandboxed trigger script run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptExecutionOutcome {
    pub request_id: String,
    pub rule_id: String,
    pub rule_name: String,
    pub session_id: SessionId,
    pub session_label: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub duration_ms: u64,
}

/// Validates static executable path and argv entries (rejects empty program or NUL bytes).
pub fn validate_script_spec(program: &str, args: &[String]) -> Result<(), String> {
    let trimmed = program.trim();
    if trimmed.is_empty() {
        return Err("Script executable path cannot be empty".to_string());
    }
    if trimmed.contains('\0') {
        return Err("Script executable path contains invalid NUL byte".to_string());
    }
    for (i, arg) in args.iter().enumerate() {
        if arg.contains('\0') {
            return Err(format!("Script argument #{i} contains invalid NUL byte"));
        }
    }
    Ok(())
}

/// Parses a whitespace-delimited argument string honoring simple single/double quotes
/// (used by the Settings tab inline editor to populate static `args: Vec<String>`).
pub fn parse_static_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if in_double {
            match ch {
                '\\' => escaped = true,
                '"' => in_double = false,
                other => cur.push(other),
            }
            continue;
        }
        match ch {
            '\'' => in_single = true,
            '"' => in_double = true,
            '\\' => escaped = true,
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Formats `args` back into a displayable space-separated string for the inline editor.
pub fn format_static_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() || a.chars().any(char::is_whitespace) {
                format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds safe `PAWSH_TRIGGER_*` environment variables carrying the matched substring, line,
/// and capture groups without ANY shell string interpolation.
pub fn build_trigger_env_vars(
    rule_id: &str,
    rule_name: &str,
    session_label: &str,
    matched_text: &str,
    line_text: &str,
    numbered_groups: &[Option<String>],
    named_groups: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "PAWSH_TRIGGER_RULE_ID".to_string(),
        sanitize_env_value(rule_id),
    );
    env.insert(
        "PAWSH_TRIGGER_RULE_NAME".to_string(),
        sanitize_env_value(rule_name),
    );
    env.insert(
        "PAWSH_TRIGGER_SESSION".to_string(),
        sanitize_env_value(session_label),
    );
    env.insert(
        "PAWSH_TRIGGER_MATCH".to_string(),
        sanitize_env_value(matched_text),
    );
    env.insert(
        "PAWSH_TRIGGER_LINE".to_string(),
        sanitize_env_value(line_text),
    );

    for (idx, val_opt) in numbered_groups.iter().enumerate().skip(1).take(16) {
        if let Some(val) = val_opt {
            env.insert(
                format!("PAWSH_TRIGGER_GROUP_{idx}"),
                sanitize_env_value(val),
            );
        }
    }

    for (name, val) in named_groups.iter().take(16) {
        let key_suffix = sanitize_env_key_suffix(name);
        if !key_suffix.is_empty() {
            env.insert(
                format!("PAWSH_TRIGGER_CAP_{key_suffix}"),
                sanitize_env_value(val),
            );
        }
    }

    env
}

fn sanitize_env_value(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|&c| c != '\0').collect();
    if cleaned.len() <= MAX_ENV_VALUE_BYTES {
        return cleaned;
    }
    let mut end = MAX_ENV_VALUE_BYTES;
    while end > 0 && !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    cleaned[..end].to_string()
}

fn sanitize_env_key_suffix(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .take(32)
        .collect()
}

/// Executes a verified, non-expired [`PendingScriptConfirmation`] inside a bounded child process
/// (`stdin = null`, `kill_on_drop(true)`, clamped timeout, direct argv — zero shell expansion!).
pub async fn execute_confirmed_script(
    req: &PendingScriptConfirmation,
    now_ms: u64,
) -> Result<ScriptExecutionOutcome, String> {
    if req.is_expired(now_ms) {
        return Err("Script confirmation expired before execution".to_string());
    }
    validate_script_spec(&req.program, &req.args)?;

    let timeout_ms = req
        .timeout_ms
        .clamp(MIN_SCRIPT_TIMEOUT_MS, MAX_SCRIPT_TIMEOUT_MS);

    let mut cmd = tokio::process::Command::new(req.program.trim());
    cmd.args(&req.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(dir) = req
        .working_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        cmd.current_dir(dir);
    }

    for (k, v) in &req.env_vars {
        cmd.env(k, v);
    }

    let start = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn '{}': {e}", req.program))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let redactor = SecretRedactor::builtin_only();
    let res = tokio::time::timeout(Duration::from_millis(timeout_ms), async move {
        let stdout_fut = async move {
            match stdout_pipe {
                Some(pipe) => read_bounded_and_drain(pipe, MAX_SCRIPT_OUTPUT_BYTES).await,
                None => Ok(Vec::new()),
            }
        };
        let stderr_fut = async move {
            match stderr_pipe {
                Some(pipe) => read_bounded_and_drain(pipe, MAX_SCRIPT_OUTPUT_BYTES).await,
                None => Ok(Vec::new()),
            }
        };
        let (status_res, stdout_res, stderr_res) =
            tokio::join!(child.wait(), stdout_fut, stderr_fut);
        let status = status_res?;
        let stdout = stdout_res.unwrap_or_default();
        let stderr = stderr_res.unwrap_or_default();
        Ok::<(std::process::ExitStatus, Vec<u8>, Vec<u8>), std::io::Error>((status, stdout, stderr))
    })
    .await;
    let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    match res {
        Ok(Ok((status, raw_stdout, raw_stderr))) => {
            let stdout = bound_and_redact(&raw_stdout, &redactor);
            let stderr = bound_and_redact(&raw_stderr, &redactor);
            Ok(ScriptExecutionOutcome {
                request_id: req.request_id.clone(),
                rule_id: req.rule_id.clone(),
                rule_name: req.rule_name.clone(),
                session_id: req.session_id,
                session_label: req.session_label.clone(),
                exit_code: status.code(),
                timed_out: false,
                stdout,
                stderr,
                error: None,
                duration_ms,
            })
        }
        Ok(Err(err)) => Ok(ScriptExecutionOutcome {
            request_id: req.request_id.clone(),
            rule_id: req.rule_id.clone(),
            rule_name: req.rule_name.clone(),
            session_id: req.session_id,
            session_label: req.session_label.clone(),
            exit_code: None,
            timed_out: false,
            stdout: String::new(),
            stderr: String::new(),
            error: Some(err.to_string()),
            duration_ms,
        }),
        Err(_) => Ok(ScriptExecutionOutcome {
            request_id: req.request_id.clone(),
            rule_id: req.rule_id.clone(),
            rule_name: req.rule_name.clone(),
            session_id: req.session_id,
            session_label: req.session_label.clone(),
            exit_code: None,
            timed_out: true,
            stdout: String::new(),
            stderr: String::new(),
            error: Some(format!("Script timed out after {timeout_ms}ms")),
            duration_ms,
        }),
    }
}

/// Reads up to `limit` bytes into memory while draining any remaining bytes to EOF so a
/// verbose child process can neither OOM Pawsh nor deadlock on a full OS pipe.
async fn read_bounded_and_drain<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> std::io::Result<Vec<u8>> {
    let mut captured = Vec::with_capacity(limit.min(4096));
    let mut chunk = [0u8; 4096];
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        if captured.len() < limit {
            let take = (limit - captured.len()).min(n);
            captured.extend_from_slice(&chunk[..take]);
        }
    }
    Ok(captured)
}

fn bound_and_redact(bytes: &[u8], redactor: &SecretRedactor) -> String {
    let slice = if bytes.len() > MAX_SCRIPT_OUTPUT_BYTES {
        &bytes[..MAX_SCRIPT_OUTPUT_BYTES]
    } else {
        bytes
    };
    let text = String::from_utf8_lossy(slice);
    redactor.redact(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_var_builder_strips_nuls_and_sanitizes_named_captures_safely() {
        let mut named = BTreeMap::new();
        named.insert("host-name".to_string(), "web-01\0; rm -rf /".to_string());
        let env = build_trigger_env_vars(
            "r1",
            "Deploy Alert",
            "prod-01",
            "$(touch /tmp/pwn); echo hi",
            "ERROR: $(touch /tmp/pwn); echo hi",
            &[Some("full".to_string()), Some("cap1".to_string())],
            &named,
        );
        assert_eq!(
            env.get("PAWSH_TRIGGER_MATCH").map(String::as_str),
            Some("$(touch /tmp/pwn); echo hi")
        );
        assert_eq!(
            env.get("PAWSH_TRIGGER_GROUP_1").map(String::as_str),
            Some("cap1")
        );
        assert_eq!(
            env.get("PAWSH_TRIGGER_CAP_HOST_NAME").map(String::as_str),
            Some("web-01; rm -rf /")
        );
        assert!(!env.values().any(|v| v.contains('\0')));
    }

    #[tokio::test]
    async fn script_execution_enforces_expiry_and_passes_untrusted_match_inertly_via_env() {
        let sentinel = std::env::temp_dir().join(format!(
            "pawsh-trig-inject-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let malicious_match = format!(
            "$(touch {}) && touch {}",
            sentinel.display(),
            sentinel.display()
        );
        let env_vars = build_trigger_env_vars(
            "rule.script",
            "Script Test",
            "local",
            &malicious_match,
            &malicious_match,
            &[],
            &BTreeMap::new(),
        );

        let expired = PendingScriptConfirmation {
            request_id: "req-exp".to_string(),
            rule_id: "rule.script".to_string(),
            rule_name: "Script Test".to_string(),
            session_id: SessionId::new(),
            session_label: "local".to_string(),
            program: "/usr/bin/env".to_string(),
            args: Vec::new(),
            working_dir: None,
            timeout_ms: 5_000,
            env_vars: env_vars.clone(),
            matched_excerpt: malicious_match.clone(),
            created_at_ms: 1_000,
            expires_at_ms: 2_000,
        };
        let _ = execute_confirmed_script(&expired, 2_500)
            .await
            .expect_err("expired confirmation must be rejected");

        // Execute `/usr/bin/env` directly (no shell) and assert PAWSH_TRIGGER_MATCH is passed
        // verbatim while the injected command was NEVER executed!
        #[cfg(unix)]
        {
            let valid = PendingScriptConfirmation {
                expires_at_ms: 60_000,
                ..expired
            };
            let out = execute_confirmed_script(&valid, 5_000)
                .await
                .expect("execute env");
            assert_eq!(out.exit_code, Some(0));
            assert!(!out.timed_out);
            assert!(
                out.stdout
                    .contains(&format!("PAWSH_TRIGGER_MATCH={malicious_match}"))
            );
            assert!(
                !sentinel.exists(),
                "untrusted terminal text in PAWSH_TRIGGER_MATCH must never execute"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn script_execution_enforces_bounded_timeout_with_kill_on_drop() {
        let req = PendingScriptConfirmation {
            request_id: "req-timeout".to_string(),
            rule_id: "r-to".to_string(),
            rule_name: "Slow".to_string(),
            session_id: SessionId::new(),
            session_label: "local".to_string(),
            program: "/bin/sleep".to_string(),
            args: vec!["30".to_string()],
            working_dir: None,
            timeout_ms: MIN_SCRIPT_TIMEOUT_MS,
            env_vars: BTreeMap::new(),
            matched_excerpt: "SLOW".to_string(),
            created_at_ms: 0,
            expires_at_ms: 60_000,
        };
        let out = execute_confirmed_script(&req, 100)
            .await
            .expect("timeout handled cleanly");
        assert!(out.timed_out);
        assert!(out.error.is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn script_execution_bounds_large_stdout_without_unbounded_buffering() {
        let req = PendingScriptConfirmation {
            request_id: "req-large".to_string(),
            rule_id: "r-large".to_string(),
            rule_name: "Large Output".to_string(),
            session_id: SessionId::new(),
            session_label: "local".to_string(),
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                "dd if=/dev/zero bs=4096 count=24 2>/dev/null | tr '\\0' 'A'".to_string(),
            ],
            working_dir: None,
            timeout_ms: 5_000,
            env_vars: BTreeMap::new(),
            matched_excerpt: "BIG".to_string(),
            created_at_ms: 0,
            expires_at_ms: 60_000,
        };
        let out = execute_confirmed_script(&req, 100)
            .await
            .expect("large output script completes cleanly");
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
        assert_eq!(out.stdout.len(), MAX_SCRIPT_OUTPUT_BYTES);
        assert!(out.stdout.bytes().all(|b| b == b'A'));
    }
}
