//! Transport-agnostic live session manager owning the dedicated `"pawsh-io"` Tokio
//! runtime and per-session [`SessionWorkerHandle`]s.
//!
//! Core `pawsh-app` knows only [`LOCAL_TRANSPORT_ID`] (`"local"`) backed by
//! [`pawsh_term::LocalPtyTransport`]. Every non-local scheme (such as `"ssh"`) is resolved
//! dynamically through [`pawsh_plugin_api::PluginHost::transport_provider`].

use pawsh_core::{
    LOCAL_TRANSPORT_ID, SessionControlEvent, SessionId, SessionTarget, SessionTransport,
    TerminalSize, TransportControl, TransportError,
};
use pawsh_plugin_api::PluginHost;
use pawsh_term::LocalPtyTransport;
use pawsh_term::worker::{SessionWorkerHandle, WorkerConfig};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::mpsc;

/// Builds Pawsh's shared dedicated `"pawsh-io"` Tokio multi-threaded runtime.
pub fn create_shared_io_runtime() -> anyhow::Result<Arc<Runtime>> {
    let runtime = RuntimeBuilder::new_multi_thread()
        .worker_threads(2)
        .thread_name("pawsh-io")
        .enable_all()
        .build()?;
    Ok(Arc::new(runtime))
}

/// Manages the dedicated Tokio I/O runtime and all active [`SessionWorkerHandle`]s.
pub struct SessionManager {
    runtime: Arc<Runtime>,
    sessions: HashMap<SessionId, SessionWorkerHandle>,
    control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
}

impl SessionManager {
    /// Creates a new [`SessionManager`] backed by a dedicated `"pawsh-io"` Tokio runtime
    /// and returns the unified low-frequency control event receiver for the workbench.
    pub fn new() -> anyhow::Result<(
        Self,
        mpsc::UnboundedReceiver<(SessionId, SessionControlEvent)>,
    )> {
        let runtime = create_shared_io_runtime()?;
        Ok(Self::with_runtime(runtime))
    }

    /// Creates a [`SessionManager`] reusing an existing process-wide `"pawsh-io"` Tokio runtime
    /// so secondary windows never spawn redundant I/O thread pools.
    pub fn with_runtime(
        runtime: Arc<Runtime>,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<(SessionId, SessionControlEvent)>,
    ) {
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        (
            Self {
                runtime,
                sessions: HashMap::new(),
                control_tx,
            },
            control_rx,
        )
    }

    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.runtime
    }

    pub fn get(&self, session_id: SessionId) -> Option<&SessionWorkerHandle> {
        self.sessions.get(&session_id)
    }

    /// Iterates over all live `(SessionId, &SessionWorkerHandle)` pairs owned by this window.
    pub fn handles(&self) -> impl Iterator<Item = (&SessionId, &SessionWorkerHandle)> {
        self.sessions.iter()
    }

    fn build_transport(
        session_id: SessionId,
        target: &SessionTarget,
        plugin_host: &PluginHost,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        if target.transport_id == LOCAL_TRANSPORT_ID {
            let local_cfg = target.as_local_config().unwrap_or_default();
            Ok(Box::new(LocalPtyTransport::new(session_id, local_cfg)))
        } else {
            let provider = plugin_host
                .transport_provider(&target.transport_id)
                .ok_or_else(|| {
                    TransportError::Other(format!(
                        "transport '{}' is not available (enable its plugin in Preferences -> Plugins)",
                        target.transport_id
                    ))
                })?;
            provider.create_transport(session_id, target)
        }
    }

    /// Spawns a local PTY or plugin-provided transport inside a background [`SessionWorkerHandle`].
    pub fn spawn_session(
        &mut self,
        session_id: SessionId,
        target: &SessionTarget,
        initial_size: TerminalSize,
        scrollback_lines: usize,
        plugin_host: &PluginHost,
        on_frame_dirty: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<SessionWorkerHandle, TransportError> {
        let transport = Self::build_transport(session_id, target, plugin_host)?;

        let config = WorkerConfig {
            scrollback_lines,
            initial_size,
            ..WorkerConfig::default()
        };

        let handle = SessionWorkerHandle::spawn(
            self.runtime.handle(),
            session_id,
            transport,
            config,
            plugin_host.hook_mask().raw_atomic().clone(),
            on_frame_dirty,
            self.control_tx.clone(),
        );

        self.sessions.insert(session_id, handle.clone());
        Ok(handle)
    }

    /// Hot-swaps the underlying [`SessionTransport`] for an existing live or parked worker
    /// without losing any terminal scrollback, screen grid, CWD, or OSC 133 command blocks.
    pub fn replace_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
        plugin_host: &PluginHost,
    ) -> Result<(), TransportError> {
        let handle = self
            .sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        let transport = Self::build_transport(session_id, target, plugin_host)?;
        handle.replace_transport(transport)
    }

    /// Broadcasts a [`TransportControl`] signal (e.g. `CONTROL_SYSTEM_WAKE` or
    /// `CONTROL_NETWORK_CHANGED`) to every active session transport.
    pub fn broadcast_control_all(&self, control: &TransportControl) {
        for handle in self.sessions.values() {
            let _ = handle.send_control(control.clone());
        }
    }

    /// Writes raw bytes asynchronously to `session_id`.
    pub fn write_bytes(&self, session_id: SessionId, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(handle) = self.sessions.get(&session_id) {
            handle.write_bytes(bytes);
        }
    }

    /// Forwards an opaque plugin control message (e.g. auth/host-key response) to a transport.
    pub fn send_control(
        &self,
        session_id: SessionId,
        control: TransportControl,
    ) -> Result<(), TransportError> {
        let handle = self
            .sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        handle.send_control(control)
    }

    /// Updates scrollback capacity across all live session engines.
    pub fn set_scrollback_all(&self, scrollback_lines: usize) {
        for handle in self.sessions.values() {
            handle.with_engine(|engine| {
                engine.set_scrollback_capacity(scrollback_lines);
            });
        }
    }

    /// Closes a single session and stops its background worker/transport cleanly.
    pub fn close_session(&mut self, session_id: SessionId) {
        if let Some(handle) = self.sessions.remove(&session_id) {
            handle.close();
        }
    }

    /// Gracefully closes all active sessions (invoked on application exit or drop).
    pub fn close_all(&mut self) {
        let drained: Vec<SessionWorkerHandle> = self.sessions.drain().map(|(_, h)| h).collect();
        for handle in drained {
            handle.close();
        }
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.close_all();
    }
}
