//! Async [`SessionTransport`] implementation for cross-platform serial ports with live
//! DTR/RTS modem controls, toggleable Hex View formatting, Hex Send, and line-ending policy.

use crate::config::{LineEnding, SERIAL_TRANSPORT_ID, SerialProfile};
use crate::hex::HexDumpFormatter;
use crate::sys::OsSerialPort;
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionControlEvent, SessionId,
    SessionTarget, SessionTransport, TerminalSize, TransportControl, TransportError,
    TransportPluginEvent, TransportStreams,
};
use pawsh_plugin_api::TransportProvider;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use tokio::sync::mpsc;

/// Control kind string used for [`SerialTransportControl`].
pub const SERIAL_CONTROL_KIND: &str = "serial.control";

/// Event kind string used for [`SerialPluginEvent`].
pub const SERIAL_EVENT_STATUS: &str = "serial.status";

const SERIAL_READ_BUF_BYTES: usize = 4096;
const SERIAL_WRITE_QUEUE_CAPACITY: usize = 256;

/// Live runtime status published by a running [`SerialTransport`] back to UI chrome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialSessionStatus {
    pub session_id: SessionId,
    pub port: String,
    pub baud_rate: u32,
    pub framing: String,
    pub dtr: bool,
    pub rts: bool,
    pub hex_view: bool,
    pub local_echo: bool,
    pub line_ending: LineEnding,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Plugin-defined events emitted by [`SerialTransport`] over [`SessionControlEvent::PluginEvent`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SerialPluginEvent {
    StatusUpdated(SerialSessionStatus),
}

impl SerialPluginEvent {
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        TransportPluginEvent::new(SERIAL_TRANSPORT_ID, session_id, SERIAL_EVENT_STATUS, self)
    }

    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != SERIAL_TRANSPORT_ID {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }
}

/// Live control commands sent from `pawsh.serial` UI/commands to an active [`SerialTransport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SerialTransportControl {
    SetDtr(bool),
    ToggleDtr,
    SetRts(bool),
    ToggleRts,
    SetHexView(bool),
    ToggleHexView,
    SetLocalEcho(bool),
    ToggleLocalEcho,
    SetLineEnding(LineEnding),
    SendRawHexBytes(Vec<u8>),
    SendBreak,
}

impl SerialTransportControl {
    pub fn into_transport_control(self) -> TransportControl {
        TransportControl::new(SERIAL_CONTROL_KIND, self)
    }

    pub fn from_transport_control(ctrl: &TransportControl) -> Option<&Self> {
        if ctrl.kind != SERIAL_CONTROL_KIND {
            return None;
        }
        ctrl.downcast_ref::<Self>()
    }
}

struct LiveRuntime {
    port: Arc<OsSerialPort>,
    write_tx: std_mpsc::SyncSender<Vec<u8>>,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
}

struct SerialRuntimeFlags {
    dtr: bool,
    rts: bool,
    hex_view: bool,
    local_echo: bool,
    line_ending: LineEnding,
    rx_bytes: u64,
    tx_bytes: u64,
    hex_formatter: HexDumpFormatter,
}

impl SerialRuntimeFlags {
    fn from_profile(profile: &SerialProfile) -> Self {
        Self {
            dtr: profile.dtr_on_open,
            rts: profile.rts_on_open,
            hex_view: profile.hex_view,
            local_echo: profile.local_echo,
            line_ending: profile.line_ending,
            rx_bytes: 0,
            tx_bytes: 0,
            hex_formatter: HexDumpFormatter::new(),
        }
    }

    fn snapshot(&self, session_id: SessionId, profile: &SerialProfile) -> SerialSessionStatus {
        SerialSessionStatus {
            session_id,
            port: profile.port.clone(),
            baud_rate: profile.baud_rate,
            framing: profile.framing_summary(),
            dtr: self.dtr,
            rts: self.rts,
            hex_view: self.hex_view,
            local_echo: self.local_echo,
            line_ending: self.line_ending,
            rx_bytes: self.rx_bytes,
            tx_bytes: self.tx_bytes,
        }
    }
}

/// Pure-Rust cross-platform serial [`SessionTransport`].
pub struct SerialTransport {
    session_id: SessionId,
    profile: SerialProfile,
    target: SessionTarget,
    flags: Arc<Mutex<SerialRuntimeFlags>>,
    live: Mutex<Option<LiveRuntime>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl SerialTransport {
    pub fn new(session_id: SessionId, profile: SerialProfile) -> Self {
        let target = profile.to_session_target();
        let flags = Arc::new(Mutex::new(SerialRuntimeFlags::from_profile(&profile)));
        Self {
            session_id,
            profile,
            target,
            flags,
            live: Mutex::new(None),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the current live session status snapshot.
    pub fn status_snapshot(&self) -> SerialSessionStatus {
        self.flags.lock().snapshot(self.session_id, &self.profile)
    }

    fn emit_status(&self, control_tx: &mpsc::UnboundedSender<SessionControlEvent>) {
        let snap = self.status_snapshot();
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            SerialPluginEvent::StatusUpdated(snap).into_plugin_event(self.session_id),
        ));
    }
}

#[async_trait]
impl SessionTransport for SerialTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        _initial_size: TerminalSize,
    ) -> Result<TransportStreams, TransportError> {
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "serial transport already started".to_string(),
            ));
        }

        let profile_clone = self.profile.clone();
        let open_res = tokio::task::spawn_blocking(move || OsSerialPort::open(&profile_clone))
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!("serial open task failed: {err}"))
            })?;

        let port = match open_res {
            Ok(port) => Arc::new(port),
            Err(err) => {
                self.started.store(false, Ordering::Release);
                return Err(TransportError::ConnectionFailed(format!(
                    "failed to open serial port '{}': {err}",
                    self.profile.port
                )));
            }
        };

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let (write_tx, write_rx) = std_mpsc::sync_channel::<Vec<u8>>(SERIAL_WRITE_QUEUE_CAPACITY);

        let session_id = self.session_id;
        let closed_wr = Arc::clone(&self.closed);
        let port_wr = Arc::clone(&port);
        let flags_wr = Arc::clone(&self.flags);
        let ctrl_wr = control_tx.clone();
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ser-wr-{session_id}"))
            .spawn(move || {
                run_serial_writer_loop(
                    session_id, &port_wr, &write_rx, &closed_wr, &flags_wr, &ctrl_wr,
                );
            })
        {
            port.signal_close();
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn serial writer thread: {err}"
            )));
        }

        let closed_rd = Arc::clone(&self.closed);
        let port_rd = Arc::clone(&port);
        let flags_rd = Arc::clone(&self.flags);
        let out_rd = output_tx.clone();
        let ctrl_rd = control_tx.clone();
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ser-rd-{session_id}"))
            .spawn(move || {
                run_serial_reader_loop(
                    session_id, &port_rd, &closed_rd, &flags_rd, &out_rd, &ctrl_rd,
                );
            })
        {
            self.closed.store(true, Ordering::Release);
            port.signal_close();
            drop(write_tx);
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn serial reader thread: {err}"
            )));
        }

        *self.live.lock() = Some(LiveRuntime {
            port,
            write_tx,
            output_tx,
            control_tx: control_tx.clone(),
        });
        self.closed.store(false, Ordering::Release);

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

        let (line_ending, local_echo) = {
            let f = self.flags.lock();
            (f.line_ending, f.local_echo)
        };
        let transformed = line_ending.transform_outgoing(data);

        let (tx, echo_tx) = {
            let guard = self.live.lock();
            let live = guard.as_ref().ok_or(TransportError::Closed)?;
            (
                live.write_tx.clone(),
                local_echo.then(|| live.output_tx.clone()),
            )
        };

        if let Some(out_tx) = echo_tx {
            let _ = out_tx.try_send(Bytes::copy_from_slice(&transformed));
        }

        match tx.try_send(transformed) {
            Ok(()) => Ok(()),
            Err(std_mpsc::TrySendError::Disconnected(_)) => Err(TransportError::Closed),
            Err(std_mpsc::TrySendError::Full(payload)) => tokio::task::spawn_blocking(move || {
                tx.send(payload).map_err(|_| TransportError::Closed)
            })
            .await
            .map_err(|err| TransportError::Other(format!("serial write failed: {err}")))?,
        }
    }

    async fn resize(&self, _size: TerminalSize) -> Result<(), TransportError> {
        // RS-232 / USB-UART serial links have no out-of-band window-size protocol.
        Ok(())
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        let live = self.live.lock().take();
        if let Some(rt) = live {
            rt.port.signal_close();
            drop(rt.write_tx);
            let _ = rt.control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected { reason: None },
            ));
        }
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        let Some(cmd) = SerialTransportControl::from_transport_control(&control) else {
            return Ok(());
        };
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }

        let (port, write_tx, output_tx, control_tx) = {
            let guard = self.live.lock();
            let live = guard.as_ref().ok_or(TransportError::Closed)?;
            (
                Arc::clone(&live.port),
                live.write_tx.clone(),
                live.output_tx.clone(),
                live.control_tx.clone(),
            )
        };

        match cmd {
            SerialTransportControl::SetDtr(level) => {
                port.set_dtr(*level)?;
                self.flags.lock().dtr = *level;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::ToggleDtr => {
                let next = !self.flags.lock().dtr;
                port.set_dtr(next)?;
                self.flags.lock().dtr = next;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::SetRts(level) => {
                port.set_rts(*level)?;
                self.flags.lock().rts = *level;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::ToggleRts => {
                let next = !self.flags.lock().rts;
                port.set_rts(next)?;
                self.flags.lock().rts = next;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::SetHexView(enabled) => {
                {
                    let mut f = self.flags.lock();
                    f.hex_view = *enabled;
                    if *enabled {
                        f.hex_formatter.reset();
                    }
                }
                self.emit_status(&control_tx);
            }
            SerialTransportControl::ToggleHexView => {
                {
                    let mut f = self.flags.lock();
                    f.hex_view = !f.hex_view;
                    if f.hex_view {
                        f.hex_formatter.reset();
                    }
                }
                self.emit_status(&control_tx);
            }
            SerialTransportControl::SetLocalEcho(enabled) => {
                self.flags.lock().local_echo = *enabled;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::ToggleLocalEcho => {
                let mut f = self.flags.lock();
                f.local_echo = !f.local_echo;
                drop(f);
                self.emit_status(&control_tx);
            }
            SerialTransportControl::SetLineEnding(eol) => {
                self.flags.lock().line_ending = *eol;
                self.emit_status(&control_tx);
            }
            SerialTransportControl::SendRawHexBytes(bytes) => {
                if !bytes.is_empty() {
                    let local_echo = self.flags.lock().local_echo;
                    if local_echo {
                        let mut preview = HexDumpFormatter::new();
                        let rendered = preview.format_chunk_ansi(bytes);
                        let _ = output_tx.try_send(Bytes::from(rendered));
                    }
                    write_tx
                        .try_send(bytes.clone())
                        .map_err(|_| TransportError::Closed)?;
                }
            }
            SerialTransportControl::SendBreak => {
                std::thread::spawn(move || {
                    if let Err(err) = port.send_break() {
                        tracing::warn!(%err, "failed to transmit serial break signal");
                    }
                });
            }
        }

        Ok(())
    }
}

impl Drop for SerialTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let live = self.live.lock().take();
        if let Some(rt) = live {
            rt.port.signal_close();
        }
    }
}

fn run_serial_writer_loop(
    session_id: SessionId,
    port: &OsSerialPort,
    rx: &std_mpsc::Receiver<Vec<u8>>,
    closed: &AtomicBool,
    flags: &Mutex<SerialRuntimeFlags>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) {
    while let Ok(payload) = rx.recv() {
        if closed.load(Ordering::Acquire) {
            break;
        }
        if let Err(err) = port.write_all(&payload) {
            if !closed.load(Ordering::Acquire) {
                tracing::error!(%session_id, error = %err, "serial writer exited on error");
                let _ = control_tx.send(SessionControlEvent::Error(format!(
                    "serial write error: {err}"
                )));
            }
            break;
        }
        flags.lock().tx_bytes = flags.lock().tx_bytes.saturating_add(payload.len() as u64);
    }
}

fn run_serial_reader_loop(
    session_id: SessionId,
    port: &OsSerialPort,
    closed: &AtomicBool,
    flags: &Mutex<SerialRuntimeFlags>,
    output_tx: &mpsc::Sender<Bytes>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) {
    let mut buf = vec![0u8; SERIAL_READ_BUF_BYTES];
    let mut disconnect_reason: Option<String> = None;

    loop {
        if closed.load(Ordering::Acquire) {
            break;
        }
        match port.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let raw = &buf[..n];
                let out_chunk = {
                    let mut f = flags.lock();
                    f.rx_bytes = f.rx_bytes.saturating_add(n as u64);
                    if f.hex_view {
                        Bytes::from(f.hex_formatter.format_chunk_ansi(raw))
                    } else {
                        Bytes::copy_from_slice(raw)
                    }
                };
                if output_tx.blocking_send(out_chunk).is_err() {
                    break;
                }
            }
            Err(err) => {
                if !closed.load(Ordering::Acquire) {
                    tracing::error!(%session_id, error = %err, "serial reader exited on error");
                    disconnect_reason = Some(err.to_string());
                    let _ = control_tx.send(SessionControlEvent::Error(err.to_string()));
                }
                break;
            }
        }
    }

    tracing::info!(%session_id, reason = ?disconnect_reason, "serial session disconnected");
    closed.store(true, Ordering::Release);
    let _ = control_tx.send(SessionControlEvent::Exited { code: Some(0) });
    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Disconnected {
            reason: disconnect_reason,
        },
    ));
}

/// [`TransportProvider`] registering scheme `"serial"` with [`pawsh_plugin_api::PluginHost`].
#[derive(Clone, Debug, Default)]
pub struct SerialTransportProvider;

impl SerialTransportProvider {
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl TransportProvider for SerialTransportProvider {
    fn scheme(&self) -> &'static str {
        SERIAL_TRANSPORT_ID
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let profile = SerialProfile::from_session_target(target)?;
        Ok(Box::new(SerialTransport::new(session_id, profile)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_builds_transport_from_structured_and_uri_targets() {
        let provider = SerialTransportProvider::new();
        assert_eq!(provider.scheme(), "serial");

        let sid = SessionId::new();
        let profile = SerialProfile::new("COM9", 115_200);
        let structured = profile.to_session_target();
        let transport = provider.create_transport(sid, &structured).unwrap();
        assert_eq!(transport.session_id(), sid);
        assert_eq!(transport.target().transport_id, "serial");

        let uri_target = SessionTarget {
            transport_id: "serial".to_string(),
            label: "COM3".to_string(),
            subtitle: None,
            icon_path: None,
            color_tag: None,
            env_tag: None,
            payload: serde_json::Value::String("serial://COM3?baud=57600&hex=1".to_string()),
        };
        let uri_transport = provider.create_transport(sid, &uri_target).unwrap();
        assert_eq!(
            uri_transport.target().subtitle.as_deref(),
            Some("COM3 · 57600 8N1")
        );
    }

    #[test]
    fn control_and_plugin_event_roundtrip_cleanly() {
        let sid = SessionId::new();
        let ctrl = SerialTransportControl::SetDtr(false).into_transport_control();
        assert_eq!(
            SerialTransportControl::from_transport_control(&ctrl),
            Some(&SerialTransportControl::SetDtr(false))
        );

        let status = SerialSessionStatus {
            session_id: sid,
            port: "COM3".to_string(),
            baud_rate: 115_200,
            framing: "8N1".to_string(),
            dtr: true,
            rts: false,
            hex_view: true,
            local_echo: false,
            line_ending: LineEnding::CrLf,
            rx_bytes: 128,
            tx_bytes: 16,
        };
        let ev = SerialPluginEvent::StatusUpdated(status.clone()).into_plugin_event(sid);
        assert_eq!(
            SerialPluginEvent::from_plugin_event(&ev),
            Some(SerialPluginEvent::StatusUpdated(status))
        );
    }
}
