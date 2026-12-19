use async_trait::async_trait;
use pawsh_core::{
    ConnectionState, ConnectionTarget, LocalShellConfig, SessionEvent, SessionId, SessionTransport,
    TerminalSize, TransportError,
};
use tokio::sync::mpsc;

/// Cross-platform local PTY transport backed by `portable-pty`.
///
/// Phase 2 (`term-engine`) wires `portable_pty::native_pty_system()` reader/writer threads,
/// resize propagation, and clean child lifecycle shutdown behind this trait implementation.
pub struct LocalPtyTransport {
    session_id: SessionId,
    target: ConnectionTarget,
}

impl LocalPtyTransport {
    pub fn new(session_id: SessionId, config: LocalShellConfig) -> Self {
        Self {
            session_id,
            target: ConnectionTarget::LocalShell(config),
        }
    }

    /// Detects the platform's preferred interactive shell executable.
    pub fn default_shell_program() -> String {
        #[cfg(target_os = "windows")]
        {
            std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
        }
        #[cfg(not(target_os = "windows"))]
        {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string())
        }
    }
}

#[async_trait]
impl SessionTransport for LocalPtyTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &ConnectionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        _initial_size: TerminalSize,
    ) -> Result<mpsc::UnboundedReceiver<SessionEvent>, TransportError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = tx.send(SessionEvent::StateChanged(ConnectionState::Connected));
        Ok(rx)
    }

    async fn write(&self, _data: &[u8]) -> Result<(), TransportError> {
        Ok(())
    }

    async fn resize(&self, _size: TerminalSize) -> Result<(), TransportError> {
        Ok(())
    }

    async fn close(&self) -> Result<(), TransportError> {
        Ok(())
    }
}
