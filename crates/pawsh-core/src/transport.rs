use crate::id::SessionId;
use crate::session::{SessionTarget, TransportControl, TransportStreams};
use crate::terminal::TerminalSize;
use async_trait::async_trait;
use thiserror::Error;

/// Errors produced by a [`SessionTransport`] implementation.
#[derive(Debug, Error)]
pub enum TransportError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("connection failed: {0}")]
    ConnectionFailed(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("host key rejected for {0}")]
    HostKeyRejected(String),
    #[error("session transport is closed")]
    Closed,
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("{0}")]
    Other(String),
}

/// Unified asynchronous transport abstraction shared by Pawsh's built-in local PTY
/// (`pawsh-term`) and any transport plugin (e.g. `pawsh-plugin-ssh`, serial, container exec).
///
/// Lifecycle:
/// 1. Construct the concrete transport.
/// 2. Call [`SessionTransport::start`] with the initial [`TerminalSize`] to obtain
///    [`TransportStreams`] (bounded `output_rx` for backpressure + priority `control_rx`).
/// 3. Wrap the transport in `Arc<dyn SessionTransport>` and drive `write`, `resize`,
///    `send_control`, and `close` concurrently from worker/UI tasks.
#[async_trait]
pub trait SessionTransport: Send + Sync {
    /// Stable identifier for this session.
    fn session_id(&self) -> SessionId;

    /// Extensible connection target descriptor (`"local"`, `"ssh"`, etc.).
    fn target(&self) -> &SessionTarget;

    /// Spawns or connects the underlying transport and begins streaming output & control events.
    async fn start(
        &mut self,
        initial_size: TerminalSize,
    ) -> Result<TransportStreams, TransportError>;

    /// Sends raw UTF-8/VT input bytes to the remote shell or local PTY.
    async fn write(&self, data: &[u8]) -> Result<(), TransportError>;

    /// Optional non-blocking synchronous fast-path write for local transports (e.g., local PTY).
    ///
    /// Returns:
    /// - `Some(Ok(()))` when `data` was accepted into the transport's FIFO queue immediately
    ///   without blocking or scheduling async tasks,
    /// - `Some(Err(err))` on immediate transport error (e.g., closed), or
    /// - `None` when the caller should fall back to the asynchronous [`Self::write`] path
    ///   (e.g., async network transports or temporarily contended/full local queues).
    fn try_write_fast(&self, _data: &[u8]) -> Option<Result<(), TransportError>> {
        None
    }

    /// Notifies the PTY or remote channel of a terminal grid dimension change.
    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError>;

    /// Gracefully terminates the session and releases OS / network resources.
    async fn close(&self) -> Result<(), TransportError>;

    /// Delivers a plugin-defined control command (such as an interactive auth or host-key
    /// verification response) to the active transport.
    fn send_control(&self, _control: TransportControl) -> Result<(), TransportError> {
        Err(TransportError::Unsupported(
            "control commands are not supported by this transport".to_string(),
        ))
    }

    /// Best-effort name of the currently active foreground child process when shell integration
    /// (OSC 133) is unavailable (e.g. local PTY running `cmd.exe` or vanilla shells).
    ///
    /// Returns `None` when the shell is idle at its prompt or for remote/abstract transports.
    fn foreground_process_name(&self) -> Option<String> {
        None
    }

    /// Best-effort current working directory of the underlying shell process when OSC 7 /
    /// OSC 9;9 shell integration is unavailable (e.g. Linux `/proc/<pid>/cwd`, macOS
    /// `proc_pidinfo(PROC_PIDVNODEPATHINFO)`).
    ///
    /// Returns `None` for remote/abstract transports or when unavailable.
    fn working_directory(&self) -> Option<String> {
        None
    }

    /// Resolved executable path or name of the spawned local shell (e.g. `"pwsh.exe"`,
    /// `"/bin/zsh"`), even when [`crate::LocalShellConfig::program`] was `None`.
    ///
    /// Returns `None` for remote/abstract transports or when unknown.
    fn resolved_shell_program(&self) -> Option<String> {
        None
    }
}
