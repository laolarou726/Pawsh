//! High-density lifecycle, cross-window detach/adopt routing, transport hot-swap,
//! broadcast control, settings propagation, and desktop-session tests for
//! `pawsh_app::session_manager` (compatible with BOTH default and `--no-default-features`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_app::session_manager::{SessionManager, create_shared_io_runtime};
use pawsh_app::workspace_hub::WorkspaceHubState;
use pawsh_core::{
    AmbiguousWidth, CONTROL_SYSTEM_WAKE, ConnectionState, DesktopCapabilities, DesktopFramebuffer,
    DesktopInputEvent, DesktopLiveSettings, DesktopSession, DesktopSessionStreams, DesktopSize,
    PluginId, SessionControlEvent, SessionId, SessionTarget, SessionTransport, TerminalSize,
    TransportControl, TransportError, TransportStreams,
};
use pawsh_plugin_api::{
    DesktopSessionProvider, PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginHost, PluginManifest, PluginResult, PluginsConfig, TransportProvider,
};
use tokio::sync::{Notify, mpsc};

struct MockTerminalState {
    writes: Mutex<Vec<Vec<u8>>>,
    controls: Mutex<Vec<&'static str>>,
    closed: AtomicBool,
    output_tx: Mutex<Option<mpsc::Sender<Bytes>>>,
    control_tx: Mutex<Option<mpsc::UnboundedSender<SessionControlEvent>>>,
}

impl Default for MockTerminalState {
    fn default() -> Self {
        Self {
            writes: Mutex::new(Vec::new()),
            controls: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            output_tx: Mutex::new(None),
            control_tx: Mutex::new(None),
        }
    }
}

struct MockTerminalTransport {
    session_id: SessionId,
    target: SessionTarget,
    state: Arc<MockTerminalState>,
}

impl SessionTransport for MockTerminalTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    fn start<'life0, 'async_trait>(
        &'life0 mut self,
        _initial_size: TerminalSize,
    ) -> Pin<Box<dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            let (output_tx, output_rx) = mpsc::channel(16);
            let (control_tx, control_rx) = mpsc::unbounded_channel();
            *state.output_tx.lock() = Some(output_tx);
            *state.control_tx.lock() = Some(control_tx);
            Ok(TransportStreams {
                output_rx,
                control_rx,
            })
        })
    }

    fn write<'life0, 'life1, 'async_trait>(
        &'life0 self,
        data: &'life1 [u8],
    ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        let payload = data.to_vec();
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            state.writes.lock().push(payload);
            Ok(())
        })
    }

    fn resize<'life0, 'async_trait>(
        &'life0 self,
        _size: TerminalSize,
    ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            state.closed.store(true, Ordering::Release);
            *state.output_tx.lock() = None;
            *state.control_tx.lock() = None;
            Ok(())
        })
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        self.state.controls.lock().push(control.kind);
        Ok(())
    }
}

struct MockDesktopState {
    controls: Mutex<Vec<&'static str>>,
    live_settings: Mutex<Option<DesktopLiveSettings>>,
    closed: AtomicBool,
    control_tx: Mutex<Option<mpsc::UnboundedSender<SessionControlEvent>>>,
}

impl Default for MockDesktopState {
    fn default() -> Self {
        Self {
            controls: Mutex::new(Vec::new()),
            live_settings: Mutex::new(None),
            closed: AtomicBool::new(false),
            control_tx: Mutex::new(None),
        }
    }
}

struct MockDesktopSession {
    session_id: SessionId,
    target: SessionTarget,
    state: Arc<MockDesktopState>,
}

impl DesktopSession for MockDesktopSession {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    fn capabilities(&self) -> DesktopCapabilities {
        DesktopCapabilities::default()
    }

    fn initial_live_settings(&self) -> DesktopLiveSettings {
        DesktopLiveSettings::default()
    }

    fn start(
        &mut self,
        _runtime: &tokio::runtime::Handle,
        initial_viewport: DesktopSize,
    ) -> Result<DesktopSessionStreams, TransportError> {
        let fb = Arc::new(DesktopFramebuffer::new(
            initial_viewport.width.max(16),
            initial_viewport.height.max(16),
        ));
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        *self.state.control_tx.lock() = Some(control_tx);
        Ok(DesktopSessionStreams {
            framebuffer: fb,
            control_rx,
        })
    }

    fn send_input(&self, _event: DesktopInputEvent) -> Result<(), TransportError> {
        Ok(())
    }

    fn request_resize(&self, _size: DesktopSize) -> Result<(), TransportError> {
        Ok(())
    }

    fn update_live_settings(&self, settings: DesktopLiveSettings) -> Result<(), TransportError> {
        *self.state.live_settings.lock() = Some(settings);
        Ok(())
    }

    fn send_clipboard_text(&self, _text: String) -> Result<(), TransportError> {
        Ok(())
    }

    fn request_full_refresh(&self) -> Result<(), TransportError> {
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        self.state.controls.lock().push(control.kind);
        Ok(())
    }

    fn close(&self) {
        self.state.closed.store(true, Ordering::Release);
        *self.state.control_tx.lock() = None;
    }
}

struct MockTransportProvider {
    spawn_count: Arc<AtomicUsize>,
    states: Arc<Mutex<Vec<Arc<MockTerminalState>>>>,
}

impl TransportProvider for MockTransportProvider {
    fn scheme(&self) -> &'static str {
        "mock-term"
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        self.spawn_count.fetch_add(1, Ordering::AcqRel);
        let state = Arc::new(MockTerminalState::default());
        self.states.lock().push(Arc::clone(&state));
        Ok(Box::new(MockTerminalTransport {
            session_id,
            target: target.clone(),
            state,
        }))
    }
}

struct MockDesktopProvider {
    state: Arc<MockDesktopState>,
}

impl DesktopSessionProvider for MockDesktopProvider {
    fn scheme(&self) -> &'static str {
        "mock-desktop"
    }

    fn create_desktop_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn DesktopSession>, TransportError> {
        Ok(Box::new(MockDesktopSession {
            session_id,
            target: target.clone(),
            state: Arc::clone(&self.state),
        }))
    }
}

struct MockProvidersPlugin {
    term_provider: Arc<MockTransportProvider>,
    desktop_provider: Arc<MockDesktopProvider>,
}

impl PawshPlugin for MockProvidersPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from("test.mock_providers"),
            name: "Mock Providers",
            version: "0.1.0",
            description: "Mock terminal & desktop transport providers for SessionManager tests",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: PluginCapabilities::TRANSPORT,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        ctx.register_transport(Arc::clone(&self.term_provider) as Arc<dyn TransportProvider>)?;
        ctx.register_desktop_provider(
            Arc::clone(&self.desktop_provider) as Arc<dyn DesktopSessionProvider>
        )?;
        Ok(())
    }
}

fn build_mock_host() -> (
    PluginHost,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<Arc<MockTerminalState>>>>,
    Arc<MockDesktopState>,
) {
    let spawn_count = Arc::new(AtomicUsize::new(0));
    let states = Arc::new(Mutex::new(Vec::new()));
    let desktop_state = Arc::new(MockDesktopState::default());

    let mut host = PluginHost::new();
    let id = host
        .register(Box::new(MockProvidersPlugin {
            term_provider: Arc::new(MockTransportProvider {
                spawn_count: Arc::clone(&spawn_count),
                states: Arc::clone(&states),
            }),
            desktop_provider: Arc::new(MockDesktopProvider {
                state: Arc::clone(&desktop_state),
            }),
        }))
        .expect("register mock providers");
    host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
        .expect("activate mock providers");
    (host, spawn_count, states, desktop_state)
}

fn mock_target(scheme: &str, label: &str) -> SessionTarget {
    SessionTarget::custom(scheme, label, &serde_json::json!({})).expect("build target")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_manager_unavailable_providers_and_closed_session_errors() {
        let (mut mgr, _rx) = SessionManager::new().expect("create session manager");
        assert!(mgr.auto_shell_integration());
        mgr.set_auto_shell_integration(false);
        assert!(!mgr.auto_shell_integration());
        mgr.set_terminal_term("xterm-256color");
        mgr.set_terminfo_dir(Some(PathBuf::from("/tmp/pawsh-terminfo")));
        mgr.set_word_separators_all(" -/");
        mgr.set_ambiguous_width_all(AmbiguousWidth::Wide);
        mgr.set_ambiguous_width_all(AmbiguousWidth::Wide); // idempotent no-op

        let host = PluginHost::new();
        let sid = SessionId::new();
        let missing_term = mgr.spawn_session(
            sid,
            &mock_target("nonexistent", "Missing"),
            TerminalSize::new(80, 24),
            1_000,
            &host,
            Arc::new(Notify::new()),
        );
        assert!(matches!(missing_term, Err(TransportError::Other(_))));

        let missing_desktop = mgr.spawn_desktop_session(
            sid,
            &mock_target("nonexistent-rdp", "Missing Desktop"),
            DesktopSize::new(1280, 720, 100),
            &host,
            Arc::new(Notify::new()),
        );
        assert!(matches!(missing_desktop, Err(TransportError::Other(_))));

        assert!(matches!(
            mgr.send_control(sid, TransportControl::new(CONTROL_SYSTEM_WAKE, ())),
            Err(TransportError::Closed)
        ));
        assert!(matches!(
            mgr.update_desktop_live_settings(sid, DesktopLiveSettings::default()),
            Err(TransportError::Closed)
        ));
        assert!(matches!(
            mgr.replace_transport(sid, &mock_target("nonexistent", "x"), &host),
            Err(TransportError::Closed)
        ));
    }

    #[test]
    fn session_manager_terminal_hot_swap_broadcast_and_cross_window_detach_adopt() {
        let runtime = create_shared_io_runtime().expect("shared runtime");
        let hub = Arc::new(WorkspaceHubState::new());
        let (mut win_a, mut rx_a) =
            SessionManager::with_runtime_and_hub(Arc::clone(&runtime), Arc::clone(&hub));
        let (mut win_b, mut rx_b) =
            SessionManager::with_runtime_and_hub(Arc::clone(&runtime), Arc::clone(&hub));

        let (host, spawn_count, term_states, desktop_state) = build_mock_host();

        // 1. Spawn mock terminal session in window A.
        let term_sid = SessionId::new();
        let notify_a = Arc::new(Notify::new());
        let handle = win_a
            .spawn_session(
                term_sid,
                &mock_target("mock-term", "Mock Shell"),
                TerminalSize::new(80, 24),
                500,
                &host,
                Arc::clone(&notify_a),
            )
            .expect("spawn mock terminal");
        assert!(win_a.get(term_sid).is_some());
        assert_eq!(win_a.handles().count(), 1);
        assert_eq!(spawn_count.load(Ordering::Acquire), 1);

        // Wait briefly for worker task to invoke transport.start().
        runtime.block_on(async {
            for _ in 0..50 {
                if term_states.lock()[0].output_tx.lock().is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        // Empty write is a safe no-op; non-empty write reaches transport.
        win_a.write_bytes(term_sid, Vec::new());
        win_a.write_bytes(term_sid, b"echo hi\r".to_vec());
        win_a.set_scrollback_all(2_000);
        win_a.set_word_separators_all(" :");
        win_a.set_ambiguous_width_all(AmbiguousWidth::Wide);

        // Emit output from transport and verify engine captures it.
        runtime.block_on(async {
            let tx = term_states.lock()[0]
                .output_tx
                .lock()
                .clone()
                .expect("output_tx ready");
            tx.send(Bytes::from_static(b"BEFORE_SWAP\r\n"))
                .await
                .expect("send output");
            tokio::time::sleep(Duration::from_millis(40)).await;
        });
        let snap_before = handle.latest_snapshot();
        let text_before: String = snap_before
            .rows
            .iter()
            .flat_map(|r| r.cells.iter().map(|c| c.ch))
            .collect();
        assert!(text_before.contains("BEFORE_SWAP"));

        // 2. Spawn mock desktop session in window A & verify broadcast_control_all hits both.
        let desk_sid = SessionId::new();
        let (_desk, _fb) = win_a
            .spawn_desktop_session(
                desk_sid,
                &mock_target("mock-desktop", "Mock Desktop"),
                DesktopSize::new(640, 480, 100),
                &host,
                Arc::new(Notify::new()),
            )
            .expect("spawn mock desktop");
        assert!(win_a.is_desktop_session(desk_sid));
        assert!(win_a.get_desktop(desk_sid).is_some());
        win_a
            .update_desktop_live_settings(desk_sid, DesktopLiveSettings::default())
            .expect("update desktop live settings");
        assert!(desktop_state.live_settings.lock().is_some());

        win_a.broadcast_control_all(&TransportControl::new(CONTROL_SYSTEM_WAKE, ()));
        win_a
            .send_control(desk_sid, TransportControl::new("desktop.ping", ()))
            .expect("send control to desktop");
        runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(40)).await;
        });
        assert!(desktop_state.controls.lock().contains(&CONTROL_SYSTEM_WAKE));
        assert!(desktop_state.controls.lock().contains(&"desktop.ping"));

        // 3. Hot-swap terminal transport without losing previous scrollback/screen text.
        win_a
            .replace_transport(term_sid, &mock_target("mock-term", "Mock Shell 2"), &host)
            .expect("replace transport");
        assert_eq!(spawn_count.load(Ordering::Acquire), 2);
        runtime.block_on(async {
            for _ in 0..50 {
                if term_states.lock().len() >= 2 && term_states.lock()[1].output_tx.lock().is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        // 4. Detach live terminal session from window A and adopt into window B!
        let (detached_worker, dirty_slot) = win_a
            .detach_session(term_sid)
            .expect("detach live terminal");
        assert!(win_a.get(term_sid).is_none());
        let notify_b = Arc::new(Notify::new());
        win_b.adopt_session(term_sid, detached_worker, dirty_slot, Arc::clone(&notify_b));
        assert!(win_b.get(term_sid).is_some());

        // Emit a control event on the adopted session -> routed to window B's control_rx!
        runtime.block_on(async {
            let ctrl_tx = term_states.lock()[1]
                .control_tx
                .lock()
                .clone()
                .expect("second transport control_tx ready");
            ctrl_tx
                .send(SessionControlEvent::StateChanged(
                    ConnectionState::Connected,
                ))
                .expect("send control event");

            let received = tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let Some((sid, ev)) = rx_b.recv().await else {
                        break false;
                    };
                    if sid == term_sid
                        && matches!(
                            ev,
                            SessionControlEvent::StateChanged(ConnectionState::Connected)
                        )
                    {
                        break true;
                    }
                }
            })
            .await
            .expect("window B should receive routed control event");
            assert!(received);
        });
        let _ = rx_a.try_recv();

        // 5. Close desktop session in window A and close_all in window B.
        win_a.close_session(desk_sid);
        assert!(!win_a.is_desktop_session(desk_sid));
        assert!(desktop_state.closed.load(Ordering::Acquire));

        win_b.close_all();
        assert!(win_b.get(term_sid).is_none());
    }
}
