//! Transport-agnostic live session manager owning the dedicated `"pawsh-io"` Tokio
//! runtime and per-session [`SessionWorkerHandle`]s.
//!
//! Core `pawsh-app` knows only [`LOCAL_TRANSPORT_ID`] (`"local"`) backed by
//! [`pawsh_term::LocalPtyTransport`]. Every non-local scheme (such as `"ssh"`) is resolved
//! dynamically through [`pawsh_plugin_api::PluginHost::transport_provider`].
//!
//! Supports lossless cross-window tab tear-off & adoption (`P0.6`) via [`Self::detach_session`]
//! and [`Self::adopt_session`]: each session's dirty notifier is wrapped behind a switchable
//! slot and its control events route through [`WorkspaceHubState`], so live PTY/SSH processes
//! keep running uninterrupted across window boundaries.

use crate::workspace_hub::WorkspaceHubState;
use parking_lot::RwLock;
use pawsh_core::{
    AmbiguousWidth, DesktopFramebuffer, DesktopLiveSettings, DesktopSession, DesktopSize,
    LOCAL_TRANSPORT_ID, SessionControlEvent, SessionId, SessionTarget, SessionTransport,
    TerminalSize, TransportControl, TransportError,
};
use pawsh_plugin_api::PluginHost;
use pawsh_term::LocalPtyTransport;
use pawsh_term::worker::{SessionWorkerHandle, WorkerConfig};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{Notify, mpsc};

/// Builds Pawsh's shared dedicated `"pawsh-io"` Tokio multi-threaded runtime.
///
/// Scales between 2 and 4 worker threads based on available CPU parallelism so concurrent
/// PTY read/write pumps, VTE workers, and background services (history, observers, power
/// monitor, plugins) never starve interactive terminal output or OSC query replies.
pub fn create_shared_io_runtime() -> anyhow::Result<Arc<Runtime>> {
    let worker_threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 4));
    let runtime = RuntimeBuilder::new_multi_thread()
        .worker_threads(worker_threads)
        .thread_name("pawsh-io")
        .enable_all()
        .build()?;
    Ok(Arc::new(runtime))
}

struct SessionEntry {
    worker: SessionWorkerHandle,
    dirty_slot: Arc<RwLock<Arc<Notify>>>,
}

struct DesktopSessionEntry {
    session: Arc<dyn DesktopSession>,
    control_pump: tokio::task::JoinHandle<()>,
}

/// Manages the dedicated Tokio I/O runtime, all active terminal [`SessionWorkerHandle`]s,
/// and all active graphical remote desktop [`DesktopSession`]s.
pub struct SessionManager {
    runtime: Arc<Runtime>,
    hub: Option<Arc<WorkspaceHubState>>,
    sessions: HashMap<SessionId, SessionEntry>,
    desktop_sessions: HashMap<SessionId, DesktopSessionEntry>,
    control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    auto_shell_integration: bool,
    terminal_term: String,
    terminfo_dir: Option<PathBuf>,
    word_separators: String,
    ambiguous_width: AmbiguousWidth,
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
                hub: None,
                sessions: HashMap::new(),
                desktop_sessions: HashMap::new(),
                control_tx,
                auto_shell_integration: true,
                terminal_term: pawsh_config::default_term(),
                terminfo_dir: None,
                word_separators: pawsh_config::default_word_separators(),
                ambiguous_width: AmbiguousWidth::Narrow,
            },
            control_rx,
        )
    }

    /// Creates a [`SessionManager`] wired into [`WorkspaceHubState`]'s dynamic control-event
    /// router so live sessions can transfer seamlessly between windows without dropping events.
    pub fn with_runtime_and_hub(
        runtime: Arc<Runtime>,
        hub: Arc<WorkspaceHubState>,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<(SessionId, SessionControlEvent)>,
    ) {
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        (
            Self {
                runtime,
                hub: Some(hub),
                sessions: HashMap::new(),
                desktop_sessions: HashMap::new(),
                control_tx,
                auto_shell_integration: true,
                terminal_term: pawsh_config::default_term(),
                terminfo_dir: None,
                word_separators: pawsh_config::default_word_separators(),
                ambiguous_width: AmbiguousWidth::Narrow,
            },
            control_rx,
        )
    }

    /// Updates whether newly spawned local PTY sessions use automatic zero-rc-edit shell
    /// integration injection (`terminal.shell_integration = "auto"`).
    pub fn set_auto_shell_integration(&mut self, enabled: bool) {
        self.auto_shell_integration = enabled;
    }

    /// Returns whether automatic zero-rc-edit shell integration injection is currently enabled.
    #[must_use]
    pub const fn auto_shell_integration(&self) -> bool {
        self.auto_shell_integration
    }

    /// Configures the default `TERM` environment variable for newly spawned local PTY sessions.
    pub fn set_terminal_term(&mut self, term: impl Into<String>) {
        self.terminal_term = pawsh_config::TerminalSettings::sanitize_term(&term.into());
    }

    /// Configures the `<config>/terminfo` directory prepended to `TERMINFO_DIRS` at PTY spawn.
    pub fn set_terminfo_dir(&mut self, dir: Option<PathBuf>) {
        self.terminfo_dir = dir;
    }

    /// Updates semantic double-click word separator characters across all live and future sessions.
    pub fn set_word_separators_all(&mut self, separators: impl Into<String>) {
        let next = separators.into();
        if self.word_separators == next {
            return;
        }
        self.word_separators = next;
        for entry in self.sessions.values() {
            entry.worker.set_word_separators(&self.word_separators);
        }
    }

    /// Updates Unicode East Asian Ambiguous width policy across all live and future sessions.
    pub fn set_ambiguous_width_all(&mut self, width: AmbiguousWidth) {
        if self.ambiguous_width == width {
            return;
        }
        self.ambiguous_width = width;
        for entry in self.sessions.values() {
            entry.worker.set_ambiguous_width(width);
        }
    }

    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.runtime
    }

    pub fn get(&self, session_id: SessionId) -> Option<&SessionWorkerHandle> {
        self.sessions.get(&session_id).map(|e| &e.worker)
    }

    /// Iterates over all live `(SessionId, &SessionWorkerHandle)` pairs owned by this window.
    pub fn handles(&self) -> impl Iterator<Item = (&SessionId, &SessionWorkerHandle)> {
        self.sessions.iter().map(|(id, e)| (id, &e.worker))
    }

    /// Returns `true` when `session_id` is backed by a graphical remote [`DesktopSession`].
    #[must_use]
    pub fn is_desktop_session(&self, session_id: SessionId) -> bool {
        self.desktop_sessions.contains_key(&session_id)
    }

    /// Returns the live graphical remote [`DesktopSession`] handle for `session_id`, if any.
    #[must_use]
    pub fn get_desktop(&self, session_id: SessionId) -> Option<&Arc<dyn DesktopSession>> {
        self.desktop_sessions.get(&session_id).map(|e| &e.session)
    }

    /// Spawns a plugin-provided graphical remote desktop session (`"vnc"`, `"vncs"`, `"rdp"`, ...)
    /// and wires its low-frequency [`SessionControlEvent`] stream into this window's control pump.
    #[tracing::instrument(
        skip_all,
        fields(session_id = %session_id, transport = %target.transport_id)
    )]
    pub fn spawn_desktop_session(
        &mut self,
        session_id: SessionId,
        target: &SessionTarget,
        initial_viewport: DesktopSize,
        plugin_host: &PluginHost,
        frame_notify: Arc<Notify>,
    ) -> Result<(Arc<dyn DesktopSession>, Arc<DesktopFramebuffer>), TransportError> {
        tracing::info!(
            %session_id,
            transport = %target.transport_id,
            label = %target.label,
            width = initial_viewport.width,
            height = initial_viewport.height,
            "spawning desktop session"
        );
        let provider = plugin_host
            .desktop_provider(&target.transport_id)
            .ok_or_else(|| {
                let err = TransportError::Other(format!(
                    "desktop transport '{}' is not available (enable its plugin in Preferences -> Plugins)",
                    target.transport_id
                ));
                tracing::error!(%session_id, transport = %target.transport_id, %err, "desktop transport provider unavailable");
                err
            })?;

        let mut boxed_session = provider.create_desktop_session(session_id, target).map_err(|err| {
            tracing::error!(%session_id, transport = %target.transport_id, %err, "failed to create desktop session");
            err
        })?;
        let streams = boxed_session.start(self.runtime.handle(), initial_viewport).map_err(|err| {
            tracing::error!(%session_id, transport = %target.transport_id, %err, "failed to start desktop session");
            err
        })?;
        streams.framebuffer.swap_notifier(frame_notify);

        let worker_control_tx = if let Some(ref hub) = self.hub {
            let hub_tx = hub.ensure_control_router(&self.runtime);
            hub.set_session_control_route(session_id, self.control_tx.clone());
            hub_tx
        } else {
            self.control_tx.clone()
        };

        let mut control_rx = streams.control_rx;
        let control_pump = self.runtime.spawn(async move {
            while let Some(ev) = control_rx.recv().await {
                if worker_control_tx.send((session_id, ev)).is_err() {
                    break;
                }
            }
        });

        let session: Arc<dyn DesktopSession> = Arc::from(boxed_session);
        let framebuffer = streams.framebuffer;
        if let Some(prev) = self.desktop_sessions.insert(
            session_id,
            DesktopSessionEntry {
                session: Arc::clone(&session),
                control_pump,
            },
        ) {
            prev.session.close();
            prev.control_pump.abort();
        }
        Ok((session, framebuffer))
    }

    /// Applies updated live runtime settings to an active graphical remote desktop session.
    pub fn update_desktop_live_settings(
        &self,
        session_id: SessionId,
        settings: DesktopLiveSettings,
    ) -> Result<(), TransportError> {
        let entry = self
            .desktop_sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        entry.session.update_live_settings(settings.clamped())
    }

    fn build_transport(
        session_id: SessionId,
        target: &SessionTarget,
        plugin_host: &PluginHost,
        auto_shell_integration: bool,
        terminal_term: &str,
        terminfo_dir: Option<&PathBuf>,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        if target.transport_id == LOCAL_TRANSPORT_ID {
            let local_cfg = target.as_local_config().unwrap_or_default();
            let mut transport = LocalPtyTransport::new_with_shell_integration(
                session_id,
                local_cfg,
                auto_shell_integration,
            )
            .with_default_term(terminal_term.to_string());
            if let Some(dir) = terminfo_dir {
                transport = transport.with_terminfo_dir(dir.clone());
            }
            Ok(Box::new(transport))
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
    ///
    /// Wraps `dirty_notify` inside a switchable slot so the session can later be detached and
    /// adopted by another window without killing the underlying PTY/SSH process.
    #[tracing::instrument(
        skip_all,
        fields(session_id = %session_id, transport = %target.transport_id)
    )]
    pub fn spawn_session(
        &mut self,
        session_id: SessionId,
        target: &SessionTarget,
        initial_size: TerminalSize,
        scrollback_lines: usize,
        plugin_host: &PluginHost,
        dirty_notify: Arc<Notify>,
    ) -> Result<SessionWorkerHandle, TransportError> {
        tracing::info!(
            %session_id,
            transport = %target.transport_id,
            label = %target.label,
            cols = initial_size.cols,
            rows = initial_size.rows,
            "spawning terminal session"
        );
        let transport = Self::build_transport(
            session_id,
            target,
            plugin_host,
            self.auto_shell_integration,
            &self.terminal_term,
            self.terminfo_dir.as_ref(),
        )
        .map_err(|err| {
            tracing::error!(%session_id, transport = %target.transport_id, %err, "failed to build session transport");
            err
        })?;

        let config = WorkerConfig {
            scrollback_lines,
            initial_size,
            ..WorkerConfig::default()
        };

        let dirty_slot = Arc::new(RwLock::new(dirty_notify));
        let slot_for_cb = Arc::clone(&dirty_slot);
        let on_frame_dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            slot_for_cb.read().notify_one();
        });

        let worker_control_tx = if let Some(ref hub) = self.hub {
            let hub_tx = hub.ensure_control_router(&self.runtime);
            hub.set_session_control_route(session_id, self.control_tx.clone());
            hub_tx
        } else {
            self.control_tx.clone()
        };

        let handle = SessionWorkerHandle::spawn(
            self.runtime.handle(),
            session_id,
            transport,
            config,
            plugin_host.hook_mask().raw_atomic().clone(),
            on_frame_dirty,
            worker_control_tx,
        );
        handle.set_word_separators(&self.word_separators);
        handle.set_ambiguous_width(self.ambiguous_width);

        self.sessions.insert(
            session_id,
            SessionEntry {
                worker: handle.clone(),
                dirty_slot,
            },
        );
        Ok(handle)
    }

    /// Detaches a live session from this window WITHOUT terminating its worker or transport,
    /// returning `(worker, dirty_slot)` ready for adoption by another Pawsh window (`P0.6`).
    #[tracing::instrument(skip_all, fields(session_id = %session_id))]
    pub fn detach_session(
        &mut self,
        session_id: SessionId,
    ) -> Option<(SessionWorkerHandle, Arc<RwLock<Arc<Notify>>>)> {
        let detached = self
            .sessions
            .remove(&session_id)
            .map(|entry| (entry.worker, entry.dirty_slot));
        if detached.is_some() {
            tracing::info!(%session_id, "detached session for cross-window transfer");
        }
        detached
    }

    /// Adopts a live detached session into this window, swapping its dirty notifier to
    /// `new_dirty_notify` and re-routing future control events to this window's control pump.
    #[tracing::instrument(skip_all, fields(session_id = %session_id))]
    pub fn adopt_session(
        &mut self,
        session_id: SessionId,
        worker: SessionWorkerHandle,
        dirty_slot: Arc<RwLock<Arc<Notify>>>,
        new_dirty_notify: Arc<Notify>,
    ) {
        *dirty_slot.write() = new_dirty_notify;
        if let Some(ref hub) = self.hub {
            hub.set_session_control_route(session_id, self.control_tx.clone());
        }
        self.sessions
            .insert(session_id, SessionEntry { worker, dirty_slot });
        tracing::info!(%session_id, "adopted detached session into window");
    }

    /// Hot-swaps the underlying [`SessionTransport`] for an existing live or parked worker
    /// without losing any terminal scrollback, screen grid, CWD, or OSC 133 command blocks.
    #[tracing::instrument(
        skip_all,
        fields(session_id = %session_id, transport = %target.transport_id)
    )]
    pub fn replace_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
        plugin_host: &PluginHost,
    ) -> Result<(), TransportError> {
        tracing::info!(%session_id, transport = %target.transport_id, "replacing session transport");
        let entry = self
            .sessions
            .get(&session_id)
            .ok_or(TransportError::Closed)?;
        let transport = Self::build_transport(
            session_id,
            target,
            plugin_host,
            self.auto_shell_integration,
            &self.terminal_term,
            self.terminfo_dir.as_ref(),
        )
        .map_err(|err| {
            tracing::error!(%session_id, transport = %target.transport_id, %err, "failed to build replacement transport");
            err
        })?;
        entry.worker.replace_transport(transport).map_err(|err| {
            tracing::error!(%session_id, transport = %target.transport_id, %err, "failed to send replacement transport");
            err
        })
    }

    /// Broadcasts a [`TransportControl`] signal (e.g. `CONTROL_SYSTEM_WAKE` or
    /// `CONTROL_NETWORK_CHANGED`) to every active session transport (terminal and desktop).
    pub fn broadcast_control_all(&self, control: &TransportControl) {
        for entry in self.sessions.values() {
            let _ = entry.worker.send_control(control.clone());
        }
        for entry in self.desktop_sessions.values() {
            let _ = entry.session.send_control(control.clone());
        }
    }

    /// Writes raw bytes asynchronously to `session_id`.
    pub fn write_bytes(&self, session_id: SessionId, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let Some(entry) = self.sessions.get(&session_id) {
            entry.worker.write_bytes(bytes);
        }
    }

    /// Forwards an opaque plugin control message (e.g. auth/host-key/TLS cert response) to a
    /// terminal transport or graphical remote desktop session.
    pub fn send_control(
        &self,
        session_id: SessionId,
        control: TransportControl,
    ) -> Result<(), TransportError> {
        if let Some(entry) = self.sessions.get(&session_id) {
            return entry.worker.send_control(control);
        }
        if let Some(entry) = self.desktop_sessions.get(&session_id) {
            return entry.session.send_control(control);
        }
        Err(TransportError::Closed)
    }

    /// Updates scrollback capacity across all live session engines.
    pub fn set_scrollback_all(&self, scrollback_lines: usize) {
        for entry in self.sessions.values() {
            entry.worker.with_engine(|engine| {
                engine.set_scrollback_capacity(scrollback_lines);
            });
        }
    }

    /// Closes a single session (terminal or graphical remote desktop) and stops its worker cleanly.
    pub fn close_session(&mut self, session_id: SessionId) {
        if let Some(ref hub) = self.hub {
            hub.remove_session_control_route(session_id);
        }
        let had_terminal = if let Some(entry) = self.sessions.remove(&session_id) {
            entry.worker.close();
            true
        } else {
            false
        };
        let had_desktop = if let Some(entry) = self.desktop_sessions.remove(&session_id) {
            entry.session.close();
            entry.control_pump.abort();
            true
        } else {
            false
        };
        if had_terminal || had_desktop {
            tracing::info!(%session_id, desktop = had_desktop, "closed session");
        }
    }

    /// Gracefully closes all active sessions (invoked on application exit or drop).
    pub fn close_all(&mut self) {
        let terminal_sessions = self.sessions.len();
        let desktop_sessions = self.desktop_sessions.len();
        if terminal_sessions > 0 || desktop_sessions > 0 {
            tracing::info!(
                terminal_sessions,
                desktop_sessions,
                "closing all window sessions"
            );
        }
        let drained: Vec<(SessionId, SessionEntry)> = self.sessions.drain().collect();
        for (sid, entry) in drained {
            if let Some(ref hub) = self.hub {
                hub.remove_session_control_route(sid);
            }
            entry.worker.close();
        }
        let drained_desktop: Vec<(SessionId, DesktopSessionEntry)> =
            self.desktop_sessions.drain().collect();
        for (sid, entry) in drained_desktop {
            if let Some(ref hub) = self.hub {
                hub.remove_session_control_route(sid);
            }
            entry.session.close();
            entry.control_pump.abort();
        }
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.close_all();
    }
}
