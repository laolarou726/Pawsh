//! Length-prefixed JSON RPC wire protocol for Pawsh single-instance IPC and `pawsh cli`.
//!
//! Framing format: `[u32 big-endian byte length][UTF-8 JSON payload]` capped at
//! [`MAX_IPC_FRAME_BYTES`] (16 MiB) so large `get-text --scrollback` responses transfer
//! cleanly while bounding memory allocation against malformed peers.

use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Wire protocol version checked on every request envelope.
pub const IPC_PROTOCOL_VERSION: u32 = 1;

/// Maximum wire frame payload size (`16 MiB`).
pub const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Low-level framing/codec errors for IPC message exchange.
#[derive(Debug, Error)]
pub enum IpcFrameError {
    #[error("IPC I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("IPC JSON codec error: {0}")]
    Codec(#[from] serde_json::Error),
    #[error("IPC frame exceeds maximum size ({0} bytes > {MAX_IPC_FRAME_BYTES})")]
    FrameTooLarge(usize),
    #[error("IPC peer closed the connection")]
    Closed,
}

/// Direction for `pawsh cli split-pane --direction <dir>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitPaneDirection {
    #[default]
    Right,
    Down,
    Left,
    Up,
}

impl SplitPaneDirection {
    /// Parses a CLI direction string (`right`, `down`, `left`, `up`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "right" | "r" => Some(Self::Right),
            "down" | "bottom" | "d" => Some(Self::Down),
            "left" | "l" => Some(Self::Left),
            "up" | "top" | "u" => Some(Self::Up),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Down => "down",
            Self::Left => "left",
            Self::Up => "up",
        }
    }
}

/// Authenticated outer request envelope sent from [`crate::ipc::IpcClient`] to [`crate::ipc::IpcServer`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcEnvelope {
    pub version: u32,
    pub token: String,
    pub request: IpcRequest,
}

impl IpcEnvelope {
    pub fn new(token: impl Into<String>, request: IpcRequest) -> Self {
        Self {
            version: IPC_PROTOCOL_VERSION,
            token: token.into(),
            request,
        }
    }
}

/// Remote-control RPC commands supported by Pawsh's local IPC server and `pawsh cli`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    /// Lightweight liveness probe used for single-instance detection.
    Ping,
    /// Open a fresh Pawsh workbench window optionally rooted in `cwd`.
    NewWindow {
        #[serde(default)]
        cwd: Option<String>,
    },
    /// Open a new tab in the active Pawsh window with optional `cwd`, profile, startup command,
    /// or direct `-e`/`--execute` command argv.
    NewTab {
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        profile: Option<String>,
        #[serde(default)]
        command: Option<String>,
        #[serde(default)]
        exec: Option<Vec<String>>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        hold: bool,
    },
    /// Split the target (or currently focused) pane in the specified direction.
    SplitPane {
        #[serde(default)]
        direction: SplitPaneDirection,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Write text into the target (or currently focused) terminal session.
    SendText {
        #[serde(default)]
        session_id: Option<String>,
        text: String,
        #[serde(default = "default_true")]
        append_newline: bool,
    },
    /// Extract plain text from the target (or currently focused) terminal viewport or scrollback.
    GetText {
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        include_scrollback: bool,
        #[serde(default)]
        lines: Option<usize>,
    },
    /// Enumerate all live terminal sessions across every open Pawsh window.
    ListSessions,
    /// Activate Pawsh and focus the window, tab, and pane owning `session_id`.
    FocusSession { session_id: String },
    /// Switch the active Pawsh color theme live across open windows.
    SetTheme { name: String },
    /// Toggle the Quake drop-down visor window (useful for Wayland/compositor global shortcuts).
    ToggleQuake,
    /// Wake and focus an existing hidden/minimized Quake visor window on app relaunch without
    /// interfering with normal multi-instance launches when no visor is hidden.
    WakeHiddenQuake,
    /// Forward plugin-owned CLI flags (e.g. `--open-history <id>`) to the active Pawsh window.
    DispatchCliFlags {
        flags: Vec<(String, Option<String>)>,
    },
    /// Approval-gated MCP tool call forwarded by `pawsh mcp` (`P3.4`).
    McpToolCall { tool: McpServerToolRequest },
    /// Open or list named launch configurations & project workspaces (`pawsh cli launch`).
    LaunchConfig {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        repo: Option<String>,
        #[serde(default)]
        list: bool,
    },
}

/// Structured tool request forwarded by `pawsh mcp` over Pawsh's local IPC layer.
///
/// Every tool requires explicit in-app user approval (timeout defaults to Deny) and
/// opt-in enablement in Preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum McpServerToolRequest {
    /// Lists open terminal session metadata (ID, title, CWD, env tag).
    ListSessions,
    /// Reads bounded recent scrollback lines (strictly P1.5-redacted before returning).
    ReadScrollback {
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        lines: Option<usize>,
    },
    /// Inserts/sends bounded text to a specified session (never executes silently).
    SendText {
        #[serde(default)]
        session_id: Option<String>,
        text: String,
        #[serde(default)]
        append_newline: bool,
    },
}

const fn default_true() -> bool {
    true
}

/// Machine-readable IPC error category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    Unauthorized,
    InvalidRequest,
    NotFound,
    Unavailable,
    Disabled,
    Denied,
    TimedOut,
    Internal,
}

/// Structured error returned by [`crate::ipc::IpcServer`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcError {
    pub code: IpcErrorCode,
    pub message: String,
}

impl IpcError {
    pub fn new(code: IpcErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Unauthorized, message)
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::InvalidRequest, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::NotFound, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Unavailable, message)
    }

    pub fn disabled(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Disabled, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Denied, message)
    }

    pub fn timed_out(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::TimedOut, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(IpcErrorCode::Internal, message)
    }
}

/// Metadata describing a live terminal session returned by `pawsh cli list-sessions`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub window_id: String,
    pub tab_id: String,
    pub pane_id: String,
    pub title: String,
    pub tab_title: String,
    pub transport_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env_tag: Option<String>,
    pub connected: bool,
    pub focused: bool,
    pub cols: u16,
    pub rows: u16,
}

/// Summary entry returned by `pawsh cli launch --list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchConfigListItem {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub source: String,
    pub tab_count: usize,
    pub pane_count: usize,
    #[serde(default)]
    pub repo_root: Option<String>,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub has_startup_commands: bool,
}

/// Successful payload returned inside [`IpcResponse::Ok`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcResponseData {
    Pong {
        pid: u32,
        version: String,
    },
    WindowOpened {
        #[serde(default)]
        window_id: Option<String>,
        message: String,
    },
    TabOpened {
        window_id: String,
        tab_id: String,
        pane_id: String,
        session_id: String,
    },
    PaneSplit {
        window_id: String,
        tab_id: String,
        pane_id: String,
        session_id: String,
    },
    TextSent {
        session_id: String,
        bytes_written: usize,
    },
    TextOutput {
        session_id: String,
        text: String,
        line_count: usize,
    },
    Sessions {
        sessions: Vec<SessionSummary>,
    },
    SessionFocused {
        window_id: String,
        tab_id: String,
        pane_id: String,
        session_id: String,
    },
    ThemeUpdated {
        theme: String,
    },
    QuakeToggled {
        enabled: bool,
        visible: bool,
    },
    QuakeWoken {
        woken: bool,
    },
    CliFlagsDispatched {
        handled: bool,
    },
    McpToolResult {
        payload: serde_json::Value,
        #[serde(default)]
        redacted_count: usize,
    },
    LaunchConfigOpened {
        name: String,
        tabs_opened: usize,
        panes_opened: usize,
        #[serde(default)]
        prompting_trust: bool,
    },
    LaunchConfigs {
        configs: Vec<LaunchConfigListItem>,
    },
}

/// Top-level RPC response returned by [`crate::ipc::IpcServer`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok { data: IpcResponseData },
    Err { error: IpcError },
}

impl IpcResponse {
    pub const fn ok(data: IpcResponseData) -> Self {
        Self::Ok { data }
    }

    pub const fn err(error: IpcError) -> Self {
        Self::Err { error }
    }

    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Concrete local IPC transport endpoint recorded in the discovery file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcTransportEndpoint {
    #[cfg(unix)]
    Unix {
        socket_path: PathBuf,
    },
    #[cfg(windows)]
    NamedPipe {
        pipe_name: String,
    },
    Loopback {
        addr: SocketAddr,
    },
}

/// Persisted discovery record written to `<ipc_dir>/pawsh-ipc.json` (`0600` on Unix).
///
/// The actual 256-bit secret auth token is stored separately in `token_path` (`0600` on Unix)
/// so permissions and lifecycle can be audited and cleaned up cleanly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcDiscoveryRecord {
    pub version: u32,
    pub instance_id: String,
    pub pid: u32,
    pub transport: IpcTransportEndpoint,
    pub token_path: PathBuf,
}

/// Async handler interface invoked by [`crate::ipc::IpcServer`] after authenticating a request.
pub type IpcDispatchFuture = Pin<Box<dyn Future<Output = IpcResponse> + Send>>;

/// Object-safe dispatcher connecting [`crate::ipc::IpcServer`] to either the live GPUI
/// workbench loop or headless test doubles.
pub trait IpcRequestHandler: Send + Sync + 'static {
    fn handle(&self, request: IpcRequest) -> IpcDispatchFuture;
}

impl<F, Fut> IpcRequestHandler for F
where
    F: Fn(IpcRequest) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = IpcResponse> + Send + 'static,
{
    fn handle(&self, request: IpcRequest) -> IpcDispatchFuture {
        Box::pin((self)(request))
    }
}

/// Writes one length-prefixed JSON frame (`[u32 BE len][UTF-8 JSON]`).
pub async fn write_json_frame<W, T>(writer: &mut W, value: &T) -> Result<(), IpcFrameError>
where
    W: AsyncWrite + Unpin + Send,
    T: Serialize + Sync,
{
    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(IpcFrameError::FrameTooLarge(payload.len()));
    }
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| IpcFrameError::FrameTooLarge(payload.len()))?;
    let len_bytes = payload_len.to_be_bytes();
    writer.write_all(&len_bytes).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one length-prefixed JSON frame (`[u32 BE len][UTF-8 JSON]`).
pub async fn read_json_frame<R, T>(reader: &mut R) -> Result<T, IpcFrameError>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(IpcFrameError::Closed);
        }
        Err(err) => return Err(IpcFrameError::Io(err)),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(IpcFrameError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(serde_json::from_slice(&payload)?)
}
