//! Live resource statistics modal (`docker`/`podman`/`nerdctl stats --no-stream` and
//! `kubectl top pod --no-headers`) with strict on-demand polling ONLY while the stats dialog
//! is open — ZERO idle background polling when closed or deactivated.

use crate::OVERLAY_STATS;
use crate::actions::ManagedTarget;
use crate::argv::{
    ContainerCommandSpec, remote_binary_name, shell_quote_posix, validate_identifier,
};
use crate::discovery::detect_binary_on_path;
use crate::i18n::{ContainersKey, localize, localize_fmt};
use crate::inspect::bound_utf8_bytes;
use crate::model::{ContainersPluginConfig, DiscoverySource};
use crate::ui_plugin::{ACTIONS, ContainersUiMsg};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div};
use pawsh_core::CoreKey;
use pawsh_plugin_api::RemoteCommandRunner;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, ControlSize, Modal, ProgressBar,
    StatusDot, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use serde_json::Value;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt as _;

/// Strict output cap (256 KiB) for single-sample stats commands so runaway output cannot OOM.
pub const MAX_STATS_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_STATS_READ_LIMIT: u64 = (MAX_STATS_OUTPUT_BYTES as u64) + 1;
const MAX_STATS_STDERR_BYTES: usize = 16 * 1024;

/// Bounded per-sample CLI timeout for stats fetches.
pub const STATS_TIMEOUT: Duration = Duration::from_secs(10);

/// Polling cadence while the Stats modal is visibly open.
pub const STATS_POLL_INTERVAL: Duration = Duration::from_secs(2);

const MARKER_STATS_BEGIN: &str = "===PAWSH_CTR_STATS_BEGIN===";
const MARKER_STATS_META: &str = "===PAWSH_CTR_STATS_META===";
const MARKER_STATS_RC: &str = "===PAWSH_CTR_STATS_RC===";

/// Parsed single-point container or Kubernetes pod metrics sample.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerStatsSample {
    pub cpu_percent: Option<f32>,
    pub cpu_display: String,
    pub mem_usage: String,
    pub mem_limit: Option<String>,
    pub mem_percent: Option<f32>,
    pub net_io: Option<String>,
    pub block_io: Option<String>,
    pub pids: Option<String>,
    pub sampled_epoch_secs: u64,
}

/// Polling lifecycle directive for the live stats loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsPollDirective {
    Poll(Duration),
    Stop,
}

/// Foreground/shared state for the live Stats modal.
#[derive(Clone, Debug)]
pub struct StatsModalState {
    pub session_id: u64,
    pub target: ManagedTarget,
    pub source: DiscoverySource,
    pub loading: bool,
    pub sample: Option<ContainerStatsSample>,
    pub error: Option<String>,
    /// Atomic cancellation flag flipped immediately on modal close or plugin deactivation.
    pub cancel: Arc<AtomicBool>,
    /// Event-driven cancellation notifier waking any in-flight stats fetch immediately.
    pub cancel_notify: Arc<tokio::sync::Notify>,
}

impl StatsModalState {
    pub fn open(session_id: u64, target: ManagedTarget, source: DiscoverySource) -> Self {
        Self {
            session_id,
            target,
            source,
            loading: true,
            sample: None,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    /// Marks this stats session as cancelled so any in-flight poll or fetch stops immediately.
    pub fn cancel_polling(&self) {
        self.cancel.store(true, Ordering::Release);
        self.cancel_notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

/// Computes whether a stats polling loop for `session_id` should continue or stop immediately.
pub fn next_stats_poll_directive(
    plugin_active: bool,
    stats_modal: Option<&StatsModalState>,
    session_id: u64,
) -> StatsPollDirective {
    if !plugin_active {
        return StatsPollDirective::Stop;
    }
    let Some(modal) = stats_modal else {
        return StatsPollDirective::Stop;
    };
    if modal.session_id != session_id || modal.is_cancelled() {
        return StatsPollDirective::Stop;
    }
    StatsPollDirective::Poll(STATS_POLL_INTERVAL)
}

/// Builds a validated direct-argv stats command for `target`.
pub fn build_stats_command(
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
            let args = vec![
                "stats".to_string(),
                "--no-stream".to_string(),
                "--format".to_string(),
                "{{json .}}".to_string(),
                valid_id,
            ];
            let display_command = format!(
                "{program} stats --no-stream --format '{{{{json .}}}}' {}",
                args[4]
            );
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
            args.push("top".to_string());
            args.push("pod".to_string());
            args.push(valid_pod);
            args.push("--no-headers".to_string());
            let display_command = format!("{program} {}", args.join(" "));
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
    }
}

/// Builds a validated, single-line POSIX remote shell stats command for SSH `exec`.
///
/// Executes `"$@"` strictly **once**, caps transmitted stdout to [`MAX_STATS_OUTPUT_BYTES`] + 1
/// bytes (and stderr to 16 KiB), keeps stderr separate from stdout, and preserves exit status.
pub fn build_remote_stats_command(
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
) -> Result<String, String> {
    let mut remote_cfg = config.clone();
    remote_cfg.docker_binary = remote_binary_name(&config.docker_binary, "docker");
    remote_cfg.podman_binary = remote_binary_name(&config.podman_binary, "podman");
    remote_cfg.nerdctl_binary = remote_binary_name(&config.nerdctl_binary, "nerdctl");
    remote_cfg.kubectl_binary = remote_binary_name(&config.kubectl_binary, "kubectl");

    let spec = build_stats_command(target, &remote_cfg)?;
    let mut quoted = Vec::with_capacity(spec.args.len() + 1);
    quoted.push(shell_quote_posix(&spec.program));
    for arg in &spec.args {
        quoted.push(shell_quote_posix(arg));
    }

    Ok(format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
exec 3>&1; \
printf \"{MARKER_STATS_BEGIN}\\n\"; \
meta=$( {{ {{ {{ \"$@\" 2>&4 3>&-; printf \"\\n{MARKER_STATS_RC}%d\\n\" \"$?\" >&5; }} | head -c {MAX_STATS_READ_LIMIT} >&3; }} 4>&1 | head -c {MAX_STATS_STDERR_BYTES}; }} 5>&1 ); \
printf \"\\n{MARKER_STATS_META}\\n%s\\n\" \"$meta\"' _ {}",
        quoted.join(" ")
    ))
}

/// Parses output emitted by [`build_remote_stats_command`].
pub fn parse_remote_stats_output(raw: &str) -> Result<String, String> {
    let begin_idx = raw
        .find(MARKER_STATS_BEGIN)
        .ok_or_else(|| "remote host did not return POSIX stats output".to_string())?;
    let after_begin_marker = &raw[begin_idx + MARKER_STATS_BEGIN.len()..];
    let after_begin = after_begin_marker
        .strip_prefix("\r\n")
        .or_else(|| after_begin_marker.strip_prefix('\n'))
        .ok_or_else(|| "remote host did not return POSIX stats output".to_string())?;

    let (body, meta) = split_trailing_meta(after_begin, MARKER_STATS_META)
        .ok_or_else(|| "remote host did not return POSIX stats output".to_string())?;

    let mut rc: Option<i32> = None;
    let mut err_lines = Vec::new();
    for line in meta.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rc_str) = trimmed.strip_prefix(MARKER_STATS_RC) {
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

    if body.len() > MAX_STATS_OUTPUT_BYTES {
        let (bounded, _) = bound_utf8_bytes(body, MAX_STATS_OUTPUT_BYTES);
        return Ok(bounded);
    }

    match rc {
        Some(0) => Ok(body.to_string()),
        Some(code) => {
            if let Some(first_err) = err_lines.first() {
                Err((*first_err).to_string())
            } else {
                Err(format!("remote stats exited with status {code}"))
            }
        }
        None => Err("remote host did not return stats exit status".to_string()),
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

/// Parses JSON emitted by `docker/podman/nerdctl stats --no-stream --format '{{json .}}'`
/// (handling both Docker/nerdctl PascalCase keys and Podman JSON object/array formats).
pub fn parse_oci_stats_json(raw: &str) -> Result<ContainerStatsSample, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty stats output".to_string());
    }
    let val: Value = if trimmed.starts_with('[') {
        let arr: Value = serde_json::from_str(trimmed)
            .map_err(|err| format!("failed to parse stats JSON array: {err}"))?;
        arr.as_array()
            .and_then(|a| a.first())
            .cloned()
            .ok_or_else(|| "stats JSON array was empty".to_string())?
    } else {
        let first_line = trimmed
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .ok_or_else(|| "empty stats output".to_string())?;
        serde_json::from_str(first_line)
            .map_err(|err| format!("failed to parse stats JSON: {err}"))?
    };

    let obj = val
        .as_object()
        .ok_or_else(|| "unexpected non-object stats JSON".to_string())?;

    let cpu_raw = get_field_str(obj, &["CPUPerc", "cpu_percent", "CPU", "cpu"])
        .unwrap_or_else(|| "0.00%".to_string());
    let cpu_percent = parse_percent(&cpu_raw);

    let mem_usage_raw =
        get_field_str(obj, &["MemUsage", "mem_usage", "Mem"]).unwrap_or_else(|| "--".to_string());
    let (mem_usage, mem_limit) = split_mem_usage(&mem_usage_raw);

    let mem_perc_raw = get_field_str(obj, &["MemPerc", "mem_perc", "mem_percent"]);
    let mem_percent = mem_perc_raw.as_deref().and_then(parse_percent);

    let net_io = get_field_str(obj, &["NetIO", "net_io"]);
    let block_io = get_field_str(obj, &["BlockIO", "block_io"]);
    let pids = get_field_str(obj, &["PIDs", "pids"]);

    Ok(ContainerStatsSample {
        cpu_percent,
        cpu_display: cpu_raw,
        mem_usage,
        mem_limit,
        mem_percent,
        net_io,
        block_io,
        pids,
        sampled_epoch_secs: now_epoch_secs(),
    })
}

/// Parses output from `kubectl top pod <name> --no-headers` (e.g. `api-0   25m   128Mi`).
pub fn parse_kubectl_top_pod(raw: &str) -> Result<ContainerStatsSample, String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        if cols[0].eq_ignore_ascii_case("NAME") && cols[1].to_ascii_uppercase().starts_with("CPU") {
            continue;
        }
        // Standard format: `<pod> <cpu> <memory>` (or `<namespace> <pod> <cpu> <memory>` if 4 cols)
        let (cpu_str, mem_str) = if cols.len() >= 4 {
            (cols[2], cols[3])
        } else {
            (cols[1], cols[2])
        };
        return Ok(ContainerStatsSample {
            cpu_percent: None,
            cpu_display: cpu_str.to_string(),
            mem_usage: mem_str.to_string(),
            mem_limit: None,
            mem_percent: None,
            net_io: None,
            block_io: None,
            pids: None,
            sampled_epoch_secs: now_epoch_secs(),
        });
    }
    Err("no pod metrics returned by kubectl top pod".to_string())
}

fn get_field_str(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for &key in keys {
        if let Some(val) = obj.get(key) {
            match val {
                Value::String(s) => {
                    let t = s.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
                Value::Number(n) => return Some(n.to_string()),
                _ => {}
            }
        }
    }
    None
}

fn parse_percent(raw: &str) -> Option<f32> {
    let cleaned = raw.trim().trim_end_matches('%').trim();
    let val = cleaned.parse::<f32>().ok()?;
    val.is_finite().then_some(val.max(0.0))
}

fn split_mem_usage(raw: &str) -> (String, Option<String>) {
    if let Some((used, limit)) = raw.split_once('/') {
        let u = used.trim().to_string();
        let l = limit.trim();
        let limit_opt = (!l.is_empty() && l != "--").then(|| l.to_string());
        (u, limit_opt)
    } else {
        (raw.trim().to_string(), None)
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Fetches a single stats sample locally or over SSH with bounded timeouts.
pub async fn fetch_stats_once(
    target: &ManagedTarget,
    source: &DiscoverySource,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> Result<ContainerStatsSample, String> {
    let raw = match source {
        DiscoverySource::Local => fetch_stats_local_raw(target, config).await?,
        DiscoverySource::Remote(remote) => {
            fetch_stats_remote_raw(remote.session_id, target, config, remote_runner).await?
        }
    };
    if target.is_kube_pod() {
        parse_kubectl_top_pod(&raw)
    } else {
        parse_oci_stats_json(&raw)
    }
}

/// Runs [`fetch_stats_once`] and immediately aborts (killing any local child via `kill_on_drop`)
/// as soon as `cancel` / `cancel_notify` triggers.
pub async fn fetch_stats_once_cancellable(
    target: &ManagedTarget,
    source: &DiscoverySource,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
    cancel: &AtomicBool,
    cancel_notify: &tokio::sync::Notify,
) -> Option<Result<ContainerStatsSample, String>> {
    let notified = cancel_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    tokio::select! {
        biased;
        () = &mut notified => None,
        res = fetch_stats_once(target, source, config, remote_runner) => Some(res),
    }
}

async fn fetch_stats_local_raw(
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
) -> Result<String, String> {
    crate::cli_env::ensure_local_env_hydrated().await;
    let spec = build_stats_command(target, config)?;
    let resolved = detect_binary_on_path(&spec.program)
        .ok_or_else(|| localize_fmt(ContainersKey::err_binary_missing(spec.program.as_str())))?;
    run_stats_command(&spec, &resolved, STATS_TIMEOUT).await
}

struct BoundedStatsPipes {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
}

async fn read_stats_stdout_bounded(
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
        .map_err(|err| format!("failed reading stats stdout: {err}"))?;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    Ok((buf, truncated))
}

async fn read_stats_stderr_bounded(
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
            .map_err(|e| format!("failed reading stats stderr: {e}"))?;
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

async fn read_stats_pipes_bounded(
    stdout_pipe: Option<tokio::process::ChildStdout>,
    stderr_pipe: Option<tokio::process::ChildStderr>,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
) -> Result<BoundedStatsPipes, String> {
    let out_fut = read_stats_stdout_bounded(stdout_pipe, max_stdout_bytes);
    let err_fut = read_stats_stderr_bounded(stderr_pipe, max_stderr_bytes);
    tokio::pin!(out_fut);
    tokio::pin!(err_fut);

    tokio::select! {
        out_res = &mut out_fut => {
            let (stdout, stdout_truncated) = out_res?;
            if stdout_truncated {
                return Ok(BoundedStatsPipes {
                    stdout,
                    stderr: Vec::new(),
                    stdout_truncated: true,
                });
            }
            let stderr = err_fut.await?;
            Ok(BoundedStatsPipes {
                stdout,
                stderr,
                stdout_truncated: false,
            })
        }
        err_res = &mut err_fut => {
            let stderr = err_res?;
            let (stdout, stdout_truncated) = out_fut.await?;
            Ok(BoundedStatsPipes {
                stdout,
                stderr,
                stdout_truncated,
            })
        }
    }
}

async fn kill_and_reap_stats_child(child: &mut tokio::process::Child, program: &str) {
    if let Err(err) = child.kill().await {
        tracing::debug!(
            program,
            error = %err,
            "stats child.kill() returned error (process may have already exited)"
        );
    }
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            tracing::warn!(program, error = %err, "failed to reap stats child process");
        }
        Err(_) => {
            tracing::warn!(program, "timed out waiting to reap stats child process");
        }
    }
}

async fn run_stats_command(
    spec: &ContainerCommandSpec,
    resolved: &std::path::Path,
    timeout: Duration,
) -> Result<String, String> {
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
        let pipes = read_stats_pipes_bounded(
            stdout_pipe,
            stderr_pipe,
            MAX_STATS_OUTPUT_BYTES,
            MAX_STATS_STDERR_BYTES,
        )
        .await?;
        if pipes.stdout_truncated {
            return Ok::<_, String>((pipes, None));
        }
        let status = child
            .wait()
            .await
            .map_err(|err| format!("failed waiting on stats: {err}"))?;
        Ok((pipes, Some(status)))
    })
    .await;

    let (pipes, status_opt) = match outcome {
        Err(_) => {
            kill_and_reap_stats_child(&mut child, &spec.program).await;
            return Err(localize_fmt(ContainersKey::err_command_timeout(
                spec.display_command.as_str(),
                timeout.as_secs(),
            )));
        }
        Ok(Err(err)) => {
            kill_and_reap_stats_child(&mut child, &spec.program).await;
            return Err(err);
        }
        Ok(Ok(pair)) => pair,
    };

    if pipes.stdout_truncated {
        kill_and_reap_stats_child(&mut child, &spec.program).await;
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
            format!("stats exited with status {status}")
        } else {
            detail.to_string()
        });
    }

    let lossy = String::from_utf8_lossy(&pipes.stdout);
    let (bounded, _) = bound_utf8_bytes(&lossy, MAX_STATS_OUTPUT_BYTES);
    Ok(bounded)
}

async fn fetch_stats_remote_raw(
    session_id: pawsh_core::SessionId,
    target: &ManagedTarget,
    config: &ContainersPluginConfig,
    remote_runner: Option<&dyn RemoteCommandRunner>,
) -> Result<String, String> {
    let runner =
        remote_runner.ok_or_else(|| localize(ContainersKey::ErrRemoteRunnerUnavailable))?;
    if !runner.supports_session(session_id) {
        return Err(localize(ContainersKey::ErrRemoteSessionDisconnected));
    }
    let cmd = build_remote_stats_command(target, config)?;
    let raw = runner
        .exec(session_id, &cmd, STATS_TIMEOUT)
        .await
        .map_err(|err| err.to_string())?;
    parse_remote_stats_output(&raw)
}

/// Renders the live container / Kubernetes pod stats modal.
pub fn render_stats_modal(
    state: &StatsModalState,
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

    let title = view.fmt(ContainersKey::stats_modal_title(
        state.target.display_name(),
    ));
    let subtitle = match &state.source {
        DiscoverySource::Local => format!(
            "{} · {}",
            state.target.runtime_label(),
            view.msg(ContainersKey::SidebarSourceLocal)
        ),
        DiscoverySource::Remote(r) => format!("{} · {}", state.target.runtime_label(), r.label),
    };

    let dismiss_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);
    let refresh_sink = Rc::clone(sink);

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
                .child(StatusDot::from_tone(Tone::Success, ct).size(6.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .text_color(muted_ink)
                        .child(view.msg(ContainersKey::StatsPollingStoppedHint)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Button::new(
                        "containers-stats-refresh",
                        view.msg(ContainersKey::SettingsRefreshNow),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        refresh_sink(ACTIONS.message(ContainersUiMsg::RefreshStatsNow), w, cx);
                    }),
                )
                .child(
                    Button::new("containers-stats-close", view.msg(CoreKey::CommonClose), ct)
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            close_sink(ACTIONS.message(ContainersUiMsg::CloseStats), w, cx);
                        }),
                ),
        );

    let mut modal = Modal::new(OVERLAY_STATS, ct)
        .width(560.0)
        .max_height(520.0)
        .scrollable(true)
        .icon(IconName::Activity)
        .title(title.clone())
        .subtitle(subtitle)
        .a11y_label(title)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(ACTIONS.message(ContainersUiMsg::CloseStats), w, cx);
        })
        .footer(footer);

    // Live polling pill bar
    modal = modal.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                Badge::new(view.msg(ContainersKey::StatsLiveBadge), ct)
                    .tone(Tone::Success)
                    .size(ControlSize::Xs),
            )
            .child(if state.target.is_kube_pod() {
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(muted_ink)
                    .child(view.msg(ContainersKey::StatsKubeHint))
                    .into_any_element()
            } else {
                div().into_any_element()
            }),
    );

    if let Some(err) = state.error.as_deref() {
        modal = modal.child(
            Banner::new("containers-stats-error", err.to_string(), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    if state.loading && state.sample.is_none() {
        return modal
            .child(
                div()
                    .py(ui_rem(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(ui_rem(12.0))
                    .text_color(muted_ink)
                    .child(view.msg(ContainersKey::StatsLoading)),
            )
            .into_any_element();
    }

    if let Some(sample) = state.sample.as_ref() {
        let cpu_tone = meter_tone(sample.cpu_percent);
        let mem_tone = meter_tone(sample.mem_percent);

        let mut cpu_card = Card::new(ct)
            .padding(dm.card_pad)
            .gap(6.0)
            .motion(motion)
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted_ink)
                    .child(view.msg(ContainersKey::StatsCpuLabel)),
            )
            .child(
                div()
                    .text_size(ui_rem(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.text)
                    .child(sample.cpu_display.clone()),
            );
        if let Some(pct) = sample.cpu_percent {
            cpu_card = cpu_card.child(
                ProgressBar::new(
                    "containers-stats-cpu-bar",
                    (pct / 100.0).clamp(0.0, 1.0),
                    ct,
                )
                .height(6.0)
                .tone(cpu_tone)
                .animated(false)
                .motion(motion),
            );
        }

        let mem_headline = match sample.mem_limit.as_deref() {
            Some(lim) => format!("{} / {lim}", sample.mem_usage),
            None => sample.mem_usage.clone(),
        };
        let mut mem_card = Card::new(ct)
            .padding(dm.card_pad)
            .gap(6.0)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(ui_rem(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_ink)
                            .child(view.msg(ContainersKey::StatsMemoryLabel)),
                    )
                    .child(match sample.mem_percent {
                        Some(p) => Badge::new(format!("{p:.1}%"), ct)
                            .tone(mem_tone)
                            .size(ControlSize::Xs)
                            .into_any_element(),
                        None => div().into_any_element(),
                    }),
            )
            .child(
                div()
                    .text_size(ui_rem(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.text)
                    .child(mem_headline),
            );
        if let Some(pct) = sample.mem_percent {
            mem_card = mem_card.child(
                ProgressBar::new(
                    "containers-stats-mem-bar",
                    (pct / 100.0).clamp(0.0, 1.0),
                    ct,
                )
                .height(6.0)
                .tone(mem_tone)
                .animated(false)
                .motion(motion),
            );
        }

        modal = modal.child(CardRow::new().gap(8.0).child(cpu_card).child(mem_card));

        if sample.net_io.is_some() || sample.block_io.is_some() || sample.pids.is_some() {
            let mut io_row = CardRow::new().gap(8.0);
            if let Some(ref net) = sample.net_io {
                io_row = io_row.child(
                    Card::new(ct)
                        .padding(dm.card_pad)
                        .gap(4.0)
                        .motion(motion)
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_ink)
                                .child(view.msg(ContainersKey::StatsNetIoLabel)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(net.clone()),
                        ),
                );
            }
            if let Some(ref blk) = sample.block_io {
                io_row = io_row.child(
                    Card::new(ct)
                        .padding(dm.card_pad)
                        .gap(4.0)
                        .motion(motion)
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_ink)
                                .child(view.msg(ContainersKey::StatsBlockIoLabel)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(blk.clone()),
                        ),
                );
            }
            if let Some(ref pids) = sample.pids {
                io_row = io_row.child(
                    Card::new(ct)
                        .padding(dm.card_pad)
                        .gap(4.0)
                        .motion(motion)
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(muted_ink)
                                .child(view.msg(ContainersKey::StatsPidsLabel)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(pids.clone()),
                        ),
                );
            }
            modal = modal.child(io_row);
        }
    }

    modal.into_any_element()
}

fn meter_tone(pct: Option<f32>) -> Tone {
    match pct {
        Some(p) if p >= 90.0 => Tone::Danger,
        Some(p) if p >= 70.0 => Tone::Warning,
        _ => Tone::Accent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContainerRuntime, ContainerState};

    #[test]
    fn parses_docker_podman_and_nerdctl_stats_json() {
        let docker_raw = r#"{"BlockIO":"12.3MB / 4.5MB","CPUPerc":"14.25%","Container":"web-1","ID":"abc123","MemPerc":"3.12%","MemUsage":"124.5MiB / 7.76GiB","Name":"web-1","NetIO":"1.2MB / 850kB","PIDs":"18"}"#;
        let sample = parse_oci_stats_json(docker_raw).unwrap();
        assert_eq!(sample.cpu_percent, Some(14.25));
        assert_eq!(sample.cpu_display, "14.25%");
        assert_eq!(sample.mem_usage, "124.5MiB");
        assert_eq!(sample.mem_limit.as_deref(), Some("7.76GiB"));
        assert_eq!(sample.mem_percent, Some(3.12));
        assert_eq!(sample.net_io.as_deref(), Some("1.2MB / 850kB"));
        assert_eq!(sample.block_io.as_deref(), Some("12.3MB / 4.5MB"));
        assert_eq!(sample.pids.as_deref(), Some("18"));

        // Podman JSON array format with snake_case keys
        let podman_raw = r#"[{"cpu_percent":"2.50%","mem_usage":"32MiB / 4GiB","mem_perc":"0.78%","net_io":"50kB / 10kB","block_io":"0B / 0B","pids":"4"}]"#;
        let p_sample = parse_oci_stats_json(podman_raw).unwrap();
        assert_eq!(p_sample.cpu_percent, Some(2.5));
        assert_eq!(p_sample.mem_usage, "32MiB");
        assert_eq!(p_sample.mem_limit.as_deref(), Some("4GiB"));
        assert_eq!(p_sample.pids.as_deref(), Some("4"));

        let _ = parse_oci_stats_json("").unwrap_err();
        let _ = parse_oci_stats_json("[]").unwrap_err();
    }

    #[test]
    fn parses_kubectl_top_pod_output() {
        let no_headers = "api-0   25m   128Mi\n";
        let s1 = parse_kubectl_top_pod(no_headers).unwrap();
        assert_eq!(s1.cpu_display, "25m");
        assert_eq!(s1.mem_usage, "128Mi");
        assert_eq!(s1.cpu_percent, None);

        let with_headers = "NAME    CPU(cores)   MEMORY(bytes)\nworker-1   150m   512Mi\n";
        let s2 = parse_kubectl_top_pod(with_headers).unwrap();
        assert_eq!(s2.cpu_display, "150m");
        assert_eq!(s2.mem_usage, "512Mi");

        let with_ns = "payments   api-0   42m   256Mi\n";
        let s3 = parse_kubectl_top_pod(with_ns).unwrap();
        assert_eq!(s3.cpu_display, "42m");
        assert_eq!(s3.mem_usage, "256Mi");

        let _ = parse_kubectl_top_pod("").unwrap_err();
    }

    #[test]
    fn builds_stats_commands_and_enforces_zero_idle_polling_directive() {
        let cfg = ContainersPluginConfig::default();
        let oci = ManagedTarget::Oci {
            runtime: ContainerRuntime::Nerdctl,
            id: "c123".to_string(),
            name: "app".to_string(),
            state: ContainerState::Running,
        };
        let cmd = build_stats_command(&oci, &cfg).unwrap();
        assert_eq!(cmd.program, "nerdctl");
        assert_eq!(
            cmd.args,
            vec!["stats", "--no-stream", "--format", "{{json .}}", "c123"]
        );

        let pod = ManagedTarget::KubePod {
            context: Some("prod".to_string()),
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
        };
        let k8s_cmd = build_stats_command(&pod, &cfg).unwrap();
        assert_eq!(
            k8s_cmd.args,
            vec![
                "--context",
                "prod",
                "-n",
                "payments",
                "top",
                "pod",
                "api-0",
                "--no-headers"
            ]
        );

        let remote_cmd = build_remote_stats_command(&oci, &cfg).unwrap();
        assert!(remote_cmd.starts_with("sh -c 'PATH="));
        assert!(!remote_cmd.contains('\n'));
        assert!(remote_cmd.contains("'{{json .}}'"));

        // Polling directive stops when closed, mismatched session, cancelled, or deactivated
        assert_eq!(
            next_stats_poll_directive(true, None, 1),
            StatsPollDirective::Stop
        );
        let modal = StatsModalState::open(7, oci, DiscoverySource::Local);
        assert_eq!(
            next_stats_poll_directive(true, Some(&modal), 7),
            StatsPollDirective::Poll(STATS_POLL_INTERVAL)
        );
        assert_eq!(
            next_stats_poll_directive(true, Some(&modal), 8),
            StatsPollDirective::Stop
        );
        assert_eq!(
            next_stats_poll_directive(false, Some(&modal), 7),
            StatsPollDirective::Stop
        );
        modal.cancel_polling();
        assert_eq!(
            next_stats_poll_directive(true, Some(&modal), 7),
            StatsPollDirective::Stop
        );
    }

    #[test]
    fn remote_stats_command_executes_once_and_bounds_output() {
        let cfg = ContainersPluginConfig::default();
        let oci = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "c123".to_string(),
            name: "app".to_string(),
            state: ContainerState::Running,
        };
        let remote_cmd = build_remote_stats_command(&oci, &cfg).unwrap();
        assert_eq!(remote_cmd.matches("\"$@\"").count(), 1);
        assert!(remote_cmd.contains(&format!("head -c {MAX_STATS_READ_LIMIT}")));

        let ok_raw = format!(
            "{MARKER_STATS_BEGIN}\n{{\"CPUPerc\":\"1.5%\",\"MemUsage\":\"10MiB / 1GiB\"}}\n{MARKER_STATS_META}\n{MARKER_STATS_RC}0\nWARNING: stderr\n"
        );
        let parsed_ok = parse_remote_stats_output(&ok_raw).unwrap();
        assert!(parsed_ok.contains("\"CPUPerc\":\"1.5%\""));
        assert!(!parsed_ok.contains("WARNING"));

        let err_raw = format!(
            "{MARKER_STATS_BEGIN}\n\n{MARKER_STATS_META}\nError: metrics unavailable\n{MARKER_STATS_RC}1\n"
        );
        assert_eq!(
            parse_remote_stats_output(&err_raw).unwrap_err(),
            "Error: metrics unavailable"
        );

        let oversized = "z".repeat(MAX_STATS_OUTPUT_BYTES + 100);
        let trunc_raw = format!(
            "{MARKER_STATS_BEGIN}\n{oversized}\n{MARKER_STATS_META}\n{MARKER_STATS_RC}141\n"
        );
        let bounded = parse_remote_stats_output(&trunc_raw).unwrap();
        assert_eq!(bounded.len(), MAX_STATS_OUTPUT_BYTES);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_stats_bounds_over_256kib_output_fast_without_deadlock() {
        let spec = ContainerCommandSpec {
            program: "/bin/sh".to_string(),
            args: vec![
                "-c".to_string(),
                "trap '' PIPE; printf '{\"CPUPerc\":\"3.0%%\",\"MemUsage\":\"16MiB / 1GiB\"}\\n'; dd if=/dev/zero bs=65536 count=16 2>/dev/null | tr '\\0' 'y'; sleep 30"
                    .to_string(),
            ],
            display_command: "sh huge-stats".to_string(),
        };
        let started = tokio::time::Instant::now();
        let raw = run_stats_command(&spec, std::path::Path::new("/bin/sh"), STATS_TIMEOUT)
            .await
            .expect("bounded stats output should succeed cleanly");
        let elapsed = started.elapsed();
        assert!(raw.len() <= MAX_STATS_OUTPUT_BYTES);
        assert!(
            elapsed < Duration::from_secs(5),
            "oversized local stats took {elapsed:?} (should truncate immediately without waiting for timeout)"
        );
        let sample = parse_oci_stats_json(&raw).expect("first JSON line parses cleanly");
        assert_eq!(sample.cpu_percent, Some(3.0));
        assert_eq!(sample.mem_usage, "16MiB");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remote_stats_shell_runs_failing_command_strictly_once() {
        let script = format!(
            "exec 3>&1; printf \"{MARKER_STATS_BEGIN}\\n\"; \
meta=$( {{ {{ {{ \"$@\" 2>&4 3>&-; printf \"\\n{MARKER_STATS_RC}%d\\n\" \"$?\" >&5; }} | head -c {MAX_STATS_READ_LIMIT} >&3; }} 4>&1 | head -c {MAX_STATS_STDERR_BYTES}; }} 5>&1 ); \
printf \"\\n{MARKER_STATS_META}\\n%s\\n\" \"$meta\""
        );
        let output = tokio::process::Command::new("/bin/sh")
            .args([
                "-c",
                &script,
                "_",
                "/bin/sh",
                "-c",
                "echo 'stats-once-err' >&2; exit 2",
            ])
            .output()
            .await
            .expect("run POSIX remote stats probe");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout.matches("stats-once-err").count(), 1);
        assert_eq!(
            parse_remote_stats_output(&stdout).unwrap_err(),
            "stats-once-err"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancellable_stats_fetch_aborts_hanging_subprocess_immediately() {
        struct HangingRunner(pawsh_core::SessionId);
        impl RemoteCommandRunner for HangingRunner {
            fn supports_session(&self, sid: pawsh_core::SessionId) -> bool {
                sid == self.0
            }
            fn exec<'a>(
                &'a self,
                _sid: pawsh_core::SessionId,
                _cmd: &'a str,
                _timeout: Duration,
            ) -> std::pin::Pin<
                Box<dyn Future<Output = Result<String, pawsh_core::TransportError>> + Send + 'a>,
            > {
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Ok(String::new())
                })
            }
        }

        let target = ManagedTarget::Oci {
            runtime: ContainerRuntime::Docker,
            id: "hang".to_string(),
            name: "hang".to_string(),
            state: ContainerState::Running,
        };
        let modal = StatsModalState::open(1, target.clone(), DiscoverySource::Local);
        let cancel = Arc::clone(&modal.cancel);
        let cancel_notify = Arc::clone(&modal.cancel_notify);
        let cfg = ContainersPluginConfig::default();

        let sid = pawsh_core::SessionId::new();
        let remote_src = DiscoverySource::Remote(crate::model::RemoteSessionRef {
            session_id: sid,
            label: "slow".to_string(),
            subtitle: None,
        });
        let runner = HangingRunner(sid);
        let started = tokio::time::Instant::now();
        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            modal.cancel_polling();
        });
        let res = fetch_stats_once_cancellable(
            &target,
            &remote_src,
            &cfg,
            Some(&runner),
            &cancel,
            &cancel_notify,
        )
        .await;
        cancel_task.await.unwrap();
        assert!(
            res.is_none(),
            "expected immediate cancellation returning None"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancellable stats fetch waited {:?} instead of aborting immediately",
            started.elapsed()
        );
    }
}
