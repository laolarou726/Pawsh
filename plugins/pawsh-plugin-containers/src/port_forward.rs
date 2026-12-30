//! Published container port parsing (`docker`/`podman`/`nerdctl`), safe browser/clipboard URL
//! helpers, and managed `kubectl port-forward` tunnels with deterministic cleanup on stop,
//! hot-disable (`deactivate`), and drop.

use crate::actions::ManagedTarget;
use crate::argv::{ContainerCommandSpec, validate_identifier};
use crate::discovery::detect_binary_on_path;
use crate::i18n::{ContainersKey, localize, localize_fmt};
use crate::model::{ContainersPluginConfig, DiscoverySource};
use parking_lot::Mutex;
use pawsh_ui::components::TextEditState;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::sync::oneshot;

pub use crate::port_forward_modal::{render_active_port_forwards_panel, render_port_forward_modal};

/// Bounded startup readiness timeout for `kubectl port-forward` before failing & killing a hung child.
pub const PORT_FORWARD_STARTUP_TIMEOUT: Duration = Duration::from_secs(15);

/// Structured representation of a published host->container port mapping.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PublishedPort {
    /// Host bind IP (`"0.0.0.0"`, `"::"`, `"127.0.0.1"`, `"::1"`, or `""` when omitted).
    pub host_ip: String,
    /// First published host port.
    pub host_port: u16,
    /// Optional end of host port range (e.g. `8005` for `8000-8005`).
    pub host_port_end: Option<u16>,
    /// Target port or range inside the container (e.g. `"80"` or `"8000-8005"`).
    pub container_port: String,
    /// Transport protocol (`"tcp"`, `"udp"`, `"sctp"`).
    pub protocol: String,
}

impl PublishedPort {
    /// Returns a browser/client-connectable host derived from `host_ip`.
    ///
    /// Maps wildcard binds (`0.0.0.0`, `::`, `*`, empty) to `localhost` and brackets IPv6 literals.
    pub fn connect_host(&self) -> String {
        let ip = self.host_ip.trim();
        match ip {
            "" | "0.0.0.0" | "::" | "*" => "localhost".to_string(),
            other if other.contains(':') && !other.starts_with('[') => format!("[{other}]"),
            other => other.to_string(),
        }
    }

    /// Connectable `host:port` string (e.g. `localhost:8080`, `127.0.0.1:5432`, `[::1]:8443`).
    pub fn address(&self) -> String {
        format!("{}:{}", self.connect_host(), self.host_port)
    }

    /// Browser URL (`https://` for 443/8443, otherwise `http://`).
    pub fn browser_url(&self) -> String {
        let scheme = if matches!(self.host_port, 443 | 8443) {
            "https"
        } else {
            "http"
        };
        format!("{scheme}://{}", self.address())
    }

    /// Human-readable `host:port -> container:port/proto` summary.
    pub fn display_mapping(&self) -> String {
        let host_port_str = match self.host_port_end {
            Some(end) if end > self.host_port => format!("{}-{end}", self.host_port),
            _ => self.host_port.to_string(),
        };
        let host_side = if self.host_ip.is_empty() {
            host_port_str
        } else if self.host_ip.contains(':') {
            format!("[{}]:{host_port_str}", self.host_ip)
        } else {
            format!("{}:{host_port_str}", self.host_ip)
        };
        format!("{host_side} -> {}/{}", self.container_port, self.protocol)
    }

    /// Concise badge label (`8080->80` or `8080-8085->8000-8005`).
    pub fn compact_label(&self) -> String {
        match self.host_port_end {
            Some(end) if end > self.host_port => {
                format!("{}-{end}->{}", self.host_port, self.container_port)
            }
            _ => format!("{}->{}", self.host_port, self.container_port),
        }
    }

    #[inline]
    pub fn is_tcp(&self) -> bool {
        self.protocol.eq_ignore_ascii_case("tcp")
    }
}

/// Parses a single Docker/Podman/nerdctl port mapping string (e.g. `0.0.0.0:8080->80/tcp`,
/// `:::8080->80/tcp`, `[::1]:8443->443/tcp`, `0.0.0.0:8000-8005->8000-8005/tcp`).
///
/// Returns `None` for exposed-only (unpublished) ports like `80/tcp`.
pub fn parse_published_port(raw: &str) -> Option<PublishedPort> {
    let trimmed = raw.trim();
    let (host_part, container_part) = trimmed.split_once("->")?;
    let host_part = host_part.trim();
    let container_part = container_part.trim();
    if host_part.is_empty() || container_part.is_empty() {
        return None;
    }

    let (host_ip, host_ports_str) = if let Some(rest) = host_part.strip_prefix('[') {
        let (ip, after_bracket) = rest.split_once(']')?;
        let port_str = after_bracket.strip_prefix(':')?;
        let ip_trimmed = ip.trim();
        ip_trimmed.parse::<Ipv6Addr>().ok()?;
        (ip_trimmed.to_string(), port_str.trim())
    } else if let Some((ip_part, port_str)) = host_part.rsplit_once(':') {
        let ip_trimmed = ip_part.trim();
        if !is_valid_published_host_ip(ip_trimmed) {
            return None;
        }
        (ip_trimmed.to_string(), port_str.trim())
    } else {
        (String::new(), host_part)
    };

    let (host_port, host_port_end) = parse_port_or_range(host_ports_str)?;

    let (container_port_raw, proto_raw) = match container_part.split_once('/') {
        Some((p, proto)) => (p.trim(), proto.trim()),
        None => (container_part, "tcp"),
    };
    if container_port_raw.is_empty() {
        return None;
    }
    let protocol = if proto_raw.is_empty() {
        "tcp".to_string()
    } else {
        proto_raw.to_ascii_lowercase()
    };

    Some(PublishedPort {
        host_ip,
        host_port,
        host_port_end,
        container_port: container_port_raw.to_string(),
        protocol,
    })
}

fn is_valid_published_host_ip(host_ip: &str) -> bool {
    host_ip.is_empty() || host_ip == "*" || host_ip.parse::<IpAddr>().is_ok()
}

fn parse_port_or_range(raw: &str) -> Option<(u16, Option<u16>)> {
    if let Some((start_s, end_s)) = raw.split_once('-') {
        let start = start_s.trim().parse::<u16>().ok()?;
        let end = end_s.trim().parse::<u16>().ok()?;
        if start == 0 || end < start {
            return None;
        }
        Some((start, (end > start).then_some(end)))
    } else {
        let port = raw.trim().parse::<u16>().ok()?;
        if port == 0 {
            return None;
        }
        Some((port, None))
    }
}

/// Parses a list of raw container port entries (each possibly comma-separated) into deduplicated
/// [`PublishedPort`] mappings, preserving order.
pub fn parse_published_ports(raw_entries: &[String]) -> Vec<PublishedPort> {
    let mut out = Vec::new();
    for entry in raw_entries {
        for piece in entry.split(',') {
            if let Some(parsed) = parse_published_port(piece)
                && !out.contains(&parsed)
            {
                out.push(parsed);
            }
        }
    }
    out
}

/// Validates that `url` is a safe `http://` or `https://` URL with a valid authority and zero
/// forbidden or control characters.
pub fn validate_browser_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(localize(ContainersKey::UrlErrEmpty));
    }
    let rest = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        &trimmed[7..]
    } else if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        &trimmed[8..]
    } else {
        return Err(localize(ContainersKey::UrlErrScheme));
    };
    if trimmed.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '\\')
    }) {
        return Err(localize(ContainersKey::UrlErrInvalidChars));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    validate_url_authority(authority)?;
    Ok(trimmed.to_string())
}

fn validate_url_authority(authority: &str) -> Result<(), String> {
    if authority.is_empty() || authority.contains('@') {
        return Err(localize(ContainersKey::UrlErrInvalidAuthority));
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_str, after_close)) = after_open.split_once(']') else {
            return Err(localize(ContainersKey::UrlErrInvalidAuthority));
        };
        if ipv6_str.parse::<Ipv6Addr>().is_err() {
            return Err(localize(ContainersKey::UrlErrInvalidAuthority));
        }
        if !after_close.is_empty() {
            let Some(port_str) = after_close.strip_prefix(':') else {
                return Err(localize(ContainersKey::UrlErrInvalidAuthority));
            };
            validate_url_port(port_str)?;
        }
        return Ok(());
    }
    if authority.contains('[') || authority.contains(']') {
        return Err(localize(ContainersKey::UrlErrInvalidAuthority));
    }
    let (host, port_opt) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if let Some(port_str) = port_opt {
        validate_url_port(port_str)?;
    }
    if !is_valid_url_host(host) {
        return Err(localize(ContainersKey::UrlErrInvalidAuthority));
    }
    Ok(())
}

fn validate_url_port(port_str: &str) -> Result<(), String> {
    if port_str.is_empty()
        || !port_str.bytes().all(|b| b.is_ascii_digit())
        || !port_str.parse::<u16>().is_ok_and(|p| p > 0)
    {
        return Err(localize(ContainersKey::UrlErrInvalidAuthority));
    }
    Ok(())
}

fn is_valid_url_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let mut all_numeric = true;
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return false;
        }
        if !label.bytes().all(|b| b.is_ascii_digit()) {
            all_numeric = false;
        }
    }
    if all_numeric {
        return host.parse::<Ipv4Addr>().is_ok();
    }
    true
}

/// Opens a validated `http://` or `https://` URL in the OS default browser via direct argv
/// (never via a shell command line).
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    let validated = validate_browser_url(url)?;

    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(&validated);
        c
    };

    #[cfg(target_os = "windows")]
    let mut cmd = {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = std::process::Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", &validated]);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&validated);
        c
    };

    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to launch browser: {err}"))
}

/// Live lifecycle state of a managed `kubectl port-forward` tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortForwardState {
    Starting,
    Active { bound_local_port: u16 },
    Failed { error: String },
    Stopped,
}

impl PortForwardState {
    #[inline]
    pub const fn is_running(&self) -> bool {
        matches!(self, Self::Starting | Self::Active { .. })
    }
}

/// Metadata snapshot of a managed `kubectl port-forward` tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortForwardEntry {
    pub id: u64,
    pub context: Option<String>,
    pub namespace: String,
    pub pod: String,
    pub requested_local_port: u16,
    pub remote_port: u16,
    pub local_address: String,
    pub state: PortForwardState,
}

impl PortForwardEntry {
    /// Effective local port (resolved OS-assigned port when active, else requested local port).
    pub const fn effective_local_port(&self) -> u16 {
        match self.state {
            PortForwardState::Active { bound_local_port } => bound_local_port,
            _ => self.requested_local_port,
        }
    }

    pub fn local_endpoint(&self) -> String {
        let host = if self.local_address.contains(':') && !self.local_address.starts_with('[') {
            format!("[{}]", self.local_address)
        } else {
            self.local_address.clone()
        };
        format!("{host}:{}", self.effective_local_port())
    }

    pub fn browser_url(&self) -> String {
        let port = self.effective_local_port();
        let scheme = if matches!(self.remote_port, 443 | 8443) || matches!(port, 443 | 8443) {
            "https"
        } else {
            "http"
        };
        format!("{scheme}://{}", self.local_endpoint())
    }
}

/// Validates a local bind address passed to `kubectl port-forward --address`.
pub fn validate_bind_address(address: &str) -> Result<String, String> {
    let trimmed = address.trim();
    if trimmed.is_empty() {
        return Ok("127.0.0.1".to_string());
    }
    if trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-'))
    {
        return Err(format!("invalid local bind address '{trimmed}'"));
    }
    Ok(trimmed.to_string())
}

/// Builds a validated direct-argv `kubectl port-forward` command specification.
pub fn build_kubectl_port_forward_command(
    kubectl_bin: &str,
    context: Option<&str>,
    namespace: &str,
    pod: &str,
    local_port: u16,
    remote_port: u16,
    address: &str,
) -> Result<ContainerCommandSpec, String> {
    let program = kubectl_bin.trim().to_string();
    if program.is_empty() {
        return Err("kubectl binary path is empty".to_string());
    }
    if remote_port == 0 {
        return Err("pod remote port must be between 1 and 65535".to_string());
    }
    let valid_ns = validate_identifier("namespace", namespace).map_err(|e| e.to_string())?;
    let valid_pod = validate_identifier("pod", pod).map_err(|e| e.to_string())?;
    let valid_addr = validate_bind_address(address)?;

    let mut args = Vec::new();
    if let Some(ctx) = context.map(str::trim).filter(|s| !s.is_empty()) {
        let valid_ctx = validate_identifier("context", ctx).map_err(|e| e.to_string())?;
        args.push("--context".to_string());
        args.push(valid_ctx);
    }
    args.push("-n".to_string());
    args.push(valid_ns);
    args.push("port-forward".to_string());
    args.push("--address".to_string());
    args.push(valid_addr);
    args.push(format!("pod/{valid_pod}"));
    args.push(format!("{local_port}:{remote_port}"));

    let display_command = format!("{program} {}", args.join(" "));
    Ok(ContainerCommandSpec {
        program,
        args,
        display_command,
    })
}

/// Parses `kubectl port-forward` ready lines such as:
/// - `Forwarding from 127.0.0.1:8080 -> 80`
/// - `Forwarding from [::1]:54321 -> 5432`
///
/// Returns `(bind_address, bound_local_port, remote_port)`.
pub fn parse_port_forward_ready_line(line: &str) -> Option<(String, u16, u16)> {
    let rest = line.trim().strip_prefix("Forwarding from ")?;
    let (local_side, remote_side) = rest.split_once("->")?;
    let local_side = local_side.trim();
    let remote_port = remote_side
        .split_whitespace()
        .next()?
        .trim()
        .parse::<u16>()
        .ok()?;

    let (addr, local_port_str) = if let Some(after_open) = local_side.strip_prefix('[') {
        let (ipv6, after_close) = after_open.split_once(']')?;
        let port_str = after_close.strip_prefix(':')?;
        (ipv6.trim().to_string(), port_str.trim())
    } else {
        let (addr, port_str) = local_side.rsplit_once(':')?;
        (addr.trim().to_string(), port_str.trim())
    };
    let local_port = local_port_str.parse::<u16>().ok()?;
    if local_port == 0 || remote_port == 0 {
        return None;
    }
    Some((addr, local_port, remote_port))
}

struct TunnelSlot {
    entry: PortForwardEntry,
    child: Arc<Mutex<Option<tokio::process::Child>>>,
    stop_tx: Option<oneshot::Sender<()>>,
    runtime_handle: tokio::runtime::Handle,
}

impl TunnelSlot {
    fn kill_now(&mut self) {
        let tunnel_id = self.entry.id;
        // Signal the supervisor first so it takes the `StoppedByUser` branch and reaps cleanly
        // rather than aborting the task before it can wait/reap.
        let notified_supervisor = self.stop_tx.take().is_some_and(|tx| tx.send(()).is_ok());

        let mut guard = self.child.lock();
        if notified_supervisor {
            if let Some(child) = guard.as_mut()
                && let Err(err) = child.start_kill()
            {
                if err.kind() == std::io::ErrorKind::InvalidInput {
                    tracing::debug!(
                        tunnel_id,
                        error = %err,
                        "port-forward child already exited before start_kill"
                    );
                } else {
                    tracing::warn!(
                        tunnel_id,
                        error = %err,
                        "failed to signal port-forward child via start_kill"
                    );
                }
            }
            // Leave `child` in the slot so `supervise_port_forward` waits and reaps it cleanly.
            return;
        }

        if let Some(mut child) = guard.take() {
            drop(guard);
            if let Err(err) = child.start_kill() {
                if err.kind() == std::io::ErrorKind::InvalidInput {
                    tracing::debug!(
                        tunnel_id,
                        error = %err,
                        "port-forward child already exited before start_kill"
                    );
                } else {
                    tracing::warn!(
                        tunnel_id,
                        error = %err,
                        "failed to signal port-forward child via start_kill"
                    );
                }
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    tracing::debug!(
                        tunnel_id,
                        %status,
                        "reaped terminated port-forward child synchronously"
                    );
                }
                Ok(None) => {
                    self.runtime_handle.spawn(async move {
                        kill_and_reap_child(&mut child, tunnel_id).await;
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        tunnel_id,
                        error = %err,
                        "try_wait failed while cleaning up port-forward child; spawning async reaper"
                    );
                    self.runtime_handle.spawn(async move {
                        kill_and_reap_child(&mut child, tunnel_id).await;
                    });
                }
            }
        }
    }
}

/// Parameters describing a `kubectl port-forward` tunnel request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortForwardRequest {
    pub context: Option<String>,
    pub namespace: String,
    pub pod: String,
    pub local_port: u16,
    pub remote_port: u16,
    pub local_address: String,
}

/// Thread-safe manager tracking all live `kubectl port-forward` child processes.
///
/// Guarantees deterministic process termination on [`Self::stop`], [`Self::stop_all`],
/// plugin deactivation, and [`Drop`].
pub struct PortForwardManager {
    next_id: AtomicU64,
    tunnels: Arc<Mutex<HashMap<u64, TunnelSlot>>>,
}

impl Default for PortForwardManager {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for PortForwardManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortForwardManager")
            .field("count", &self.tunnels.lock().len())
            .finish_non_exhaustive()
    }
}

impl PortForwardManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            tunnels: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Lists all tracked tunnels sorted by creation ID.
    pub fn list(&self) -> Vec<PortForwardEntry> {
        let guard = self.tunnels.lock();
        let mut entries: Vec<PortForwardEntry> =
            guard.values().map(|slot| slot.entry.clone()).collect();
        entries.sort_by_key(|e| e.id);
        entries
    }

    /// Lists tunnels belonging to a specific `(context, namespace, pod)`.
    pub fn list_for_pod(
        &self,
        context: Option<&str>,
        namespace: &str,
        pod: &str,
    ) -> Vec<PortForwardEntry> {
        self.list()
            .into_iter()
            .filter(|e| e.context.as_deref() == context && e.namespace == namespace && e.pod == pod)
            .collect()
    }

    /// Number of currently starting or active tunnels.
    pub fn active_count(&self) -> usize {
        self.tunnels
            .lock()
            .values()
            .filter(|s| s.entry.state.is_running())
            .count()
    }

    /// Starts a managed `kubectl port-forward` tunnel on `handle`, invoking `on_change` whenever
    /// tunnel state transitions (`Starting` -> `Active` / `Failed` / `Stopped`).
    pub fn start_kubectl_forward(
        &self,
        handle: &tokio::runtime::Handle,
        config: &ContainersPluginConfig,
        req: PortForwardRequest,
        on_change: &Arc<dyn Fn() + Send + Sync>,
    ) -> Result<PortForwardEntry, String> {
        let spec = build_kubectl_port_forward_command(
            &config.kubectl_binary,
            req.context.as_deref(),
            &req.namespace,
            &req.pod,
            req.local_port,
            req.remote_port,
            &req.local_address,
        )?;
        let resolved = detect_binary_on_path(&spec.program).ok_or_else(|| {
            localize_fmt(ContainersKey::port_forward_err_kubectl_missing(
                spec.program.as_str(),
            ))
        })?;
        let resolved_spec = ContainerCommandSpec {
            program: resolved.to_string_lossy().into_owned(),
            args: spec.args,
            display_command: spec.display_command,
        };
        let normalized_req = PortForwardRequest {
            local_address: validate_bind_address(&req.local_address)?,
            ..req
        };
        self.start_with_command(handle, &resolved_spec, normalized_req, on_change)
    }

    /// Spawns a managed port-forward subprocess using an explicit [`ContainerCommandSpec`].
    pub fn start_with_command(
        &self,
        handle: &tokio::runtime::Handle,
        spec: &ContainerCommandSpec,
        req: PortForwardRequest,
        on_change: &Arc<dyn Fn() + Send + Sync>,
    ) -> Result<PortForwardEntry, String> {
        self.start_with_command_with_timeout(
            handle,
            spec,
            req,
            on_change,
            PORT_FORWARD_STARTUP_TIMEOUT,
        )
    }

    pub(crate) fn start_with_command_with_timeout(
        &self,
        handle: &tokio::runtime::Handle,
        spec: &ContainerCommandSpec,
        req: PortForwardRequest,
        on_change: &Arc<dyn Fn() + Send + Sync>,
        startup_timeout: Duration,
    ) -> Result<PortForwardEntry, String> {
        let mut cmd = tokio::process::Command::new(&spec.program);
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

        // Enter the Tokio runtime context so `tokio::process::Command::spawn` binds child I/O
        // cleanly even when invoked from a blocking worker thread.
        let _guard = handle.enter();
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("failed to spawn '{}': {err}", spec.program))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let entry = PortForwardEntry {
            id,
            context: req.context,
            namespace: req.namespace,
            pod: req.pod,
            requested_local_port: req.local_port,
            remote_port: req.remote_port,
            local_address: req.local_address,
            state: PortForwardState::Starting,
        };

        let child_slot = Arc::new(Mutex::new(Some(child)));
        let (stop_tx, stop_rx) = oneshot::channel::<()>();

        // Insert the slot BEFORE spawning `supervise_port_forward` so fast ready lines or
        // immediate process exits NEVER observe `guard.get_mut(&id) == None` and wedge in Starting.
        self.tunnels.lock().insert(
            id,
            TunnelSlot {
                entry: entry.clone(),
                child: Arc::clone(&child_slot),
                stop_tx: Some(stop_tx),
                runtime_handle: handle.clone(),
            },
        );

        let tunnels_arc = Arc::clone(&self.tunnels);
        let notify_cb = Arc::clone(on_change);
        handle.spawn(async move {
            supervise_port_forward(SuperviseContext {
                id,
                stdout,
                stderr,
                child_slot,
                stop_rx,
                tunnels: tunnels_arc,
                on_change: notify_cb,
                startup_timeout,
            })
            .await;
        });

        on_change();
        Ok(entry)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn child_pid(&self, id: u64) -> Option<u32> {
        self.tunnels.lock().get(&id).and_then(|slot| {
            slot.child
                .lock()
                .as_ref()
                .and_then(tokio::process::Child::id)
        })
    }

    /// Stops and removes a single managed tunnel by `id`, returning its entry if it existed.
    pub fn stop(&self, id: u64) -> Option<PortForwardEntry> {
        let removed = self.tunnels.lock().remove(&id);
        removed.map(|mut slot| {
            slot.kill_now();
            slot.entry.state = PortForwardState::Stopped;
            slot.entry
        })
    }

    /// Deterministically terminates and removes ALL tracked port-forward child processes.
    pub fn stop_all(&self) -> usize {
        let slots: Vec<TunnelSlot> = {
            let mut guard = self.tunnels.lock();
            guard.drain().map(|(_, slot)| slot).collect()
        };
        let count = slots.len();
        for mut slot in slots {
            slot.kill_now();
        }
        count
    }

    /// Prunes entries that are no longer running (`Failed` or `Stopped`).
    pub fn clear_inactive(&self) {
        self.tunnels
            .lock()
            .retain(|_, slot| slot.entry.state.is_running());
    }
}

impl Drop for PortForwardManager {
    fn drop(&mut self) {
        let _ = self.stop_all();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SuperviseStopReason {
    IoEnded,
    StoppedByUser,
    StartupTimeout,
}

async fn kill_and_reap_child(child: &mut tokio::process::Child, tunnel_id: u64) {
    if let Err(err) = child.kill().await {
        tracing::debug!(
            tunnel_id,
            error = %err,
            "port-forward child.kill() returned error (process may have already exited)"
        );
    }
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(Ok(status)) => {
            tracing::debug!(
                tunnel_id,
                %status,
                "reaped terminated port-forward child"
            );
        }
        Ok(Err(err)) => {
            tracing::warn!(
                tunnel_id,
                error = %err,
                "failed to wait/reap terminated port-forward child"
            );
        }
        Err(_) => {
            tracing::warn!(
                tunnel_id,
                "timed out waiting to reap terminated port-forward child"
            );
        }
    }
}

fn update_tunnel_state(
    tunnels: &Mutex<HashMap<u64, TunnelSlot>>,
    id: u64,
    next_state: PortForwardState,
    on_change: &Arc<dyn Fn() + Send + Sync>,
) {
    let updated = {
        let mut guard = tunnels.lock();
        if let Some(slot) = guard.get_mut(&id) {
            slot.entry.state = next_state;
            true
        } else {
            false
        }
    };
    if updated {
        on_change();
    }
}

struct SuperviseContext {
    id: u64,
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<tokio::process::ChildStderr>,
    child_slot: Arc<Mutex<Option<tokio::process::Child>>>,
    stop_rx: oneshot::Receiver<()>,
    tunnels: Arc<Mutex<HashMap<u64, TunnelSlot>>>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    startup_timeout: Duration,
}

async fn supervise_port_forward(ctx: SuperviseContext) {
    let SuperviseContext {
        id,
        stdout,
        stderr,
        child_slot,
        mut stop_rx,
        tunnels,
        on_change,
        startup_timeout,
    } = ctx;
    let last_stderr = Arc::new(Mutex::new(Option::<String>::None));
    let (ready_tx, ready_rx) = oneshot::channel::<()>();

    let tunnels_out = Arc::clone(&tunnels);
    let cb_out = Arc::clone(&on_change);
    let stdout_fut = async move {
        let mut ready_tx = Some(ready_tx);
        if let Some(out) = stdout {
            let mut lines = BufReader::new(out).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        if let Some((addr, bound_port, _remote)) =
                            parse_port_forward_ready_line(&line)
                        {
                            let updated = {
                                let mut guard = tunnels_out.lock();
                                if let Some(slot) = guard.get_mut(&id) {
                                    if !addr.is_empty() {
                                        slot.entry.local_address = addr;
                                    }
                                    slot.entry.state = PortForwardState::Active {
                                        bound_local_port: bound_port,
                                    };
                                    true
                                } else {
                                    false
                                }
                            };
                            if let Some(tx) = ready_tx.take() {
                                let _ = tx.send(());
                            }
                            if updated {
                                cb_out();
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(err) => {
                        tracing::debug!(
                            tunnel_id = id,
                            error = %err,
                            "port-forward stdout reader ended with error"
                        );
                        break;
                    }
                }
            }
        }
    };

    let last_stderr_err = Arc::clone(&last_stderr);
    let stderr_fut = async move {
        if let Some(err) = stderr {
            let mut lines = BufReader::new(err).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            *last_stderr_err.lock() = Some(trimmed.to_string());
                        }
                    }
                    Ok(None) => break,
                    Err(read_err) => {
                        tracing::debug!(
                            tunnel_id = id,
                            error = %read_err,
                            "port-forward stderr reader ended with error"
                        );
                        break;
                    }
                }
            }
        }
    };

    let io_done = async {
        tokio::join!(stdout_fut, stderr_fut);
    };

    let startup_timeout_fut = async move {
        let sleep = tokio::time::sleep(startup_timeout);
        tokio::pin!(sleep);
        tokio::select! {
            res = ready_rx => {
                if res.is_ok() {
                    // Became Active; disarm startup readiness timeout permanently.
                    std::future::pending::<()>().await;
                } else {
                    // stdout closed before a ready line arrived; wait for either io_done
                    // (process exit) or the remaining startup timeout.
                    sleep.await;
                }
            }
            () = &mut sleep => {}
        }
    };

    let stop_reason = tokio::select! {
        biased;
        _ = &mut stop_rx => SuperviseStopReason::StoppedByUser,
        () = io_done => SuperviseStopReason::IoEnded,
        () = startup_timeout_fut => SuperviseStopReason::StartupTimeout,
    };

    let maybe_child = child_slot.lock().take();
    if let Some(mut child) = maybe_child {
        match stop_reason {
            SuperviseStopReason::StoppedByUser => {
                kill_and_reap_child(&mut child, id).await;
            }
            SuperviseStopReason::StartupTimeout => {
                kill_and_reap_child(&mut child, id).await;
                let detail = last_stderr.lock().clone();
                let secs = startup_timeout.as_secs().max(1);
                let error = match detail {
                    Some(stderr_msg) => {
                        localize_fmt(ContainersKey::port_forward_startup_timeout_detail(
                            secs,
                            stderr_msg.as_str(),
                        ))
                    }
                    None => localize_fmt(ContainersKey::port_forward_startup_timeout(secs)),
                };
                update_tunnel_state(&tunnels, id, PortForwardState::Failed { error }, &on_change);
            }
            SuperviseStopReason::IoEnded => {
                let exit_res = child.wait().await;
                let next_state = match exit_res {
                    Ok(status) if status.success() => PortForwardState::Stopped,
                    Ok(status) => {
                        let detail = last_stderr
                            .lock()
                            .clone()
                            .unwrap_or_else(|| format!("exited with status {status}"));
                        PortForwardState::Failed { error: detail }
                    }
                    Err(err) => PortForwardState::Failed {
                        error: format!("failed waiting on port-forward process: {err}"),
                    },
                };
                update_tunnel_state(&tunnels, id, next_state, &on_change);
            }
        }
    }
}

/// Active input field inside the Kubernetes port-forward dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PortForwardField {
    #[default]
    None,
    LocalPort,
    RemotePort,
}

/// Foreground UI state for the Published Ports / Kubernetes Port Forward modal.
#[derive(Clone, Debug)]
pub struct PortForwardModalState {
    pub target: ManagedTarget,
    pub source: DiscoverySource,
    pub published_ports: Vec<PublishedPort>,
    pub local_port: TextEditState,
    pub remote_port: TextEditState,
    pub focused_field: PortForwardField,
    pub validation_error: Option<String>,
}

impl PortForwardModalState {
    pub fn new(
        target: ManagedTarget,
        source: DiscoverySource,
        published_ports: Vec<PublishedPort>,
    ) -> Self {
        let is_pod = target.is_kube_pod();
        Self {
            target,
            source,
            published_ports,
            local_port: TextEditState::new("8080"),
            remote_port: TextEditState::new("80"),
            focused_field: if is_pod {
                PortForwardField::LocalPort
            } else {
                PortForwardField::None
            },
            validation_error: None,
        }
    }

    pub fn active_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focused_field {
            PortForwardField::LocalPort => Some(&mut self.local_port),
            PortForwardField::RemotePort => Some(&mut self.remote_port),
            PortForwardField::None => None,
        }
    }

    pub fn active_edit(&self) -> Option<&TextEditState> {
        match self.focused_field {
            PortForwardField::LocalPort => Some(&self.local_port),
            PortForwardField::RemotePort => Some(&self.remote_port),
            PortForwardField::None => None,
        }
    }

    /// Parses `(local_port, remote_port)` from the text inputs.
    pub fn parse_ports(&self) -> Result<(u16, u16), ContainersKey> {
        let local_str = self.local_port.text().trim();
        let local = if local_str.is_empty() {
            0
        } else {
            local_str
                .parse::<u16>()
                .map_err(|_| ContainersKey::PortForwardInvalidLocalPort)?
        };
        let remote = self
            .remote_port
            .text()
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(ContainersKey::PortForwardInvalidRemotePort)?;
        Ok((local, remote))
    }
}

#[cfg(test)]
#[path = "port_forward_tests.rs"]
mod tests;
