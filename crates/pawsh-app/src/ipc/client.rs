//! Headless authenticated local IPC client powering `pawsh cli` and single-instance launch reuse.

use crate::cli::{CliLaunchOptions, CliSplitDirection, CliSubcommand};
use crate::ipc::protocol::{
    IpcDiscoveryRecord, IpcEnvelope, IpcError, IpcFrameError, IpcRequest, IpcResponse,
    IpcResponseData, IpcTransportEndpoint, LaunchConfigListItem, SessionSummary,
    SplitPaneDirection, read_json_frame, write_json_frame,
};
use crate::ipc::{discovery_file_path, resolve_ipc_runtime_dir};
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

/// Default end-to-end RPC timeout for `pawsh cli` commands.
pub const DEFAULT_IPC_CLIENT_TIMEOUT: Duration = Duration::from_secs(5);
/// Fast probe timeout used when checking whether a running Pawsh instance is reachable on launch.
pub const SINGLE_INSTANCE_PROBE_TIMEOUT: Duration = Duration::from_millis(600);

/// Errors surfaced by [`IpcClient`].
#[derive(Debug, Error)]
pub enum IpcClientError {
    #[error("no running Pawsh instance found (discovery file missing at {0})")]
    NotRunning(String),
    #[error("failed to connect to running Pawsh instance: {0}")]
    Connect(std::io::Error),
    #[error("failed to read IPC discovery or token file: {0}")]
    Discovery(String),
    #[error("IPC request timed out after {}ms", .0.as_millis())]
    Timeout(Duration),
    #[error("IPC transport/protocol error: {0}")]
    Frame(#[from] IpcFrameError),
    #[error("remote error ({code:?}): {message}", code = .0.code, message = .0.message)]
    Remote(IpcError),
}

/// Local IPC client that connects to a running Pawsh GUI instance using its persisted endpoint
/// discovery record and 256-bit auth token.
#[derive(Clone, Debug)]
pub struct IpcClient {
    transport: IpcTransportEndpoint,
    token: String,
    timeout: Duration,
    server_pid: Option<u32>,
}

impl IpcClient {
    /// Connects using explicit transport endpoint and auth token.
    pub fn new(transport: IpcTransportEndpoint, token: impl Into<String>) -> Self {
        Self {
            transport,
            token: token.into(),
            timeout: DEFAULT_IPC_CLIENT_TIMEOUT,
            server_pid: None,
        }
    }

    /// Discovers the running Pawsh instance from the platform runtime directory for `config_root`.
    pub fn discover_for_config_dir(config_root: &Path) -> Result<Self, IpcClientError> {
        let ipc_dir = resolve_ipc_runtime_dir(config_root);
        Self::discover_in_dir(&ipc_dir)
    }

    /// Discovers a running Pawsh instance from `ipc_dir/pawsh-ipc.json` + its token file.
    pub fn discover_in_dir(ipc_dir: &Path) -> Result<Self, IpcClientError> {
        let disc_path = discovery_file_path(ipc_dir);
        if !disc_path.is_file() {
            return Err(IpcClientError::NotRunning(disc_path.display().to_string()));
        }
        let raw = std::fs::read(&disc_path)
            .map_err(|e| IpcClientError::Discovery(format!("{}: {e}", disc_path.display())))?;
        let record: IpcDiscoveryRecord = serde_json::from_slice(&raw)
            .map_err(|e| IpcClientError::Discovery(format!("invalid discovery JSON: {e}")))?;
        let token = std::fs::read_to_string(&record.token_path)
            .map_err(|e| {
                IpcClientError::Discovery(format!("{}: {e}", record.token_path.display()))
            })?
            .trim()
            .to_string();
        if token.is_empty() {
            return Err(IpcClientError::Discovery(
                "IPC authentication token file is empty".to_string(),
            ));
        }
        let mut client = Self::new(record.transport, token);
        client.server_pid = Some(record.pid);
        Ok(client)
    }

    /// Grants OS foreground-activation permission to the discovered Pawsh server process on
    /// Windows so waking or focusing an existing window from CLI/launcher never gets blocked.
    #[cfg_attr(
        not(windows),
        allow(
            clippy::unused_self,
            reason = "Windows reads self.server_pid for AllowSetForegroundWindow; no-op on other platforms"
        )
    )]
    pub fn allow_server_foreground(&self) {
        #[cfg(windows)]
        if let Some(pid) = self.server_pid
            && pid != 0
        {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
            }
            // SAFETY: `AllowSetForegroundWindow` accepts a scalar Win32 process ID.
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
            }
        }
    }

    /// Overrides the per-request I/O timeout.
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Replaces the client's auth token (primarily used in tests verifying unauthorized rejection).
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = token.into();
        self
    }

    /// Sends one authenticated [`IpcRequest`] and returns the raw [`IpcResponse`].
    pub async fn send_raw(&self, request: IpcRequest) -> Result<IpcResponse, IpcClientError> {
        let envelope = IpcEnvelope::new(self.token.clone(), request);
        let timeout = self.timeout;
        let transport = self.transport.clone();

        tokio::time::timeout(timeout, async move {
            match transport {
                #[cfg(unix)]
                IpcTransportEndpoint::Unix { socket_path } => {
                    let stream = tokio::net::UnixStream::connect(&socket_path)
                        .await
                        .map_err(IpcClientError::Connect)?;
                    exchange_frames(stream, &envelope).await
                }
                #[cfg(windows)]
                IpcTransportEndpoint::NamedPipe { pipe_name } => {
                    let stream = connect_windows_named_pipe(&pipe_name).await?;
                    exchange_frames(stream, &envelope).await
                }
                IpcTransportEndpoint::Loopback { addr } => {
                    let stream = TcpStream::connect(addr)
                        .await
                        .map_err(IpcClientError::Connect)?;
                    let _ = stream.set_nodelay(true);
                    exchange_frames(stream, &envelope).await
                }
            }
        })
        .await
        .map_err(|_| IpcClientError::Timeout(timeout))?
    }

    /// Sends one authenticated [`IpcRequest`] and unwraps [`IpcResponse::Ok`], converting remote
    /// errors into [`IpcClientError::Remote`].
    pub async fn request(&self, request: IpcRequest) -> Result<IpcResponseData, IpcClientError> {
        match self.send_raw(request).await? {
            IpcResponse::Ok { data } => Ok(data),
            IpcResponse::Err { error } => Err(IpcClientError::Remote(error)),
        }
    }

    /// Convenience liveness check (`Ping`).
    pub async fn ping(&self) -> Result<(u32, String), IpcClientError> {
        match self.request(IpcRequest::Ping).await? {
            IpcResponseData::Pong { pid, version } => Ok((pid, version)),
            other => Err(IpcClientError::Remote(IpcError::internal(format!(
                "unexpected ping response: {other:?}"
            )))),
        }
    }
}

async fn exchange_frames<S>(
    mut stream: S,
    envelope: &IpcEnvelope,
) -> Result<IpcResponse, IpcClientError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    write_json_frame(&mut stream, envelope).await?;
    let resp: IpcResponse = read_json_frame(&mut stream).await?;
    Ok(resp)
}

#[cfg(windows)]
async fn connect_windows_named_pipe(
    pipe_name: &str,
) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, IpcClientError> {
    use tokio::net::windows::named_pipe::ClientOptions;

    const ERROR_PIPE_BUSY: i32 = 231;
    let mut attempts = 0u32;
    loop {
        match ClientOptions::new().open(pipe_name) {
            Ok(client) => return Ok(client),
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < 25 => {
                attempts += 1;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(err) => return Err(IpcClientError::Connect(err)),
        }
    }
}

/// Converts a parsed [`CliSubcommand`] into its wire [`IpcRequest`].
pub fn subcommand_to_request(subcommand: &CliSubcommand) -> IpcRequest {
    match subcommand {
        CliSubcommand::NewWindow { cwd } => IpcRequest::NewWindow {
            cwd: cwd.as_ref().map(|p| p.to_string_lossy().into_owned()),
        },
        CliSubcommand::NewTab { cwd, profile, cmd } => IpcRequest::NewTab {
            cwd: cwd.as_ref().map(|p| p.to_string_lossy().into_owned()),
            profile: profile.clone(),
            command: cmd.clone(),
            exec: None,
            title: None,
            hold: false,
        },
        CliSubcommand::SplitPane {
            direction,
            cwd,
            session,
        } => IpcRequest::SplitPane {
            direction: match direction {
                CliSplitDirection::Right => SplitPaneDirection::Right,
                CliSplitDirection::Down => SplitPaneDirection::Down,
                CliSplitDirection::Left => SplitPaneDirection::Left,
                CliSplitDirection::Up => SplitPaneDirection::Up,
            },
            cwd: cwd.as_ref().map(|p| p.to_string_lossy().into_owned()),
            session_id: session.clone(),
        },
        CliSubcommand::SendText {
            session,
            no_newline,
            text,
        } => IpcRequest::SendText {
            session_id: session.clone(),
            text: text.clone(),
            append_newline: !*no_newline,
        },
        CliSubcommand::GetText {
            session,
            scrollback,
            lines,
        } => IpcRequest::GetText {
            session_id: session.clone(),
            include_scrollback: *scrollback,
            lines: *lines,
        },
        CliSubcommand::ListSessions { .. } => IpcRequest::ListSessions,
        CliSubcommand::FocusSession { session } => IpcRequest::FocusSession {
            session_id: session.clone(),
        },
        CliSubcommand::SetTheme { name } => IpcRequest::SetTheme { name: name.clone() },
        CliSubcommand::ToggleQuake => IpcRequest::ToggleQuake,
        CliSubcommand::Launch {
            name, repo, list, ..
        } => IpcRequest::LaunchConfig {
            name: name.clone(),
            repo: repo.as_ref().map(|p| p.to_string_lossy().into_owned()),
            list: *list,
        },
    }
}

/// Formats an [`IpcResponseData`] payload for human-readable or `--json` stdout output.
pub fn format_cli_response(subcommand: &CliSubcommand, data: &IpcResponseData) -> String {
    match (subcommand, data) {
        (CliSubcommand::ListSessions { json: true }, IpcResponseData::Sessions { sessions }) => {
            serde_json::to_string_pretty(sessions).unwrap_or_else(|_| "[]".to_string())
        }
        (CliSubcommand::ListSessions { json: false }, IpcResponseData::Sessions { sessions }) => {
            format_sessions_table(sessions)
        }
        (CliSubcommand::GetText { .. }, IpcResponseData::TextOutput { text, .. }) => text.clone(),
        (_, IpcResponseData::WindowOpened { window_id, message }) => {
            if let Some(id) = window_id {
                format!("{message} ({id})")
            } else {
                message.clone()
            }
        }
        (
            _,
            IpcResponseData::TabOpened {
                session_id, tab_id, ..
            },
        ) => format!("opened tab {tab_id} (session {session_id})"),
        (
            _,
            IpcResponseData::PaneSplit {
                pane_id,
                session_id,
                ..
            },
        ) => format!("split pane {pane_id} (session {session_id})"),
        (
            _,
            IpcResponseData::TextSent {
                session_id,
                bytes_written,
            },
        ) => format!("sent {bytes_written} bytes to session {session_id}"),
        (_, IpcResponseData::SessionFocused { session_id, .. }) => {
            format!("focused session {session_id}")
        }
        (_, IpcResponseData::ThemeUpdated { theme }) => format!("theme set to {theme}"),
        (_, IpcResponseData::QuakeToggled { visible, .. }) => {
            if *visible {
                "quake visor shown".to_string()
            } else {
                "quake visor hidden".to_string()
            }
        }
        (CliSubcommand::Launch { json: true, .. }, IpcResponseData::LaunchConfigs { configs }) => {
            serde_json::to_string_pretty(configs).unwrap_or_else(|_| "[]".to_string())
        }
        (CliSubcommand::Launch { json: false, .. }, IpcResponseData::LaunchConfigs { configs }) => {
            format_launch_configs_table(configs)
        }
        (
            _,
            IpcResponseData::LaunchConfigOpened {
                name,
                tabs_opened,
                panes_opened,
                prompting_trust,
            },
        ) => {
            if *prompting_trust {
                format!("workspace trust prompt opened in Pawsh for '{name}'")
            } else {
                format!("launched '{name}' ({tabs_opened} tabs, {panes_opened} panes)")
            }
        }
        (_, other) => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

/// Formats a compact aligned table for `pawsh cli launch --list`.
pub fn format_launch_configs_table(configs: &[LaunchConfigListItem]) -> String {
    use std::fmt::Write as _;

    if configs.is_empty() {
        return "No launch configurations found.".to_string();
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<24}  {:<10}  {:<10}  {:<11}  DESCRIPTION",
        "NAME", "SOURCE", "TRUST", "LAYOUT"
    );
    for c in configs {
        let trust = if c.source == "user" {
            "-"
        } else if c.trusted {
            "trusted"
        } else {
            "untrusted"
        };
        let layout = format!("{}t/{}p", c.tab_count, c.pane_count);
        let desc = if c.description.trim().is_empty() {
            "-"
        } else {
            c.description.as_str()
        };
        let _ = writeln!(
            out,
            "{:<24}  {:<10}  {:<10}  {:<11}  {desc}",
            c.name, c.source, trust, layout
        );
    }
    out.trim_end_matches('\n').to_string()
}

/// Formats a compact aligned table for `pawsh cli list-sessions`.
pub fn format_sessions_table(sessions: &[SessionSummary]) -> String {
    use std::fmt::Write as _;

    if sessions.is_empty() {
        return "No active terminal sessions.".to_string();
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<36}  {:<8}  {:<10}  {:<9}  {:<24}  CWD",
        "SESSION", "TYPE", "STATE", "SIZE", "TITLE"
    );
    for s in sessions {
        let state = if s.focused {
            "focused"
        } else if s.connected {
            "connected"
        } else {
            "closed"
        };
        let size = format!("{}x{}", s.cols, s.rows);
        let cwd = s.cwd.as_deref().unwrap_or("-");
        let _ = writeln!(
            out,
            "{:<36}  {:<8}  {:<10}  {:<9}  {:<24}  {cwd}",
            s.session_id, s.transport_id, state, size, s.title
        );
    }
    out.trim_end_matches('\n').to_string()
}

/// Executes a `pawsh cli <subcommand>` synchronously using a lightweight single-threaded Tokio
/// runtime (zero GPUI initialization, zero plugin loading).
pub fn run_cli_subcommand_blocking(
    config_root: &Path,
    subcommand: &CliSubcommand,
) -> Result<String, IpcClientError> {
    let client = IpcClient::discover_for_config_dir(config_root)?;
    run_cli_subcommand_with_client_blocking(&client, subcommand)
}

fn absolutize_ipc_cwd(cwd: &mut Option<String>) {
    let Some(raw) = cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let path = Path::new(raw);
    if path.is_relative()
        && let Ok(current) = std::env::current_dir()
    {
        *cwd = Some(current.join(path).to_string_lossy().into_owned());
    }
}

/// Executes a `pawsh cli <subcommand>` against an explicit [`IpcClient`].
pub fn run_cli_subcommand_with_client_blocking(
    client: &IpcClient,
    subcommand: &CliSubcommand,
) -> Result<String, IpcClientError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(IpcClientError::Connect)?;
    let mut req = subcommand_to_request(subcommand);
    match &mut req {
        IpcRequest::NewWindow { cwd }
        | IpcRequest::NewTab { cwd, .. }
        | IpcRequest::SplitPane { cwd, .. } => absolutize_ipc_cwd(cwd),
        IpcRequest::LaunchConfig { repo, .. } => absolutize_ipc_cwd(repo),
        _ => {}
    }
    if matches!(
        req,
        IpcRequest::ToggleQuake
            | IpcRequest::WakeHiddenQuake
            | IpcRequest::FocusSession { .. }
            | IpcRequest::NewTab { .. }
            | IpcRequest::NewWindow { .. }
            | IpcRequest::LaunchConfig { list: false, .. }
    ) {
        client.allow_server_foreground();
    }
    let data = rt.block_on(client.request(req))?;
    Ok(format_cli_response(subcommand, &data))
}

/// Fast probe used on plain GUI relaunch (e.g. clicking the Pawsh Start Menu, Desktop, or
/// Taskbar icon): if an already-running Pawsh instance owns a hidden/minimized Quake visor,
/// wakes and focuses that visor and returns `true` so the launcher exits cleanly without
/// spawning duplicate hidden processes.
///
/// Returns `false` when no instance is running or when no Quake visor is hidden, preserving
/// normal multi-window / multi-instance launching.
pub fn try_wake_hidden_quake_instance(config_root: &Path) -> bool {
    let Ok(client) = IpcClient::discover_for_config_dir(config_root) else {
        return false;
    };
    let client = client.with_timeout(Duration::from_millis(250));
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    client.allow_server_foreground();
    matches!(
        rt.block_on(client.request(IpcRequest::WakeHiddenQuake)),
        Ok(IpcResponseData::QuakeWoken { woken: true })
    )
}

/// Attempts to forward a normal GUI launch (`pawsh [dir]` / `pawsh --cwd <dir>` with
/// `--reuse-instance` or single-instance mode enabled) to an already-running Pawsh instance.
///
/// Returns `Ok(true)` when a running instance accepted the request (caller should exit 0),
/// or `Ok(false)` when no reachable running instance exists (caller should launch normally).
pub fn try_forward_single_instance_launch(config_root: &Path, cli_opts: &CliLaunchOptions) -> bool {
    let Ok(client) = IpcClient::discover_for_config_dir(config_root) else {
        return false;
    };
    let client = client.with_timeout(SINGLE_INSTANCE_PROBE_TIMEOUT);
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };

    client.allow_server_foreground();

    let req = if cli_opts.initial_cwd.is_none()
        && cli_opts.initial_command.is_none()
        && cli_opts.exec_command.is_none()
        && !cli_opts.plugin_flags.is_empty()
    {
        IpcRequest::DispatchCliFlags {
            flags: cli_opts.plugin_flags.clone(),
        }
    } else {
        let mut cwd = cli_opts
            .initial_cwd
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        if cli_opts.exec_command.is_some() && cwd.is_none() {
            cwd = std::env::current_dir()
                .ok()
                .filter(|p| p.is_dir())
                .map(|p| p.to_string_lossy().into_owned());
        }
        absolutize_ipc_cwd(&mut cwd);
        IpcRequest::NewTab {
            cwd,
            profile: None,
            command: cli_opts.initial_command.clone(),
            exec: cli_opts.exec_command.clone(),
            title: cli_opts.initial_title.clone(),
            hold: cli_opts.hold_on_exit,
        }
    };
    rt.block_on(client.request(req)).is_ok()
}
