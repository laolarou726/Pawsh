use crate::id::SessionId;
use crate::session::{AuthResponse, ConnectionTarget, HostKeyDecision, SessionEvent};
use crate::terminal::TerminalSize;
use async_trait::async_trait;
use thiserror::Error;
use tokio::sync::mpsc;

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

/// Unified asynchronous transport abstraction shared by local PTY shells (`pawsh-term`)
/// and pure-Rust SSH connections (`pawsh-ssh`).
///
/// Lifecycle:
/// 1. Construct the concrete transport (`LocalPtyTransport` or `SshTransport`).
/// 2. Call [`SessionTransport::start`] with the initial [`TerminalSize`] to obtain an
///    unbounded receiver of [`SessionEvent`]s.
/// 3. Wrap the transport in `Arc<dyn SessionTransport>` and drive `write`, `resize`,
///    `respond_host_key`, `respond_auth`, and `close` concurrently from UI/session tasks.
#[async_trait]
pub trait SessionTransport: Send + Sync {
    /// Stable identifier for this session.
    fn session_id(&self) -> SessionId;

    /// Connection target metadata (local shell or SSH profile).
    fn target(&self) -> &ConnectionTarget;

    /// Spawns or connects the underlying transport and begins streaming [`SessionEvent`]s.
    async fn start(
        &mut self,
        initial_size: TerminalSize,
    ) -> Result<mpsc::UnboundedReceiver<SessionEvent>, TransportError>;

    /// Sends raw UTF-8/VT input bytes to the remote shell or local PTY.
    async fn write(&self, data: &[u8]) -> Result<(), TransportError>;

    /// Notifies the PTY or SSH channel of a terminal grid dimension change.
    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError>;

    /// Gracefully terminates the session and releases OS / network resources.
    async fn close(&self) -> Result<(), TransportError>;

    /// Delivers the user's answer to a [`crate::HostKeyPrompt`] emitted via [`SessionEvent::HostKeyChallenge`].
    fn respond_host_key(
        &self,
        _request_id: u64,
        _decision: HostKeyDecision,
    ) -> Result<(), TransportError> {
        Err(TransportError::Unsupported(
            "host key verification is not supported by this transport".to_string(),
        ))
    }

    /// Delivers the user's credentials for an [`crate::AuthPrompt`] emitted via [`SessionEvent::AuthChallenge`].
    fn respond_auth(
        &self,
        _request_id: u64,
        _response: AuthResponse,
    ) -> Result<(), TransportError> {
        Err(TransportError::Unsupported(
            "interactive authentication is not supported by this transport".to_string(),
        ))
    }
}
