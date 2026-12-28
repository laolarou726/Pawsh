//! Safe, bounded, off-UI-thread step executors for AI Agent Mode (`RunCommand`, `ReadFile`,
//! and `McpTool`), guaranteeing P1.5 `SecretRedactor` scrubbing BEFORE any output is returned.

use crate::agent::state_machine::{
    AgentStepOutcome, MAX_COMMAND_OUTPUT_BYTES, MAX_READ_FILE_BYTES, MAX_READ_FILE_LINES,
};
use crate::mcp::protocol::MAX_MCP_TIMEOUT_SECS;
use crate::mcp::{MIN_MCP_TIMEOUT_SECS, McpClientManager, McpServerConfig};
use crate::streaming::StreamCancelToken;
use pawsh_core::SecretRedactor;
use regex::Regex;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use zeroize::Zeroizing;

/// Maximum post-exit grace period to drain inherited stdout/stderr pipes after the direct child
/// process exits (prevents backgrounded descendants like `sleep 60 &` from hanging indefinitely).
const POST_EXIT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);

/// Errors produced during bounded step preparation or execution.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum AgentExecError {
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("refusing to read symlink: {0}")]
    SymlinkRejected(String),
    #[error("target is not a regular file: {0}")]
    NotRegularFile(String),
    #[error("binary or non-UTF-8 file cannot be read into AI context: {0}")]
    BinaryFile(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("command timed out after {0}s")]
    TimedOut(u64),
    #[error("step execution cancelled")]
    Cancelled,
}

/// Platform `O_NOFOLLOW` open flag on Unix targets (zero extra crate dependencies).
#[cfg(unix)]
const fn unix_o_nofollow_flag() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100
    }
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    {
        0x8000
    }
    #[cfg(all(
        target_os = "linux",
        not(any(target_arch = "aarch64", target_arch = "arm"))
    ))]
    {
        0x0002_0000
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        target_os = "linux"
    )))]
    {
        0
    }
}

/// Resolves `requested_path` against optional `cwd` (expanding `~`), rejects symlinks and
/// non-regular files, and returns `(resolved_absolute_path, file_size_bytes)` BEFORE user approval
/// so the operator sees the exact resolved file path.
pub fn resolve_and_validate_read_file_path(
    requested_path: &str,
    cwd: Option<&str>,
) -> Result<(PathBuf, u64), AgentExecError> {
    let trimmed = requested_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(AgentExecError::InvalidPath(
            "path must not be empty or contain NUL bytes".to_string(),
        ));
    }

    let expanded = pawsh_core::fs::expand_tilde(trimmed);
    let candidate = if expanded.is_absolute() {
        expanded
    } else if let Some(base) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        PathBuf::from(base).join(&expanded)
    } else {
        std::env::current_dir()
            .map_err(|e| AgentExecError::Io(e.to_string()))?
            .join(&expanded)
    };

    // Inspect target without following final symlink.
    let sym_meta = fs::symlink_metadata(&candidate)
        .map_err(|e| AgentExecError::Io(format!("cannot stat '{}': {e}", candidate.display())))?;
    if sym_meta.file_type().is_symlink() {
        return Err(AgentExecError::SymlinkRejected(
            candidate.display().to_string(),
        ));
    }
    if !sym_meta.file_type().is_file() {
        return Err(AgentExecError::NotRegularFile(
            candidate.display().to_string(),
        ));
    }

    // Canonicalize parent directory so the displayed path is clean and unambiguous without
    // following a symlink on the target filename itself.
    let resolved =
        if let (Some(parent), Some(file_name)) = (candidate.parent(), candidate.file_name()) {
            match fs::canonicalize(parent) {
                Ok(canon_parent) => canon_parent.join(file_name),
                Err(_) => candidate,
            }
        } else {
            candidate
        };

    Ok((resolved, sym_meta.len()))
}

/// Reads at most [`MAX_READ_FILE_BYTES`] (64 KiB) from a verified regular file (using `O_NOFOLLOW`
/// on Unix), rejects binary/non-UTF-8 files, caps to `max_lines`, and scrubs the entire contents
/// through P1.5 [`SecretRedactor`] BEFORE returning.
pub fn execute_read_file_bounded(
    resolved_path: &Path,
    max_lines: usize,
    redactor: &SecretRedactor,
) -> Result<AgentStepOutcome, AgentExecError> {
    let started = Instant::now();
    let sym_meta = fs::symlink_metadata(resolved_path).map_err(|e| {
        AgentExecError::Io(format!("cannot stat '{}': {e}", resolved_path.display()))
    })?;
    if sym_meta.file_type().is_symlink() {
        return Err(AgentExecError::SymlinkRejected(
            resolved_path.display().to_string(),
        ));
    }
    if !sym_meta.file_type().is_file() {
        return Err(AgentExecError::NotRegularFile(
            resolved_path.display().to_string(),
        ));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let nofollow = unix_o_nofollow_flag();
        if nofollow != 0 {
            opts.custom_flags(nofollow);
        }
    }

    let file = opts.open(resolved_path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(62) || e.raw_os_error() == Some(40) {
            // ELOOP on macOS (62) or Linux (40) when O_NOFOLLOW rejects a symlink
            return AgentExecError::SymlinkRejected(resolved_path.display().to_string());
        }
        AgentExecError::Io(format!("failed to open '{}': {e}", resolved_path.display()))
    })?;

    // Re-check fstat on the open descriptor so FIFOs/devices/directories can never be read.
    let fd_meta = file
        .metadata()
        .map_err(|e| AgentExecError::Io(e.to_string()))?;
    if !fd_meta.file_type().is_file() {
        return Err(AgentExecError::NotRegularFile(
            resolved_path.display().to_string(),
        ));
    }

    let mut raw_bytes = Zeroizing::new(Vec::with_capacity(MAX_READ_FILE_BYTES.min(8192)));
    file.take((MAX_READ_FILE_BYTES + 1) as u64)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| AgentExecError::Io(format!("failed reading file: {e}")))?;

    let byte_truncated = raw_bytes.len() > MAX_READ_FILE_BYTES;
    if byte_truncated {
        raw_bytes.truncate(MAX_READ_FILE_BYTES);
    }

    // Binary guard: reject any NUL byte immediately.
    if raw_bytes.contains(&0u8) {
        return Err(AgentExecError::BinaryFile(
            resolved_path.display().to_string(),
        ));
    }

    // UTF-8 guard: if truncated exactly at 64 KiB, trim at most 3 trailing incomplete UTF-8 bytes;
    // any other invalid UTF-8 sequence indicates a binary file.
    let text_str = match std::str::from_utf8(raw_bytes.as_slice()) {
        Ok(s) => s,
        Err(err) if byte_truncated && err.error_len().is_none() && err.valid_up_to() > 0 => {
            std::str::from_utf8(&raw_bytes[..err.valid_up_to()])
                .map_err(|_| AgentExecError::BinaryFile(resolved_path.display().to_string()))?
        }
        Err(_) => {
            return Err(AgentExecError::BinaryFile(
                resolved_path.display().to_string(),
            ));
        }
    };

    // Redact the full bounded UTF-8 text BEFORE slicing to `max_lines` (and close any PEM private
    // key block truncated at the 64 KiB cap) so multi-line PEM private key body lines straddling
    // `max_lines` or the 64 KiB boundary can NEVER leak unredacted!
    let sanitized_full = redact_with_unclosed_pem_guard(text_str, redactor);
    let line_cap = max_lines.clamp(1, MAX_READ_FILE_LINES);
    let mut lines: Vec<&str> = Vec::with_capacity(line_cap.min(256));
    let mut line_truncated = false;
    for line in sanitized_full.text.lines() {
        if lines.len() >= line_cap {
            line_truncated = true;
            break;
        }
        lines.push(line);
    }

    let mut excerpt = lines.join("\n");
    if byte_truncated || line_truncated {
        excerpt.push_str("\n...[truncated to safe 64 KiB / line limit]");
    }

    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(AgentStepOutcome {
        succeeded: true,
        exit_code: None,
        redacted_output: excerpt,
        redacted_secrets_count: sanitized_full.redacted_count,
        error: None,
        timed_out: false,
        duration_ms,
    })
}

static PEM_BEGIN_RE: OnceLock<Option<Regex>> = OnceLock::new();
static PEM_END_RE: OnceLock<Option<Regex>> = OnceLock::new();

fn pem_begin_re() -> Option<&'static Regex> {
    PEM_BEGIN_RE
        .get_or_init(|| Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----").ok())
        .as_ref()
}

fn pem_end_re() -> Option<&'static Regex> {
    PEM_END_RE
        .get_or_init(|| Regex::new(r"-----END [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----").ok())
        .as_ref()
}

/// Redacts `raw` through `redactor`, automatically closing any unclosed PEM private key block
/// (e.g. truncated by a 64 KiB file or stdout cap) using the exact PEM marker grammar from
/// `pawsh_core::redaction` so prose/docs are never corrupted and trailing key material never leaks.
fn redact_with_unclosed_pem_guard(
    raw: &str,
    redactor: &SecretRedactor,
) -> pawsh_core::RedactionResult {
    if !redactor.is_enabled() || !raw.contains("PRIVATE KEY") {
        return redactor.redact_detailed(raw);
    }
    let (Some(begin_re), Some(end_re)) = (pem_begin_re(), pem_end_re()) else {
        return redactor.redact_detailed(raw);
    };
    if let Some(last_begin) = begin_re.find_iter(raw).last() {
        let has_valid_end_after = end_re.is_match(&raw[last_begin.end()..]);
        if !has_valid_end_after {
            let mut closed = Zeroizing::new(String::with_capacity(raw.len() + 32));
            closed.push_str(raw);
            closed.push_str("\n-----END PRIVATE KEY-----");
            return redactor.redact_detailed(&closed);
        }
    }
    redactor.redact_detailed(raw)
}

/// Executes an explicitly user-approved local shell command off the UI thread with bounded
/// timeout, cooperative cancellation, `kill_on_drop(true)`, bounded stdout+stderr capture, and
/// mandatory P1.5 [`SecretRedactor`] scrubbing.
pub async fn execute_run_command_bounded(
    command: &str,
    cwd: Option<&str>,
    timeout: Duration,
    cancel: &StreamCancelToken,
    redactor: &SecretRedactor,
) -> Result<AgentStepOutcome, AgentExecError> {
    if cancel.is_cancelled() {
        return Err(AgentExecError::Cancelled);
    }
    let started = Instant::now();

    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("cmd.exe");
        // `/S /C` strips exactly the outermost quote pair so embedded double-quoted paths
        // (e.g. `type "C:\path\file.txt"`) are not corrupted by Rust's `\"` argv escaping.
        c.args(["/S", "/C"]).raw_arg(format!("\"{command}\""));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", command]);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        let path = Path::new(dir);
        if path.is_dir() {
            cmd.current_dir(path);
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AgentExecError::Io(format!("failed to spawn shell command: {e}")))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let half_cap = MAX_COMMAND_OUTPUT_BYTES / 2;
    let stdout_shared = std::sync::Arc::new(parking_lot::Mutex::new((Vec::<u8>::new(), false)));
    let stderr_shared = std::sync::Arc::new(parking_lot::Mutex::new((Vec::<u8>::new(), false)));
    let out_buf = std::sync::Arc::clone(&stdout_shared);
    let err_buf = std::sync::Arc::clone(&stderr_shared);
    let mut out_task = tokio::spawn(async move {
        read_stream_bounded_into(stdout, half_cap, &out_buf).await;
    });
    let mut err_task = tokio::spawn(async move {
        read_stream_bounded_into(stderr, half_cap, &err_buf).await;
    });

    let status_res = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_millis(300), child.wait()).await;
            out_task.abort();
            err_task.abort();
            return Err(AgentExecError::Cancelled);
        }
        res = tokio::time::timeout(timeout, child.wait()) => res,
    };

    let status = match status_res {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            out_task.abort();
            err_task.abort();
            return Err(AgentExecError::Io(format!("command wait failed: {e}")));
        }
        Err(_) => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_millis(300), child.wait()).await;
            out_task.abort();
            err_task.abort();
            return Ok(AgentStepOutcome {
                succeeded: false,
                exit_code: None,
                redacted_output: String::new(),
                redacted_secrets_count: 0,
                error: Some(format!("command timed out after {}s", timeout.as_secs())),
                timed_out: true,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        }
    };

    // Bounded, cancellable post-exit pipe drain so background descendants inheriting stdout/stderr
    // (e.g. `sleep 60 &`) can never hang step execution indefinitely.
    let drain_cancelled = tokio::select! {
        biased;
        () = cancel.cancelled() => true,
        _ = tokio::time::timeout(POST_EXIT_DRAIN_TIMEOUT, async {
            let _ = (&mut out_task).await;
            let _ = (&mut err_task).await;
        }) => false,
    };
    out_task.abort();
    err_task.abort();
    if drain_cancelled {
        return Err(AgentExecError::Cancelled);
    }

    let (stdout_bytes, stdout_trunc) = {
        let mut g = stdout_shared.lock();
        (std::mem::take(&mut g.0), g.1)
    };
    let (stderr_bytes, stderr_trunc) = {
        let mut g = stderr_shared.lock();
        (std::mem::take(&mut g.0), g.1)
    };

    let mut combined = Zeroizing::new(String::new());
    if !stdout_bytes.is_empty() {
        combined.push_str(&String::from_utf8_lossy(&stdout_bytes));
        if stdout_trunc {
            combined.push_str("\n...[stdout truncated]");
        }
    }
    if !stderr_bytes.is_empty() {
        if !combined.is_empty() {
            combined.push_str("\n--- stderr ---\n");
        }
        combined.push_str(&String::from_utf8_lossy(&stderr_bytes));
        if stderr_trunc {
            combined.push_str("\n...[stderr truncated]");
        }
    }

    let redacted = redact_with_unclosed_pem_guard(&combined, redactor);
    let exit_code = status.code();
    let succeeded = exit_code == Some(0);
    let error = if succeeded {
        None
    } else {
        Some(match exit_code {
            Some(code) => format!("command exited with non-zero status {code}"),
            None => "command terminated by signal".to_string(),
        })
    };

    Ok(AgentStepOutcome {
        succeeded,
        exit_code,
        redacted_output: redacted.text,
        redacted_secrets_count: redacted.redacted_count,
        error,
        timed_out: false,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

async fn read_stream_bounded_into<R: tokio::io::AsyncRead + Unpin>(
    stream: Option<R>,
    max_bytes: usize,
    target: &parking_lot::Mutex<(Vec<u8>, bool)>,
) {
    let Some(mut reader) = stream else {
        return;
    };
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut guard = target.lock();
                if guard.0.len() < max_bytes {
                    let take = n.min(max_bytes - guard.0.len());
                    guard.0.extend_from_slice(&chunk[..take]);
                    if take < n {
                        guard.1 = true;
                    }
                } else {
                    guard.1 = true;
                }
            }
        }
    }
}

/// Bundled parameters for executing an explicitly approved MCP tool call.
pub struct McpToolExecParams<'a> {
    pub manager: &'a McpClientManager,
    pub server: &'a McpServerConfig,
    pub allow_insecure_http: bool,
    pub auth_secret: Option<Zeroizing<String>>,
    pub tool: &'a str,
    pub arguments: Value,
}

/// Executes an explicitly user-approved MCP tool call via [`McpClientManager`], scrubbing the
/// tool output through P1.5 [`SecretRedactor`] BEFORE returning it to the LLM.
///
/// Uses the server's configured per-request timeout; callers inside Agent Mode should prefer
/// [`execute_mcp_tool_bounded_with_timeout`] to enforce the agent max timeout ceiling as well.
pub async fn execute_mcp_tool_bounded(
    params: McpToolExecParams<'_>,
    cancel: &StreamCancelToken,
    redactor: &SecretRedactor,
) -> AgentStepOutcome {
    let max_timeout = Duration::from_secs(
        params
            .server
            .timeout_secs
            .clamp(MIN_MCP_TIMEOUT_SECS, MAX_MCP_TIMEOUT_SECS),
    );
    execute_mcp_tool_bounded_with_timeout(params, max_timeout, cancel, redactor).await
}

/// Executes an explicitly user-approved MCP tool call via [`McpClientManager`] bounded above by
/// `max_timeout`, scrubbing the tool output through P1.5 [`SecretRedactor`] BEFORE returning it.
///
/// If `max_timeout` expires before the MCP server responds, the in-flight call is dropped, the
/// server's pooled connection is disconnected cleanly to avoid out-of-sync JSON-RPC frames, and
/// a `timed_out: true` [`AgentStepOutcome`] is returned.
pub async fn execute_mcp_tool_bounded_with_timeout(
    params: McpToolExecParams<'_>,
    max_timeout: Duration,
    cancel: &StreamCancelToken,
    redactor: &SecretRedactor,
) -> AgentStepOutcome {
    let started = Instant::now();
    if cancel.is_cancelled() {
        return AgentStepOutcome {
            succeeded: false,
            exit_code: None,
            redacted_output: String::new(),
            redacted_secrets_count: 0,
            error: Some("step execution cancelled".to_string()),
            timed_out: false,
            duration_ms: 0,
        };
    }

    let server_id = params.server.id.clone();
    let tool_name = params.tool;
    let manager = params.manager;
    let call_outcome = tokio::select! {
        biased;
        () = cancel.cancelled() => {
            return AgentStepOutcome {
                succeeded: false,
                exit_code: None,
                redacted_output: String::new(),
                redacted_secrets_count: 0,
                error: Some("step execution cancelled".to_string()),
                timed_out: false,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            };
        }
        res = tokio::time::timeout(
            max_timeout,
            manager.call_tool(
                params.server,
                params.allow_insecure_http,
                params.auth_secret,
                tool_name,
                params.arguments,
                cancel,
            ),
        ) => res,
    };

    let Ok(tool_res) = call_outcome else {
        manager.disconnect_server_sync(&server_id);
        let timeout_label = if max_timeout.as_secs() > 0 {
            format!("{}s", max_timeout.as_secs())
        } else {
            format!("{}ms", max_timeout.as_millis())
        };
        return AgentStepOutcome {
            succeeded: false,
            exit_code: None,
            redacted_output: String::new(),
            redacted_secrets_count: 0,
            error: Some(format!(
                "MCP tool '{tool_name}' timed out after {timeout_label}"
            )),
            timed_out: true,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        };
    };

    match tool_res {
        Ok(result) => {
            let raw = Zeroizing::new(result.content_text);
            let redacted = redactor.redact_detailed(&raw);
            let succeeded = !result.is_error;
            let error = result.is_error.then(|| {
                if redacted.text.trim().is_empty() {
                    format!("MCP tool '{tool_name}' returned an error")
                } else {
                    redacted.text.chars().take(240).collect()
                }
            });
            AgentStepOutcome {
                succeeded,
                exit_code: None,
                redacted_output: redacted.text,
                redacted_secrets_count: redacted.redacted_count,
                error,
                timed_out: false,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            }
        }
        Err(err) => {
            let timed_out = matches!(err, crate::mcp::McpError::Timeout(_));
            if timed_out {
                manager.disconnect_server_sync(&server_id);
            }
            let safe_err = redactor.redact(&err.to_string());
            AgentStepOutcome {
                succeeded: false,
                exit_code: None,
                redacted_output: String::new(),
                redacted_secrets_count: 0,
                error: Some(safe_err),
                timed_out,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            }
        }
    }
}
