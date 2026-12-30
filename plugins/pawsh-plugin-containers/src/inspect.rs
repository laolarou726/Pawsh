//! Bounded, searchable JSON & metadata inspect view for Docker, Podman, nerdctl containers,
//! and Kubernetes pods (local or over remote SSH via [`RemoteCommandRunner`]).

use crate::OVERLAY_INSPECT;
use crate::actions::ManagedTarget;
use crate::argv::{
    ContainerCommandSpec, remote_binary_name, shell_quote_posix, validate_identifier,
};
use crate::discovery::detect_binary_on_path;
use crate::i18n::{ContainersKey, localize, localize_fmt};
use crate::model::{ContainersPluginConfig, DiscoverySource};
use crate::ui_plugin::{ACTIONS, ContainersUiMsg};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement,
    SharedString, Styled, div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::RemoteCommandRunner;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Modal, SearchInput, TextEditState,
    Tone, VirtualList,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use serde_json::Value;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::AsyncReadExt as _;

/// Strict output cap (2 MiB) so massive container/pod specs can never OOM the UI process.
pub const MAX_INSPECT_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_INSPECT_READ_LIMIT: u64 = (MAX_INSPECT_OUTPUT_BYTES as u64) + 1;
const MAX_INSPECT_STDERR_BYTES: usize = 16 * 1024;

/// Bounded timeout for `inspect` / `kubectl get pod -o json` subprocess and remote commands.
pub const INSPECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum lines indexed inside the virtualized GPUI inspect viewport.
pub const MAX_RENDERED_LINES: usize = 50_000;

const MARKER_INSPECT_BEGIN: &str = "===PAWSH_CTR_INSP_BEGIN===";
const MARKER_INSPECT_META: &str = "===PAWSH_CTR_INSP_META===";
const MARKER_INSPECT_RC: &str = "===PAWSH_CTR_INSP_RC===";

/// High-level metadata extracted from OCI inspect JSON or Kubernetes Pod JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InspectSummary {
    pub image: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub ip_address: Option<String>,
    pub restart_count: Option<u64>,
    pub env_count: usize,
    pub mount_count: usize,
}

/// Bounded, pretty-printed inspect document ready for search/filter and clipboard copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectDocument {
    pub pretty_json: String,
    pub lines: Vec<String>,
    pub summary: InspectSummary,
    pub truncated: bool,
    pub raw_byte_len: usize,
}

/// Foreground/shared state for the Inspect JSON modal.
#[derive(Clone, Debug)]
pub struct InspectModalState {
    pub request_id: u64,
    pub target: ManagedTarget,
    pub source: DiscoverySource,
    pub loading: bool,
    pub error: Option<String>,
    pub document: Option<InspectDocument>,
}

impl InspectModalState {
    pub fn loading(request_id: u64, target: ManagedTarget, source: DiscoverySource) -> Self {
        Self {
            request_id,
            target,
            source,
            loading: true,
            error: None,
            document: None,
        }
    }
}

/// Builds a validated direct-argv inspect command for `target`.
pub fn build_inspect_command(
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
) -> Result<ContainerCommandSpec, String> {
    match target {
        ManagedTarget::Oci {
            runtime, id, name, ..
        } => {
            let program = config.binary_for_runtime(*runtime).to_string();
            if program.is_empty() {
                return Err(format!("{} binary path is empty", runtime.display_name()));
            }
            let raw_id = if id.trim().is_empty() {
                name.as_str()
            } else {
                id.as_str()
            };
            let valid_id = validate_identifier("container", raw_id).map_err(|e| e.to_string())?;
            let args = vec!["inspect".to_string(), valid_id];
            let display_command = format!("{program} {}", args.join(" "));
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
        ManagedTarget::KubePod {
            context,
            namespace,
            pod,
        } => {
            let program = config.kubectl_binary.trim().to_string();
            if program.is_empty() {
                return Err("kubectl binary path is empty".to_string());
            }
            let valid_ns =
                validate_identifier("namespace", namespace).map_err(|e| e.to_string())?;
            let valid_pod = validate_identifier("pod", pod).map_err(|e| e.to_string())?;
            let mut args = Vec::new();
            if let Some(ctx) = context.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let valid_ctx = validate_identifier("context", ctx).map_err(|e| e.to_string())?;
                args.push("--context".to_string());
                args.push(valid_ctx);
            }
            args.push("-n".to_string());
            args.push(valid_ns);
            args.push("get".to_string());
            args.push("pod".to_string());
            args.push(valid_pod);
            args.push("-o".to_string());
            args.push("json".to_string());
            let display_command = format!("{program} {}", args.join(" "));
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
    }
}

/// Builds a validated, single-line POSIX remote shell inspect command for SSH `exec`.
///
/// Executes `"$@"` strictly **once**, caps transmitted stdout to [`MAX_INSPECT_OUTPUT_BYTES`] + 1
/// bytes (and stderr to 16 KiB), keeps stderr separate from stdout JSON, and preserves the exact
/// command exit status.
pub fn build_remote_inspect_command(
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
) -> Result<String, String> {
    let mut remote_cfg = config.clone();
    remote_cfg.docker_binary = remote_binary_name(&config.docker_binary, "docker");
    remote_cfg.podman_binary = remote_binary_name(&config.podman_binary, "podman");
    remote_cfg.nerdctl_binary = remote_binary_name(&config.nerdctl_binary, "nerdctl");
    remote_cfg.kubectl_binary = remote_binary_name(&config.kubectl_binary, "kubectl");

    let spec = build_inspect_command(target, &remote_cfg)?;
    let mut quoted = Vec::with_capacity(spec.args.len() + 1);
    quoted.push(shell_quote_posix(&spec.program));
    for arg in &spec.args {
        quoted.push(shell_quote_posix(arg));
    }

    Ok(format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
exec 3>&1; \
printf \"{MARKER_INSPECT_BEGIN}\\n\"; \
meta=$( {{ {{ {{ \"$@\" 2>&4 3>&-; printf \"\\n{MARKER_INSPECT_RC}%d\\n\" \"$?\" >&5; }} | head -c {MAX_INSPECT_READ_LIMIT} >&3; }} 4>&1 | head -c {MAX_INSPECT_STDERR_BYTES}; }} 5>&1 ); \
printf \"\\n{MARKER_INSPECT_META}\\n%s\\n\" \"$meta\"' _ {}",
        quoted.join(" ")
    ))
}

/// Parses output emitted by [`build_remote_inspect_command`].
pub fn parse_remote_inspect_output(raw: &str) -> Result<String, String> {
    let begin_idx = raw
        .find(MARKER_INSPECT_BEGIN)
        .ok_or_else(|| "remote host did not return POSIX inspect output".to_string())?;
    let after_begin_marker = &raw[begin_idx + MARKER_INSPECT_BEGIN.len()..];
    let after_begin = after_begin_marker
        .strip_prefix("\r\n")
        .or_else(|| after_begin_marker.strip_prefix('\n'))
        .ok_or_else(|| "remote host did not return POSIX inspect output".to_string())?;

    let (body, meta) = split_trailing_meta(after_begin, MARKER_INSPECT_META)
        .ok_or_else(|| "remote host did not return POSIX inspect output".to_string())?;

    let mut rc: Option<i32> = None;
    let mut err_lines = Vec::new();
    for line in meta.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rc_str) = trimmed.strip_prefix(MARKER_INSPECT_RC) {
            if let Ok(parsed) = rc_str.trim().parse::<i32>() {
                rc = Some(parsed);
            }
        } else {
            let clean = trimmed.trim();
            if !clean.is_empty() {
                err_lines.push(clean);
            }
        }
    }

    // If stdout reached the `MAX_INSPECT_OUTPUT_BYTES + 1` cap, `head -c` closed the pipe and
    // the remote command may have exited via SIGPIPE (141); return the bounded output cleanly.
    if body.len() > MAX_INSPECT_OUTPUT_BYTES {
        return Ok(body.to_string());
    }

    match rc {
        Some(0) => Ok(body.to_string()),
        Some(code) => {
            if let Some(first_err) = err_lines.first() {
                Err((*first_err).to_string())
            } else {
                Err(format!("remote inspect exited with status {code}"))
            }
        }
        None => Err("remote host did not return inspect exit status".to_string()),
    }
}

fn split_trailing_meta<'a>(s: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let lf_pat = format!("\n{marker}");
    let crlf_pat = format!("\r\n{marker}");
    let crlf_pos = s.rfind(&crlf_pat);
    let lf_pos = s.rfind(&lf_pat);
    let (body, rest) = match (crlf_pos, lf_pos) {
        (Some(c), Some(l)) if c + 1 >= l => (&s[..c], &s[c + crlf_pat.len()..]),
        (Some(c), None) => (&s[..c], &s[c + crlf_pat.len()..]),
        (_, Some(l)) => (&s[..l], &s[l + lf_pat.len()..]),
        (None, None) => return None,
    };
    let meta = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    Some((body, meta))
}

/// Truncates `input` safely on a UTF-8 character boundary to at most `max_bytes`.
/// Returns `(bounded_string, was_truncated)`.
pub fn bound_utf8_bytes(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (input[..end].to_string(), true)
}

/// Parses, pretty-prints, extracts summary metadata from, and strictly bounds inspect JSON.
pub fn parse_inspect_output(
    raw: &str,
    max_bytes: usize,
    already_truncated: bool,
) -> InspectDocument {
    let raw_byte_len = raw.len();
    let (bounded_raw, raw_truncated) = bound_utf8_bytes(raw.trim(), max_bytes);
    let mut truncated = already_truncated || raw_truncated;

    let (pretty_json, summary) = if let Ok(val) = serde_json::from_str::<Value>(&bounded_raw) {
        let summary = extract_summary(&val);
        let formatted = serde_json::to_string_pretty(&val).unwrap_or_else(|_| bounded_raw.clone());
        let (bounded_pretty, pretty_truncated) = bound_utf8_bytes(&formatted, max_bytes);
        truncated = truncated || pretty_truncated;
        (bounded_pretty, summary)
    } else {
        (bounded_raw, InspectSummary::default())
    };

    let lines: Vec<String> = pretty_json.lines().map(ToString::to_string).collect();
    InspectDocument {
        pretty_json,
        lines,
        summary,
        truncated,
        raw_byte_len,
    }
}

fn extract_summary(val: &Value) -> InspectSummary {
    // OCI `docker/podman/nerdctl inspect` usually returns a 1-element JSON array.
    let root = match val {
        Value::Array(arr) => arr.first().unwrap_or(val),
        other => other,
    };
    let Some(obj) = root.as_object() else {
        return InspectSummary::default();
    };

    // Kubernetes Pod JSON detection (`kind == "Pod"` or `metadata` + `spec`/`status`).
    if obj.get("kind").and_then(Value::as_str) == Some("Pod")
        || (obj.contains_key("metadata") && obj.contains_key("spec"))
    {
        return extract_kube_pod_summary(obj);
    }

    extract_oci_summary(obj)
}

fn extract_oci_summary(obj: &serde_json::Map<String, Value>) -> InspectSummary {
    let config = obj.get("Config").and_then(Value::as_object);
    let state = obj.get("State").and_then(Value::as_object);
    let net = obj.get("NetworkSettings").and_then(Value::as_object);

    let image = config
        .and_then(|c| c.get("Image"))
        .and_then(Value::as_str)
        .or_else(|| obj.get("ImageName").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let status = state
        .and_then(|s| s.get("Status"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let created = obj
        .get("Created")
        .and_then(Value::as_str)
        .map(trim_iso_timestamp)
        .filter(|s| !s.is_empty());

    let ip_address = net.and_then(|n| {
        n.get("IPAddress")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                n.get("Networks")
                    .and_then(Value::as_object)
                    .and_then(|nets| {
                        nets.values().find_map(|entry| {
                            entry
                                .get("IPAddress")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                        })
                    })
            })
    });

    let restart_count = obj.get("RestartCount").and_then(Value::as_u64);
    let env_count = config
        .and_then(|c| c.get("Env"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mount_count = obj
        .get("Mounts")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    InspectSummary {
        image,
        status,
        created,
        ip_address,
        restart_count,
        env_count,
        mount_count,
    }
}

fn extract_kube_pod_summary(obj: &serde_json::Map<String, Value>) -> InspectSummary {
    let meta = obj.get("metadata").and_then(Value::as_object);
    let spec = obj.get("spec").and_then(Value::as_object);
    let status_obj = obj.get("status").and_then(Value::as_object);

    let containers = spec
        .and_then(|s| s.get("containers"))
        .and_then(Value::as_array);
    let image = containers
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("image"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let env_count = containers.map_or(0, |arr| {
        arr.iter()
            .map(|c| c.get("env").and_then(Value::as_array).map_or(0, Vec::len))
            .sum()
    });
    let mount_count = containers.map_or(0, |arr| {
        arr.iter()
            .map(|c| {
                c.get("volumeMounts")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len)
            })
            .sum()
    });

    let status = status_obj
        .and_then(|s| s.get("phase"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let ip_address = status_obj
        .and_then(|s| s.get("podIP"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);

    let created = meta
        .and_then(|m| m.get("creationTimestamp"))
        .and_then(Value::as_str)
        .map(trim_iso_timestamp)
        .filter(|s| !s.is_empty());

    let restart_count = status_obj
        .and_then(|s| s.get("containerStatuses"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("restartCount").and_then(Value::as_u64))
                .sum()
        });

    InspectSummary {
        image,
        status,
        created,
        ip_address,
        restart_count,
        env_count,
        mount_count,
    }
}

fn trim_iso_timestamp(ts: &str) -> String {
    let trimmed = ts.trim();
    if let Some((date_time, _frac)) = trimmed.split_once('.') {
        format!("{}Z", date_time.replace('T', " "))
    } else {
        trimmed.replace('T', " ")
    }
}

/// Filters `lines` by case-insensitive substring query, returning `(1_based_line_no, line)`.
pub fn filter_inspect_lines<'a>(lines: &'a [String], query: &str) -> Vec<(usize, &'a str)> {
    let q = query.trim().to_ascii_lowercase();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| q.is_empty() || line.to_ascii_lowercase().contains(&q))
        .map(|(idx, line)| (idx + 1, line.as_str()))
        .collect()
}

/// Fetches inspect metadata locally or over SSH with bounded timeouts and strict 2 MiB output cap.
pub async fn fetch_inspect(
    target: &ManagedTarget,
    source: &DiscoverySource,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> Result<InspectDocument, String> {
    match source {
        DiscoverySource::Local => fetch_inspect_local(target, config).await,
        DiscoverySource::Remote(remote) => {
            fetch_inspect_remote(remote.session_id, target, config, remote_runner).await
        }
    }
}

async fn fetch_inspect_local(
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
) -> Result<InspectDocument, String> {
    crate::cli_env::ensure_local_env_hydrated().await;
    let spec = build_inspect_command(target, config)?;
    let resolved = detect_binary_on_path(&spec.program)
        .ok_or_else(|| localize_fmt(ContainersKey::err_binary_missing(spec.program.as_str())))?;
    run_inspect_command(&spec, &resolved, INSPECT_TIMEOUT).await
}

struct BoundedPipeOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
}

async fn read_stdout_bounded(
    pipe: Option<tokio::process::ChildStdout>,
    max_bytes: usize,
) -> Result<(Vec<u8>, bool), String> {
    let Some(out) = pipe else {
        return Ok((Vec::new(), false));
    };
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    let mut reader = out.take(limit);
    reader
        .read_to_end(&mut buf)
        .await
        .map_err(|err| format!("failed reading inspect stdout: {err}"))?;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    Ok((buf, truncated))
}

async fn read_stderr_bounded(
    pipe: Option<tokio::process::ChildStderr>,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let Some(mut err) = pipe else {
        return Ok(Vec::new());
    };
    let mut kept = Vec::new();
    let mut scratch = [0u8; 4096];
    loop {
        let n = err
            .read(&mut scratch)
            .await
            .map_err(|e| format!("failed reading inspect stderr: {e}"))?;
        if n == 0 {
            break;
        }
        if kept.len() < max_bytes {
            let take = (max_bytes - kept.len()).min(n);
            kept.extend_from_slice(&scratch[..take]);
        }
    }
    Ok(kept)
}

async fn read_bounded_pipes(
    stdout_pipe: Option<tokio::process::ChildStdout>,
    stderr_pipe: Option<tokio::process::ChildStderr>,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
) -> Result<BoundedPipeOutput, String> {
    let out_fut = read_stdout_bounded(stdout_pipe, max_stdout_bytes);
    let err_fut = read_stderr_bounded(stderr_pipe, max_stderr_bytes);
    tokio::pin!(out_fut);
    tokio::pin!(err_fut);

    tokio::select! {
        out_res = &mut out_fut => {
            let (stdout, stdout_truncated) = out_res?;
            if stdout_truncated {
                // Immediately stop reading and drop both pipes so the caller can kill & reap the
                // child without deadlocking on a full pipe until `INSPECT_TIMEOUT`.
                return Ok(BoundedPipeOutput {
                    stdout,
                    stderr: Vec::new(),
                    stdout_truncated: true,
                });
            }
            let stderr = err_fut.await?;
            Ok(BoundedPipeOutput {
                stdout,
                stderr,
                stdout_truncated: false,
            })
        }
        err_res = &mut err_fut => {
            let stderr = err_res?;
            let (stdout, stdout_truncated) = out_fut.await?;
            Ok(BoundedPipeOutput {
                stdout,
                stderr,
                stdout_truncated,
            })
        }
    }
}

async fn kill_and_reap_inspect_child(child: &mut tokio::process::Child, program: &str) {
    if let Err(err) = child.kill().await {
        tracing::debug!(
            program,
            error = %err,
            "inspect child.kill() returned error (process may have already exited)"
        );
    }
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            tracing::warn!(program, error = %err, "failed to reap inspect child process");
        }
        Err(_) => {
            tracing::warn!(program, "timed out waiting to reap inspect child process");
        }
    }
}

async fn run_inspect_command(
    spec: &ContainerCommandSpec,
    resolved: &std::path::Path,
    timeout: Duration,
) -> Result<InspectDocument, String> {
    let mut cmd = tokio::process::Command::new(resolved);
    crate::cli_env::apply_command_env(&mut cmd);
    cmd.args(&spec.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to spawn '{}': {err}", spec.program))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let outcome = tokio::time::timeout(timeout, async {
        let pipes = read_bounded_pipes(
            stdout_pipe,
            stderr_pipe,
            MAX_INSPECT_OUTPUT_BYTES,
            MAX_INSPECT_STDERR_BYTES,
        )
        .await?;
        if pipes.stdout_truncated {
            return Ok::<_, String>((pipes, None));
        }
        let status = child
            .wait()
            .await
            .map_err(|err| format!("failed waiting on inspect: {err}"))?;
        Ok((pipes, Some(status)))
    })
    .await;

    let (pipes, status_opt) = match outcome {
        Err(_) => {
            kill_and_reap_inspect_child(&mut child, &spec.program).await;
            return Err(localize_fmt(ContainersKey::err_command_timeout(
                spec.display_command.as_str(),
                timeout.as_secs(),
            )));
        }
        Ok(Err(err)) => {
            kill_and_reap_inspect_child(&mut child, &spec.program).await;
            return Err(err);
        }
        Ok(Ok(pair)) => pair,
    };

    if pipes.stdout_truncated {
        kill_and_reap_inspect_child(&mut child, &spec.program).await;
    } else if let Some(status) = status_opt
        && !status.success()
    {
        let stderr = String::from_utf8_lossy(&pipes.stderr);
        let detail = stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        return Err(if detail.is_empty() {
            format!("inspect exited with status {status}")
        } else {
            detail.to_string()
        });
    }

    let text = String::from_utf8_lossy(&pipes.stdout);
    Ok(parse_inspect_output(
        &text,
        MAX_INSPECT_OUTPUT_BYTES,
        pipes.stdout_truncated,
    ))
}

async fn fetch_inspect_remote(
    session_id: pawsh_core::SessionId,
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> Result<InspectDocument, String> {
    let runner =
        remote_runner.ok_or_else(|| localize(ContainersKey::ErrRemoteRunnerUnavailable))?;
    if !runner.supports_session(session_id) {
        return Err(localize(ContainersKey::ErrRemoteSessionDisconnected));
    }
    let cmd = build_remote_inspect_command(target, config)?;
    let raw = runner
        .exec(session_id, &cmd, INSPECT_TIMEOUT)
        .await
        .map_err(|err| err.to_string())?;
    let body = parse_remote_inspect_output(&raw)?;
    let truncated = body.len() > MAX_INSPECT_OUTPUT_BYTES;
    Ok(parse_inspect_output(
        &body,
        MAX_INSPECT_OUTPUT_BYTES,
        truncated,
    ))
}

/// Renders the searchable, bounded Inspect JSON modal.
pub fn render_inspect_modal(
    state: &InspectModalState,
    search: &TextEditState,
    search_focused: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();
    let muted_ink = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let title = view.fmt(ContainersKey::inspect_modal_title(
        state.target.display_name(),
    ));
    let scope_sub = match &state.source {
        DiscoverySource::Local => format!(
            "{} · {}",
            state.target.runtime_label(),
            view.msg(ContainersKey::SidebarSourceLocal)
        ),
        DiscoverySource::Remote(r) => format!("{} · {}", state.target.runtime_label(), r.label),
    };

    let dismiss_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let copy_sink = Rc::clone(sink);
    let refresh_sink = Rc::clone(sink);

    let has_doc = state.document.is_some();

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(dm.input_gap))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "containers-inspect-refresh",
                        view.msg(ContainersKey::SettingsRefreshNow),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .disabled(state.loading)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        refresh_sink(ACTIONS.message(ContainersUiMsg::RefreshInspect), w, cx);
                    }),
                )
                .child(
                    Button::new(
                        "containers-inspect-copy",
                        view.msg(ContainersKey::ActionCopyJson),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::Copy)
                    .disabled(!has_doc)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        copy_sink(ACTIONS.message(ContainersUiMsg::CopyInspectJson), w, cx);
                    }),
                ),
        )
        .child(
            Button::new(
                "containers-inspect-close",
                view.msg(CoreKey::CommonClose),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(move |w, cx| {
                close_sink(ACTIONS.message(ContainersUiMsg::CloseInspect), w, cx);
            }),
        );

    let mut modal = Modal::new(OVERLAY_INSPECT, ct)
        .width(720.0)
        .max_height(640.0)
        .scrollable(true)
        .icon(IconName::Info)
        .title(title.clone())
        .subtitle(scope_sub)
        .a11y_label(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(ACTIONS.message(ContainersUiMsg::CloseInspect), w, cx);
        })
        .footer(footer);

    if state.loading && state.document.is_none() {
        return modal
            .child(
                div()
                    .py(ui_rem(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(ui_rem(12.0))
                    .text_color(muted_ink)
                    .child(view.msg(ContainersKey::InspectLoading)),
            )
            .into_any_element();
    }

    if let Some(err) = state.error.as_deref() {
        modal = modal.child(
            Banner::new("containers-inspect-error", err.to_string(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    if let Some(doc) = state.document.as_ref() {
        if doc.truncated {
            let mb = MAX_INSPECT_OUTPUT_BYTES / (1024 * 1024);
            modal = modal.child(
                Banner::new(
                    "containers-inspect-truncated",
                    view.fmt(ContainersKey::inspect_truncated_banner(mb)),
                    ct,
                )
                .tone(Tone::Warning)
                .icon(IconName::AlertTriangle)
                .motion(motion),
            );
        }

        // Metadata summary header card
        modal = modal.child(render_summary_header(&doc.summary, view, muted_ink));

        // Search bar + line match counter
        let filtered = filter_inspect_lines(&doc.lines, search.text());
        let focus_sink = Rc::clone(sink);
        let sel_sink = Rc::clone(sink);
        let clear_sink = Rc::clone(sink);

        let search_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(8.0))
            .child(
                div().flex_1().min_w(ui_rem(0.0)).child(
                    SearchInput::new(
                        "containers-inspect-search",
                        search.text().to_string(),
                        IconName::Search,
                        ct,
                    )
                    .selection(search.selection_anchor(), search.cursor())
                    .placeholder(view.msg(ContainersKey::InspectSearchPlaceholder))
                    .clear_icon(IconName::Close)
                    .clear_tooltip(view.msg(CoreKey::CommonClear))
                    .focused(search_focused)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(move |w, cx| {
                        focus_sink(
                            ACTIONS.message(ContainersUiMsg::FocusInspectSearch(true)),
                            w,
                            cx,
                        );
                    })
                    .on_selection_change(move |anchor, cursor, w, cx| {
                        sel_sink(
                            ACTIONS.message(ContainersUiMsg::SetInspectSearchSelection {
                                anchor,
                                cursor,
                            }),
                            w,
                            cx,
                        );
                    })
                    .on_clear(move |w, cx| {
                        cx.stop_propagation();
                        clear_sink(ACTIONS.message(ContainersUiMsg::ClearInspectSearch), w, cx);
                    }),
                ),
            )
            .child(
                Badge::new(
                    view.fmt(ContainersKey::inspect_lines_count(
                        filtered.len(),
                        doc.lines.len(),
                    )),
                    ct,
                )
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
            );
        modal = modal.child(search_row);

        // Scrollable monospace JSON viewport
        let mono_family = SharedString::new_static(if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(target_os = "windows") {
            "Consolas"
        } else {
            "monospace"
        });

        if filtered.is_empty() {
            let code_body = div()
                .id("containers-inspect-json-scroll")
                .w_full()
                .p(ui_rem(dm.card_pad))
                .rounded(ui_rem(ct.radius_sm))
                .bg(view.theme.control_bg)
                .border_1()
                .border_color(ct.border_subtle)
                .font_family(mono_family)
                .child(
                    div()
                        .py(ui_rem(16.0))
                        .text_size(ui_rem(11.5))
                        .text_color(muted_ink)
                        .child(view.msg(ContainersKey::InspectNoMatches)),
                );
            modal = modal.child(code_body);
        } else {
            let shown = filtered.len().min(MAX_RENDERED_LINES);
            let truncated = filtered.len() > shown;
            let lines_rc: Rc<[(usize, SharedString)]> = filtered
                .iter()
                .take(shown)
                .map(|&(line_no, text)| (line_no, SharedString::from(text.to_string())))
                .collect::<Vec<_>>()
                .into();
            let capped_msg = truncated
                .then(|| view.fmt(ContainersKey::inspect_render_capped(shown, filtered.len())));
            let total_rows = shown + usize::from(truncated);
            let text_fg = ct.text;

            let code_body = VirtualList::uniform_item(
                "containers-inspect-json-scroll",
                total_rows,
                ui_rem(16.0),
                move |idx, _, _| {
                    if let Some((line_no, text)) = lines_rc.get(idx) {
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(10.0))
                            .font_family(mono_family.clone())
                            .text_size(ui_rem(11.0))
                            .child(
                                div()
                                    .w(ui_rem(36.0))
                                    .flex_shrink_0()
                                    .text_color(muted_ink)
                                    .child(format!("{line_no:>4}")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .text_color(text_fg)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(text.clone()),
                            )
                            .into_any_element()
                    } else if let Some(ref msg) = capped_msg {
                        div()
                            .w_full()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_size(ui_rem(11.0))
                            .text_color(muted_ink)
                            .child(msg.clone())
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }
                },
            )
            .row_gap(ui_rem(1.5))
            .sizing_behavior(ListSizingBehavior::Infer)
            .motion(motion)
            .w_full()
            .min_h(ui_rem(0.0))
            .max_h(ui_rem(360.0))
            .p(ui_rem(dm.card_pad))
            .rounded(ui_rem(ct.radius_sm))
            .bg(view.theme.control_bg)
            .border_1()
            .border_color(ct.border_subtle);
            modal = modal.child(code_body);
        }
    }

    modal.into_any_element()
}

fn render_summary_header(
    summary: &InspectSummary,
    view: &WorkspaceRenderView<'_>,
    muted_ink: gpui_kit::Hsla,
) -> AnyElement {
    let ct = &view.theme.components;
    let dm = view.density();
    let motion = view.effective_motion();

    let mut chips = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(10.0));

    if let Some(ref img) = summary.image {
        chips = chips.child(meta_pill(
            &view.msg(ContainersKey::InspectMetaImage),
            img.clone(),
            muted_ink,
            ct.text,
        ));
    }
    if let Some(ref st) = summary.status {
        chips = chips.child(meta_pill(
            &view.msg(ContainersKey::InspectMetaStatus),
            st.clone(),
            muted_ink,
            ct.text,
        ));
    }
    if let Some(ref ip) = summary.ip_address {
        chips = chips.child(meta_pill(
            &view.msg(ContainersKey::InspectMetaIp),
            ip.clone(),
            muted_ink,
            ct.text,
        ));
    }
    if let Some(ref created) = summary.created {
        chips = chips.child(meta_pill(
            &view.msg(ContainersKey::InspectMetaCreated),
            created.clone(),
            muted_ink,
            ct.text,
        ));
    }
    if let Some(restarts) = summary.restart_count {
        chips = chips.child(meta_pill(
            &view.msg(ContainersKey::InspectMetaRestarts),
            restarts.to_string(),
            muted_ink,
            ct.text,
        ));
    }
    if summary.env_count > 0 || summary.mount_count > 0 {
        chips = chips.child(
            Badge::new(
                view.fmt(ContainersKey::inspect_meta_env_mounts(
                    summary.env_count,
                    summary.mount_count,
                )),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        );
    }

    Card::new(ct)
        .padding(dm.card_pad)
        .motion(motion)
        .child(chips)
        .into_any_element()
}

fn meta_pill(
    label: &str,
    value: String,
    muted_ink: gpui_kit::Hsla,
    text_ink: gpui_kit::Hsla,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_ink)
                .child(format!("{label}:")),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_ink)
                .child(value),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContainerRuntime, ContainerState};

    #[test]
    fn builds_local_and_remote_inspect_commands_and_rejects_injection() {
        let cfg = ContainersPluginConfig::default();
        let oci = ManagedTarget::Oci {
            runtime: ContainerRuntime::Nerdctl,
            id: "a1b2c3d4".to_string(),
            name: "web".to_string(),
            state: ContainerState::Running,
        };
        let cmd = build_inspect_command(&oci, &cfg).unwrap();
        assert_eq!(cmd.program, "nerdctl");
        assert_eq!(cmd.args, vec!["inspect", "a1b2c3d4"]);

        let pod = ManagedTarget::KubePod {
            context: Some("prod".to_string()),
            namespace: "core".to_string(),
            pod: "api-0".to_string(),
        };
        let k8s_cmd = build_inspect_command(&pod, &cfg).unwrap();
        assert_eq!(k8s_cmd.program, "kubectl");
        assert_eq!(
            k8s_cmd.args,
            vec![
                "--context",
                "prod",
                "-n",
                "core",
                "get",
                "pod",
                "api-0",
                "-o",
                "json"
            ]
        );

        let remote_cmd = build_remote_inspect_command(&pod, &cfg).unwrap();
        assert!(remote_cmd.starts_with("sh -c 'PATH="));
        assert!(!remote_cmd.contains('\n'));
        assert!(remote_cmd.ends_with(" _ kubectl --context prod -n core get pod api-0 -o json"));

        let bad = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "web;whoami".to_string(),
            name: "web".to_string(),
            state: ContainerState::Running,
        };
        let _ = build_inspect_command(&bad, &cfg).unwrap_err();
    }

    #[test]
    fn formats_oci_and_kube_inspect_json_extracts_summary_truncates_and_filters() {
        let oci_json = r#"[{
            "Id": "abc123",
            "Created": "2026-04-12T10:15:30.123456Z",
            "RestartCount": 2,
            "State": {"Status": "running"},
            "Config": {"Image": "nginx:1.27", "Env": ["A=1", "B=2"]},
            "Mounts": [{"Source": "/data", "Destination": "/var/data"}],
            "NetworkSettings": {"Networks": {"bridge": {"IPAddress": "172.17.0.2"}}}
        }]"#;
        let doc = parse_inspect_output(oci_json, MAX_INSPECT_OUTPUT_BYTES, false);
        assert!(!doc.truncated);
        assert_eq!(doc.summary.image.as_deref(), Some("nginx:1.27"));
        assert_eq!(doc.summary.status.as_deref(), Some("running"));
        assert_eq!(doc.summary.ip_address.as_deref(), Some("172.17.0.2"));
        assert_eq!(doc.summary.restart_count, Some(2));
        assert_eq!(doc.summary.env_count, 2);
        assert_eq!(doc.summary.mount_count, 1);
        assert!(doc.lines.len() > 10);

        // Case-insensitive search filtering preserves 1-based line numbers
        let hits = filter_inspect_lines(&doc.lines, "172.17.0.2");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0 >= 1);
        assert!(hits[0].1.contains("172.17.0.2"));

        let k8s_json = r#"{
            "kind": "Pod",
            "metadata": {"name": "api-0", "namespace": "prod", "creationTimestamp": "2026-04-12T08:00:00Z"},
            "spec": {"containers": [{"name": "app", "image": "ghcr.io/org/api:2", "env": [{"name": "PORT"}], "volumeMounts": [{"name": "cfg"}]}]},
            "status": {"phase": "Running", "podIP": "10.42.0.9", "containerStatuses": [{"restartCount": 3}]}
        }"#;
        let k8s_doc = parse_inspect_output(k8s_json, MAX_INSPECT_OUTPUT_BYTES, false);
        assert_eq!(k8s_doc.summary.image.as_deref(), Some("ghcr.io/org/api:2"));
        assert_eq!(k8s_doc.summary.status.as_deref(), Some("Running"));
        assert_eq!(k8s_doc.summary.ip_address.as_deref(), Some("10.42.0.9"));
        assert_eq!(k8s_doc.summary.restart_count, Some(3));
        assert_eq!(k8s_doc.summary.env_count, 1);
        assert_eq!(k8s_doc.summary.mount_count, 1);

        // Strict byte cap truncates safely on UTF-8 boundary without panicking
        let huge = format!("{{\"note\":\"{}\"}}", "中".repeat(200));
        let capped = parse_inspect_output(&huge, 64, false);
        assert!(capped.truncated);
        assert!(capped.pretty_json.len() <= 64);
        assert!(
            capped
                .pretty_json
                .is_char_boundary(capped.pretty_json.len())
        );
    }

    #[test]
    fn remote_inspect_command_executes_once_and_parses_ok_err_and_truncated_output() {
        let cfg = ContainersPluginConfig::default();
        let oci = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "web-1".to_string(),
            name: "web-1".to_string(),
            state: ContainerState::Running,
        };
        let remote_cmd = build_remote_inspect_command(&oci, &cfg).unwrap();
        // Command must execute "$@" strictly once (never twice on failure) and cap stdout bytes.
        assert_eq!(remote_cmd.matches("\"$@\"").count(), 1);
        assert!(remote_cmd.contains(&format!("head -c {MAX_INSPECT_READ_LIMIT}")));

        let ok_raw = format!(
            "{MARKER_INSPECT_BEGIN}\n[{{\"Id\":\"abc\"}}]\n{MARKER_INSPECT_META}\n{MARKER_INSPECT_RC}0\nWARNING: harmless stderr\n"
        );
        assert_eq!(
            parse_remote_inspect_output(&ok_raw).unwrap(),
            "[{\"Id\":\"abc\"}]"
        );

        let err_raw = format!(
            "{MARKER_INSPECT_BEGIN}\n\n{MARKER_INSPECT_META}\nError: No such object: web-1\n{MARKER_INSPECT_RC}1\n"
        );
        let err = parse_remote_inspect_output(&err_raw).unwrap_err();
        assert_eq!(err, "Error: No such object: web-1");

        // Oversized (>2 MiB) remote output with SIGPIPE (141) is accepted and marked truncated
        let big = "a".repeat(MAX_INSPECT_OUTPUT_BYTES + 1);
        let trunc_raw = format!(
            "{MARKER_INSPECT_BEGIN}\n{big}\n{MARKER_INSPECT_META}\n{MARKER_INSPECT_RC}141\n"
        );
        let parsed = parse_remote_inspect_output(&trunc_raw).unwrap();
        assert!(parsed.len() > MAX_INSPECT_OUTPUT_BYTES);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_inspect_truncates_over_2mib_fast_without_pipe_deadlock() {
        // Child ignores SIGPIPE, emits 4 MiB (>2 MiB cap), and sleeps 30s — old code deadlocked
        // until the 15s INSPECT_TIMEOUT; fixed code kills & reaps immediately on truncation.
        let spec = ContainerCommandSpec {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                "trap '' PIPE; dd if=/dev/zero bs=65536 count=64 2>/dev/null | tr '\\0' 'x'; sleep 30"
                    .to_string(),
            ],
            display_command: "sh huge-inspect".to_string(),
        };
        let started = tokio::time::Instant::now();
        let doc = run_inspect_command(&spec, std::path::Path::new("/bin/sh"), INSPECT_TIMEOUT)
            .await
            .expect("truncated inspect should succeed cleanly");
        let elapsed = started.elapsed();
        assert!(doc.truncated, "expected truncated flag to be true");
        assert!(doc.pretty_json.len() <= MAX_INSPECT_OUTPUT_BYTES);
        assert!(
            elapsed < Duration::from_secs(5),
            "oversized local inspect took {elapsed:?} (should truncate immediately without waiting for timeout)"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remote_inspect_shell_runs_failing_command_strictly_once() {
        // Execute the exact POSIX script structure produced by `build_remote_inspect_command`
        // with a command that prints a line to stderr and exits 7, proving single execution.
        let script = format!(
            "exec 3>&1; printf \"{MARKER_INSPECT_BEGIN}\\n\"; \
meta=$( {{ {{ {{ \"$@\" 2>&4 3>&-; printf \"\\n{MARKER_INSPECT_RC}%d\\n\" \"$?\" >&5; }} | head -c {MAX_INSPECT_READ_LIMIT} >&3; }} 4>&1 | head -c {MAX_INSPECT_STDERR_BYTES}; }} 5>&1 ); \
printf \"\\n{MARKER_INSPECT_META}\\n%s\\n\" \"$meta\""
        );
        let output = tokio::process::Command::new("/bin/sh")
            .args([
                "-c",
                &script,
                "_",
                "/bin/sh",
                "-c",
                "echo 'single-exec-fail' >&2; exit 7",
            ])
            .output()
            .await
            .expect("run POSIX remote inspect probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.matches("single-exec-fail").count(), 1);
        let err = parse_remote_inspect_output(&stdout).unwrap_err();
        assert_eq!(err, "single-exec-fail");
    }
}
