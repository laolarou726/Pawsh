//! Pure-Rust async [`SessionTransport`] implementation over `tokio::net::TcpStream`
//! supporting both RFC 854 Telnet (`telnet://`) and Raw TCP (`tcp://`) modes.

use crate::config::{
    LineEnding, LocalEchoMode, TCP_TRANSPORT_ID, TELNET_TRANSPORT_ID, TelnetProfile, TransportMode,
};
use crate::iac::{
    TelnetIacMachine, TelnetNegotiationState, escape_telnet_data, iac_ayt, iac_break, iac_nop,
};
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning, ConnectionState,
    ConnectionTechDetail, DEFAULT_OUTPUT_CHANNEL_CAPACITY, HexDumpFormatter, SessionConnectionInfo,
    SessionControlEvent, SessionId, SessionTarget, SessionTransport, TerminalSize,
    TransportControl, TransportError, TransportPluginEvent, TransportStreams,
};
use pawsh_plugin_api::TransportProvider;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Control kind string used for [`TelnetTransportControl`].
pub const TELNET_CONTROL_KIND: &str = "telnet.control";

/// Event kind string used for [`TelnetPluginEvent`].
pub const TELNET_EVENT_STATUS: &str = "telnet.status";

const TCP_READ_BUF_BYTES: usize = 8192;
const TCP_WRITE_QUEUE_CAPACITY: usize = 256;

/// Live runtime status published by [`TelnetTcpTransport`] to UI chrome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelnetSessionStatus {
    pub session_id: SessionId,
    pub mode: TransportMode,
    pub endpoint: String,
    pub local_echo: LocalEchoMode,
    pub effective_local_echo: bool,
    pub line_ending: LineEnding,
    pub hex_view: bool,
    pub negotiated: TelnetNegotiationState,
}

/// Plugin-defined events emitted by [`TelnetTcpTransport`] on [`SessionControlEvent::PluginEvent`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelnetPluginEvent {
    StatusUpdated(TelnetSessionStatus),
}

impl TelnetPluginEvent {
    pub fn into_plugin_event(
        self,
        session_id: SessionId,
        mode: TransportMode,
    ) -> TransportPluginEvent {
        TransportPluginEvent::new(mode.scheme(), session_id, TELNET_EVENT_STATUS, self)
    }

    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != TELNET_TRANSPORT_ID && event.transport_id != TCP_TRANSPORT_ID {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }
}

/// Live runtime control commands delivered via [`SessionTransport::send_control`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelnetTransportControl {
    SetLocalEcho(LocalEchoMode),
    CycleLocalEcho,
    SetLineEnding(LineEnding),
    CycleLineEnding,
    SetHexView(bool),
    ToggleHexView,
    SendRawHexBytes(Vec<u8>),
    SendBreak,
    SendAyt,
}

impl TelnetTransportControl {
    pub fn into_transport_control(self) -> TransportControl {
        TransportControl::new(TELNET_CONTROL_KIND, self)
    }

    pub fn from_transport_control(ctrl: &TransportControl) -> Option<&Self> {
        if ctrl.kind != TELNET_CONTROL_KIND {
            return None;
        }
        ctrl.downcast_ref::<Self>()
    }
}

struct RuntimeState {
    local_echo: LocalEchoMode,
    line_ending: LineEnding,
    hex_view: bool,
    hex_formatter: HexDumpFormatter,
    iac: TelnetIacMachine,
}

impl RuntimeState {
    fn new(profile: &TelnetProfile, initial_size: TerminalSize) -> Self {
        Self {
            local_echo: profile.local_echo,
            line_ending: profile.line_ending,
            hex_view: profile.hex_view,
            hex_formatter: HexDumpFormatter::new(),
            iac: TelnetIacMachine::new(
                profile.term_type.clone(),
                initial_size.cols,
                initial_size.rows,
            ),
        }
    }

    fn snapshot(&self, session_id: SessionId, profile: &TelnetProfile) -> TelnetSessionStatus {
        let negotiated = self.iac.negotiated();
        TelnetSessionStatus {
            session_id,
            mode: profile.mode,
            endpoint: profile.endpoint_string(),
            local_echo: self.local_echo,
            effective_local_echo: self
                .local_echo
                .is_effective(profile.mode, negotiated.remote_echo),
            line_ending: self.line_ending,
            hex_view: self.hex_view,
            negotiated,
        }
    }
}

#[allow(
    clippy::struct_field_names,
    reason = "explicit *_tx suffixes distinguish the four outbound and control channel senders"
)]
struct LiveHandles {
    write_tx: mpsc::Sender<Vec<u8>>,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    close_tx: watch::Sender<bool>,
}

/// Pure-Rust async [`SessionTransport`] for both RFC 854 Telnet and Raw TCP.
pub struct TelnetTcpTransport {
    session_id: SessionId,
    profile: TelnetProfile,
    target: SessionTarget,
    runtime: Arc<Mutex<RuntimeState>>,
    live: Mutex<Option<LiveHandles>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl TelnetTcpTransport {
    pub fn new(session_id: SessionId, profile: TelnetProfile) -> Self {
        let target = profile.to_session_target();
        let runtime = Arc::new(Mutex::new(RuntimeState::new(
            &profile,
            TerminalSize::new(80, 24),
        )));
        Self {
            session_id,
            profile,
            target,
            runtime,
            live: Mutex::new(None),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn status_snapshot(&self) -> TelnetSessionStatus {
        self.runtime.lock().snapshot(self.session_id, &self.profile)
    }

    fn emit_status(&self, control_tx: &mpsc::UnboundedSender<SessionControlEvent>) {
        let snap = self.status_snapshot();
        let conn_info = build_telnet_connection_info(&snap);
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(self.profile.mode.scheme(), self.session_id),
        ));
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            TelnetPluginEvent::StatusUpdated(snap)
                .into_plugin_event(self.session_id, self.profile.mode),
        ));
    }
}

fn build_telnet_connection_info(snap: &TelnetSessionStatus) -> SessionConnectionInfo {
    let is_telnet = snap.mode == TransportMode::Telnet;
    let protocol = if is_telnet { "Telnet" } else { "Raw TCP" };
    let mut details = vec![
        ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, protocol),
        ConnectionTechDetail::mono(ConnectionDetailKind::Endpoint, snap.endpoint.clone()),
        ConnectionTechDetail::text(ConnectionDetailKind::Cipher, "None (Plaintext)"),
    ];
    if is_telnet {
        let mut opts = Vec::new();
        if snap.negotiated.naws_enabled {
            opts.push("NAWS");
        }
        if snap.negotiated.local_sga || snap.negotiated.remote_sga {
            opts.push("SGA");
        }
        if snap.negotiated.remote_echo {
            opts.push("Remote Echo");
        }
        if snap.negotiated.local_binary || snap.negotiated.remote_binary {
            opts.push("Binary");
        }
        if snap.negotiated.ttype_enabled {
            opts.push("TTYPE");
        }
        if !opts.is_empty() {
            details.push(ConnectionTechDetail::mono(
                ConnectionDetailKind::Options,
                opts.join(", "),
            ));
        }
    }
    details.push(ConnectionTechDetail::mono(
        ConnectionDetailKind::LineEnding,
        snap.line_ending.label(),
    ));
    details.push(ConnectionTechDetail::text(
        ConnectionDetailKind::LocalEcho,
        if snap.effective_local_echo {
            "On"
        } else {
            "Off"
        },
    ));

    SessionConnectionInfo {
        protocol: protocol.to_string(),
        endpoint: snap.endpoint.clone(),
        security_level: ConnectionSecurityLevel::Insecure,
        key_exchange: Some(if is_telnet { "RFC 854" } else { "TCP" }.to_string()),
        cipher: Some("Plaintext".to_string()),
        mac: None,
        is_aead: false,
        host_key: None,
        warnings: vec![ConnectionSecurityWarning::PlaintextTransport],
        details,
    }
}

#[async_trait]
impl SessionTransport for TelnetTcpTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        initial_size: TerminalSize,
    ) -> Result<TransportStreams, TransportError> {
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "telnet/tcp transport already started".to_string(),
            ));
        }

        self.profile
            .validate()
            .map_err(|err| TransportError::ConnectionFailed(err.to_string()))?;

        // Seed IAC state machine with actual initial terminal dimensions
        {
            let mut rt = self.runtime.lock();
            rt.iac = TelnetIacMachine::new(
                self.profile.term_type.clone(),
                initial_size.cols,
                initial_size.rows,
            );
        }

        let endpoint = self.profile.endpoint_string();
        let timeout_dur = Duration::from_secs(self.profile.connect_timeout_secs.clamp(1, 300));
        let stream = match tokio::time::timeout(timeout_dur, TcpStream::connect(&endpoint)).await {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => {
                self.started.store(false, Ordering::Release);
                return Err(TransportError::ConnectionFailed(format!(
                    "failed to connect to {endpoint}: {err}"
                )));
            }
            Err(_) => {
                self.started.store(false, Ordering::Release);
                return Err(TransportError::ConnectionFailed(format!(
                    "connection to {endpoint} timed out after {}s",
                    timeout_dur.as_secs()
                )));
            }
        };

        let _ = stream.set_nodelay(true);
        let (mut tcp_read, mut tcp_write) = stream.into_split();

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let (write_tx, mut write_rx) = mpsc::channel::<Vec<u8>>(TCP_WRITE_QUEUE_CAPACITY);
        let (close_tx, close_rx) = watch::channel(false);

        // Proactive initial Telnet client option advertisements (WILL NAWS/TTYPE/SGA, DO SGA)
        if self.profile.mode == TransportMode::Telnet {
            let handshake = self.runtime.lock().iac.initial_handshake();
            if !handshake.is_empty() {
                let _ = write_tx.try_send(handshake);
            }
        }

        // Writer + optional Telnet `IAC NOP` keepalive task
        let closed_wr = Arc::clone(&self.closed);
        let mut close_rx_wr = close_rx.clone();
        let keepalive_secs = if self.profile.mode == TransportMode::Telnet {
            self.profile.keepalive_secs
        } else {
            0
        };
        let ctrl_wr = control_tx.clone();
        tokio::spawn(async move {
            let mut keepalive_timer = if keepalive_secs > 0 {
                let dur = Duration::from_secs(keepalive_secs);
                let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + dur, dur);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                Some(interval)
            } else {
                None
            };

            loop {
                tokio::select! {
                    biased;
                    _ = close_rx_wr.changed() => {
                        if *close_rx_wr.borrow() {
                            break;
                        }
                    }
                    maybe_data = write_rx.recv() => {
                        let Some(bytes) = maybe_data else {
                            break;
                        };
                        if let Err(err) = tcp_write.write_all(&bytes).await {
                            if !closed_wr.load(Ordering::Acquire) {
                                let _ = ctrl_wr.send(SessionControlEvent::Error(format!(
                                    "socket write error: {err}"
                                )));
                            }
                            break;
                        }
                    }
                    () = async {
                        if let Some(ref mut iv) = keepalive_timer {
                            iv.tick().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => {
                        if tcp_write.write_all(&iac_nop()).await.is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = tcp_write.shutdown().await;
        });

        // Reader + IAC state machine / Hex formatter task
        let session_id = self.session_id;
        let profile_rd = self.profile.clone();
        let runtime_rd = Arc::clone(&self.runtime);
        let closed_rd = Arc::clone(&self.closed);
        let write_tx_rd = write_tx.clone();
        let out_tx_rd = output_tx.clone();
        let ctrl_rd = control_tx.clone();
        let mut close_rx_rd = close_rx;
        tokio::spawn(async move {
            let mut buf = vec![0u8; TCP_READ_BUF_BYTES];
            let mut disconnect_reason: Option<String> = None;

            loop {
                let read_res = tokio::select! {
                    biased;
                    _ = close_rx_rd.changed() => {
                        if *close_rx_rd.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = tcp_read.read(&mut buf) => res,
                };

                match read_res {
                    Ok(0) => break,
                    Ok(n) => {
                        let raw = &buf[..n];
                        let (display_bytes, iac_responses, status_update) = {
                            let mut rt = runtime_rd.lock();
                            let (payload, responses, changed) = match profile_rd.mode {
                                TransportMode::Telnet => {
                                    let res = rt.iac.process_incoming(raw);
                                    (res.app_data, res.responses, res.state_changed)
                                }
                                TransportMode::RawTcp => (raw.to_vec(), Vec::new(), false),
                            };
                            let formatted = if payload.is_empty() {
                                Vec::new()
                            } else if rt.hex_view {
                                rt.hex_formatter.format_chunk_ansi(&payload)
                            } else {
                                payload
                            };
                            let status = changed.then(|| rt.snapshot(session_id, &profile_rd));
                            (formatted, responses, status)
                        };

                        if !iac_responses.is_empty()
                            && write_tx_rd.send(iac_responses).await.is_err()
                        {
                            break;
                        }
                        if let Some(status) = status_update {
                            let _ = ctrl_rd.send(SessionControlEvent::PluginEvent(
                                TelnetPluginEvent::StatusUpdated(status)
                                    .into_plugin_event(session_id, profile_rd.mode),
                            ));
                        }
                        if !display_bytes.is_empty()
                            && out_tx_rd.send(Bytes::from(display_bytes)).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(err) => {
                        if !closed_rd.load(Ordering::Acquire) {
                            tracing::error!(session_id = %session_id, error = %err, "telnet reader error");
                            disconnect_reason = Some(err.to_string());
                            let _ = ctrl_rd.send(SessionControlEvent::Error(err.to_string()));
                        }
                        break;
                    }
                }
            }

            tracing::info!(session_id = %session_id, reason = ?disconnect_reason, "telnet session disconnected");
            closed_rd.store(true, Ordering::Release);
            let _ = ctrl_rd.send(SessionControlEvent::Exited { code: Some(0) });
            let _ = ctrl_rd.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected {
                    reason: disconnect_reason,
                },
            ));
        });

        *self.live.lock() = Some(LiveHandles {
            write_tx,
            output_tx,
            control_tx: control_tx.clone(),
            close_tx,
        });
        self.closed.store(false, Ordering::Release);

        tracing::info!(
            session_id = %self.session_id,
            host = %self.profile.host,
            port = self.profile.port,
            "telnet session connected"
        );
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let _ = control_tx.send(SessionControlEvent::TitleChanged(
            self.profile.display_subtitle(),
        ));
        self.emit_status(&control_tx);

        Ok(TransportStreams {
            output_rx,
            control_rx,
        })
    }

    async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
        if data.is_empty() {
            return Ok(());
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }

        let (line_ending, effective_echo) = {
            let rt = self.runtime.lock();
            (
                rt.line_ending,
                rt.local_echo
                    .is_effective(self.profile.mode, rt.iac.remote_echo()),
            )
        };

        let transformed = line_ending.transform_outgoing(data);
        let wire_bytes = match self.profile.mode {
            TransportMode::Telnet => escape_telnet_data(&transformed),
            TransportMode::RawTcp => transformed.clone(),
        };

        let (write_tx, echo_tx) = {
            let guard = self.live.lock();
            let live = guard.as_ref().ok_or(TransportError::Closed)?;
            (
                live.write_tx.clone(),
                effective_echo.then(|| live.output_tx.clone()),
            )
        };

        if let Some(out_tx) = echo_tx {
            let _ = out_tx.try_send(Bytes::from(transformed));
        }

        write_tx
            .send(wire_bytes)
            .await
            .map_err(|_| TransportError::Closed)
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        if self.profile.mode != TransportMode::Telnet {
            return Ok(());
        }
        let naws_packet = self
            .runtime
            .lock()
            .iac
            .update_window_size(size.cols, size.rows);
        if let Some(pkt) = naws_packet {
            let tx = {
                let guard = self.live.lock();
                guard.as_ref().map(|l| l.write_tx.clone())
            };
            if let Some(write_tx) = tx {
                let _ = write_tx.send(pkt).await;
            }
        }
        Ok(())
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        let live = self.live.lock().take();
        if let Some(handles) = live {
            let _ = handles.close_tx.send(true);
            let _ = handles.control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected { reason: None },
            ));
        }
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        let Some(cmd) = TelnetTransportControl::from_transport_control(&control) else {
            return Ok(());
        };
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }

        let (write_tx, output_tx, control_tx) = {
            let guard = self.live.lock();
            let live = guard.as_ref().ok_or(TransportError::Closed)?;
            (
                live.write_tx.clone(),
                live.output_tx.clone(),
                live.control_tx.clone(),
            )
        };

        match cmd {
            TelnetTransportControl::SetLocalEcho(mode) => {
                self.runtime.lock().local_echo = *mode;
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::CycleLocalEcho => {
                let mut rt = self.runtime.lock();
                rt.local_echo = rt.local_echo.next();
                drop(rt);
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::SetLineEnding(eol) => {
                self.runtime.lock().line_ending = *eol;
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::CycleLineEnding => {
                let mut rt = self.runtime.lock();
                rt.line_ending = rt.line_ending.next();
                drop(rt);
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::SetHexView(enabled) => {
                {
                    let mut rt = self.runtime.lock();
                    rt.hex_view = *enabled;
                    if *enabled {
                        rt.hex_formatter.reset();
                    }
                }
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::ToggleHexView => {
                {
                    let mut rt = self.runtime.lock();
                    rt.hex_view = !rt.hex_view;
                    if rt.hex_view {
                        rt.hex_formatter.reset();
                    }
                }
                self.emit_status(&control_tx);
            }
            TelnetTransportControl::SendRawHexBytes(bytes) => {
                if !bytes.is_empty() {
                    let echo_on = {
                        let rt = self.runtime.lock();
                        rt.local_echo
                            .is_effective(self.profile.mode, rt.iac.remote_echo())
                    };
                    if echo_on {
                        let mut preview = HexDumpFormatter::new();
                        let rendered = preview.format_chunk_ansi(bytes);
                        let _ = output_tx.try_send(Bytes::from(rendered));
                    }
                    // Raw Hex Send sends exact unescaped bytes in Raw TCP mode; escapes 0xFF in Telnet mode.
                    let payload = match self.profile.mode {
                        TransportMode::RawTcp => bytes.clone(),
                        TransportMode::Telnet => escape_telnet_data(bytes),
                    };
                    write_tx
                        .try_send(payload)
                        .map_err(|_| TransportError::Closed)?;
                }
            }
            TelnetTransportControl::SendBreak => {
                if self.profile.mode == TransportMode::Telnet {
                    let _ = write_tx.try_send(iac_break().to_vec());
                }
            }
            TelnetTransportControl::SendAyt => {
                if self.profile.mode == TransportMode::Telnet {
                    let _ = write_tx.try_send(iac_ayt().to_vec());
                }
            }
        }

        Ok(())
    }
}

impl Drop for TelnetTcpTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let handles = self.live.lock().take();
        if let Some(handles) = handles {
            let _ = handles.close_tx.send(true);
        }
    }
}

/// [`TransportProvider`] registering scheme `"telnet"` (RFC 854 Telnet mode).
#[derive(Clone, Debug, Default)]
pub struct TelnetTransportProvider;

impl TelnetTransportProvider {
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl TransportProvider for TelnetTransportProvider {
    fn scheme(&self) -> &'static str {
        TELNET_TRANSPORT_ID
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let profile = TelnetProfile::from_session_target(target, TransportMode::Telnet)?;
        Ok(Box::new(TelnetTcpTransport::new(session_id, profile)))
    }
}

/// [`TransportProvider`] registering scheme `"tcp"` (Raw TCP byte-stream mode).
#[derive(Clone, Debug, Default)]
pub struct RawTcpTransportProvider;

impl RawTcpTransportProvider {
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl TransportProvider for RawTcpTransportProvider {
    fn scheme(&self) -> &'static str {
        TCP_TRANSPORT_ID
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let profile = TelnetProfile::from_session_target(target, TransportMode::RawTcp)?;
        Ok(Box::new(TelnetTcpTransport::new(session_id, profile)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iac::{
        DO, IAC, OPT_ECHO, OPT_NAWS, OPT_TTYPE, SB, SE, TTYPE_SEND, WILL, encode_naws,
        encode_ttype_is,
    };
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn raw_tcp_loopback_echo_preserves_exact_binary_bytes_without_iac_filtering() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 64];
            let n = sock.read(&mut buf).await.unwrap();
            sock.write_all(&buf[..n]).await.unwrap();
            sock.shutdown().await.unwrap();
        });

        let mut profile = TelnetProfile::raw_tcp("127.0.0.1", addr.port());
        profile.local_echo = LocalEchoMode::Off;
        let sid = SessionId::new();
        let mut transport = TelnetTcpTransport::new(sid, profile);
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        // Include raw 0xFF bytes to verify zero IAC filtering in Raw TCP mode!
        let payload = vec![0x50, 0x49, 0x4E, 0x47, 0xFF, 0x00, 0x0D, 0x0A];
        transport.write(&payload).await.unwrap();

        let received = tokio::time::timeout(Duration::from_secs(3), streams.output_rx.recv())
            .await
            .expect("timed out waiting for raw tcp echo")
            .expect("output stream closed prematurely");
        assert_eq!(received.as_ref(), payload.as_slice());

        transport.close().await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn telnet_loopback_negotiates_naws_ttype_echo_and_sends_resize_naws() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            // Request NAWS, TTYPE, and offer server-side ECHO
            sock.write_all(&[
                IAC, DO, OPT_NAWS, IAC, DO, OPT_TTYPE, IAC, WILL, OPT_ECHO, IAC, SB, OPT_TTYPE,
                TTYPE_SEND, IAC, SE,
            ])
            .await
            .unwrap();
            sock.write_all(b"Welcome> ").await.unwrap();

            // Read client handshake + NAWS + TTYPE + resized NAWS
            let mut collected = Vec::new();
            let mut buf = [0u8; 256];
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            let expected_resize = encode_naws(132, 48);
            while tokio::time::Instant::now() < deadline {
                if let Ok(Ok(n)) =
                    tokio::time::timeout(Duration::from_millis(200), sock.read(&mut buf)).await
                {
                    if n == 0 {
                        break;
                    }
                    collected.extend_from_slice(&buf[..n]);
                    if collected
                        .windows(expected_resize.len())
                        .any(|w| w == expected_resize.as_slice())
                    {
                        break;
                    }
                }
            }
            collected
        });

        let mut profile = TelnetProfile::telnet("127.0.0.1", addr.port());
        profile.term_type = "xterm-256color".to_string();
        profile.keepalive_secs = 0;

        let sid = SessionId::new();
        let mut transport = TelnetTcpTransport::new(sid, profile);
        let mut streams = transport.start(TerminalSize::new(100, 30)).await.unwrap();

        // Wait for clean application banner with all IAC frames stripped
        let banner = tokio::time::timeout(Duration::from_secs(3), streams.output_rx.recv())
            .await
            .expect("banner timeout")
            .expect("output closed");
        assert_eq!(banner.as_ref(), b"Welcome> ");

        // Trigger terminal resize -> sends updated NAWS frame
        transport.resize(TerminalSize::new(132, 48)).await.unwrap();

        let server_seen = server.await.unwrap();
        let initial_naws = encode_naws(100, 30);
        let resized_naws = encode_naws(132, 48);
        let ttype_reply = encode_ttype_is("xterm-256color");

        assert!(
            server_seen
                .windows(initial_naws.len())
                .any(|w| w == initial_naws.as_slice()),
            "server should receive initial NAWS (100x30)"
        );
        assert!(
            server_seen
                .windows(resized_naws.len())
                .any(|w| w == resized_naws.as_slice()),
            "server should receive updated NAWS (132x48) on resize"
        );
        assert!(
            server_seen
                .windows(ttype_reply.len())
                .any(|w| w == ttype_reply.as_slice()),
            "server should receive TTYPE xterm-256color reply"
        );

        transport.close().await.unwrap();
    }
}
