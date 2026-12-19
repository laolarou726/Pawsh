//! Live session lifecycle coordinator bridging Tokio-driven transports (`LocalPtyTransport`,
//! `SshTransport`) and `TerminalEngine` instances with GPUI's foreground render loop.

use parking_lot::Mutex;
use pawsh_core::{
    AuthResponse, ConnectionTarget, HostKeyDecision, SessionEvent, SessionId, SessionTransport,
    TerminalInputEvent, TerminalSize, TerminalSnapshot, TransportError,
};
use pawsh_ssh::{KnownHostsStore, SshTransport};
use pawsh_term::{LocalPtyTransport, TerminalEngine};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::mpsc;

/// Active runtime handles for a single terminal or SSH session.
pub struct LiveSession {
    pub id: SessionId,
    pub engine: Arc<Mutex<TerminalEngine>>,
    pub transport: Arc<dyn SessionTransport>,
    last_size: Mutex<TerminalSize>,
}

impl LiveSession {
    /// Returns the most recently committed grid dimensions for resize deduplication.
    pub fn last_size(&self) -> TerminalSize {
        *self.last_size.lock()
    }
}

/// Manages a dedicated multi-threaded Tokio runtime, all live terminal/SSH transports,
/// and their paired `TerminalEngine` state machines.
pub struct SessionManager {
    runtime: Arc<Runtime>,
    known_hosts: KnownHostsStore,
    sessions: HashMap<SessionId, Arc<LiveSession>>,
}

impl SessionManager {
    /// Creates a new [`SessionManager`] backed by a dedicated `"pawsh-io"` Tokio runtime.
    pub fn new() -> anyhow::Result<Self> {
        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .thread_name("pawsh-io")
            .enable_all()
            .build()?;
        Ok(Self {
            runtime: Arc::new(runtime),
            known_hosts: KnownHostsStore::default_store(),
            sessions: HashMap::new(),
        })
    }

    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.runtime
    }

    pub fn get(&self, session_id: SessionId) -> Option<Arc<LiveSession>> {
        self.sessions.get(&session_id).cloned()
    }

    /// Spawns either a [`LocalPtyTransport`] or [`SshTransport`], binds it to a fresh
    /// [`TerminalEngine`], and returns the live session handle plus its async event stream.
    pub fn spawn_session(
        &mut self,
        session_id: SessionId,
        target: ConnectionTarget,
        initial_size: TerminalSize,
        scrollback_lines: usize,
    ) -> Result<(Arc<LiveSession>, mpsc::UnboundedReceiver<SessionEvent>), TransportError> {
        let engine = Arc::new(Mutex::new(TerminalEngine::new(
            initial_size,
            scrollback_lines,
        )));

        let mut transport_box: Box<dyn SessionTransport> = match target {
            ConnectionTarget::LocalShell(cfg) => {
                Box::new(LocalPtyTransport::new(session_id, cfg))
            }
            ConnectionTarget::Ssh(profile) => Box::new(SshTransport::with_known_hosts(
                session_id,
                profile,
                self.known_hosts.clone(),
            )),
        };

        // Both LocalPtyTransport::start and SshTransport::start spawn background I/O tasks
        // and return immediately without blocking on network handshakes.
        let event_rx = self
            .runtime
            .block_on(transport_box.start(initial_size))?;

        let transport: Arc<dyn SessionTransport> = Arc::from(transport_box);
        let live = Arc::new(LiveSession {
            id: session_id,
            engine,
            transport,
            last_size: Mutex::new(initial_size),
        });

        self.sessions.insert(session_id, live.clone());
        Ok((live, event_rx))
    }

    /// Writes raw bytes to the session's underlying transport on the Tokio runtime.
    pub fn write_bytes(&self, session_id: SessionId, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let Some(live) = self.sessions.get(&session_id).cloned() else {
            return;
        };
        self.runtime.spawn(async move {
            if let Err(err) = live.transport.write(&bytes).await {
                tracing::debug!(%session_id, %err, "transport write failed");
            }
        });
    }

    /// Encodes a structured [`TerminalInputEvent`] via the session's [`TerminalEngine`],
    /// resets scrollback to bottom on keyboard/paste input, and writes bytes asynchronously.
    pub fn send_input(&self, session_id: SessionId, event: &TerminalInputEvent) -> Option<TerminalSnapshot> {
        let live = self.sessions.get(&session_id)?.clone();
        let (bytes, maybe_snap) = {
            let mut engine = live.engine.lock();
            let snap_after_scroll = match event {
                TerminalInputEvent::Key { .. }
                | TerminalInputEvent::Text(_)
                | TerminalInputEvent::Paste(_)
                | TerminalInputEvent::RawBytes(_) => {
                    if engine.display_offset() > 0 {
                        engine.scroll_to_bottom();
                        Some(engine.snapshot())
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let encoded = engine.encode_input(event);
            (encoded, snap_after_scroll)
        };

        if !bytes.is_empty() {
            self.runtime.spawn(async move {
                if let Err(err) = live.transport.write(&bytes).await {
                    tracing::debug!(%session_id, %err, "transport write failed");
                }
            });
        }
        maybe_snap
    }

    /// Deduplicated terminal resize: updates [`TerminalEngine`] immediately and forwards
    /// `TIOCSWINSZ` / SSH `window_change` asynchronously when dimensions actually changed.
    pub fn resize_session(
        &self,
        session_id: SessionId,
        new_size: TerminalSize,
    ) -> Option<TerminalSnapshot> {
        let live = self.sessions.get(&session_id)?.clone();
        {
            let mut prev = live.last_size.lock();
            if prev.cols == new_size.cols
                && prev.rows == new_size.rows
                && prev.cell_width_px == new_size.cell_width_px
                && prev.cell_height_px == new_size.cell_height_px
            {
                return None;
            }
            *prev = new_size;
        }

        let snap = {
            let mut engine = live.engine.lock();
            engine.resize(new_size);
            engine.snapshot()
        };

        self.runtime.spawn(async move {
            if let Err(err) = live.transport.resize(new_size).await {
                tracing::debug!(%session_id, %err, "transport resize failed");
            }
        });

        Some(snap)
    }

    /// Answers a pending SSH host-key verification prompt for `session_id`.
    pub fn respond_host_key(
        &self,
        session_id: SessionId,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Result<(), TransportError> {
        let live = self
            .sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        live.transport.respond_host_key(request_id, decision)
    }

    /// Answers a pending SSH interactive auth prompt for `session_id`.
    pub fn respond_auth(
        &self,
        session_id: SessionId,
        request_id: u64,
        response: AuthResponse,
    ) -> Result<(), TransportError> {
        let live = self
            .sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        live.transport.respond_auth(request_id, response)
    }

    /// Updates scrollback capacity across all active terminal engines live.
    pub fn set_scrollback_all(&self, scrollback_lines: usize) {
        for live in self.sessions.values() {
            live.engine.lock().set_scrollback_capacity(scrollback_lines);
        }
    }

    /// Closes a single session and releases its OS PTY / SSH socket cleanly.
    pub fn close_session(&mut self, session_id: SessionId) {
        if let Some(live) = self.sessions.remove(&session_id) {
            self.runtime.spawn(async move {
                let _ = live.transport.close().await;
            });
        }
    }

    /// Gracefully closes every active session (invoked on application shutdown).
    pub fn close_all(&mut self) {
        let drained: Vec<Arc<LiveSession>> = self.sessions.drain().map(|(_, s)| s).collect();
        if drained.is_empty() {
            return;
        }
        self.runtime.block_on(async move {
            for live in drained {
                let _ = live.transport.close().await;
            }
        });
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.close_all();
    }
}
