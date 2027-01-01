//! Async [`SessionTransport`] implementation for cross-platform serial ports with live
//! DTR/RTS modem controls, toggleable Hex View formatting, Hex Send, and line-ending policy.

use crate::config::{LineEnding, SERIAL_TRANSPORT_ID, SerialProfile};
use crate::sys::OsSerialPort;
use crate::xymodem::{
    SerialReceiveTarget, SerialTransferDirection, SerialTransferOutcome, SerialTransferProgress,
    XyModemConfig, XyModemError, XyModemIo, XyModemProtocol, xymodem_receive, xymodem_send,
};
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionState, ConnectionTechDetail,
    DEFAULT_OUTPUT_CHANNEL_CAPACITY, HexDumpFormatter, SessionConnectionInfo, SessionControlEvent,
    SessionId, SessionTarget, SessionTransport, TerminalSize, TransportControl, TransportError,
    TransportPluginEvent, TransportStreams,
};
use pawsh_plugin_api::TransportProvider;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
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
    TransferProgress(SerialTransferProgress),
    TransferFinished(SerialTransferOutcome),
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
    StartSend {
        protocol: XyModemProtocol,
        paths: Vec<PathBuf>,
    },
    StartReceive {
        protocol: XyModemProtocol,
        target: SerialReceiveTarget,
    },
    CancelTransfer,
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
    transfer_active: Arc<AtomicBool>,
    transfer_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    transfer_rx_tx: Arc<Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>>,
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
            transfer_active: Arc::new(AtomicBool::new(false)),
            transfer_cancel: Arc::new(Mutex::new(None)),
            transfer_rx_tx: Arc::new(Mutex::new(None)),
        }
    }

    fn cancel_active_transfer(&self) {
        let cancel_flag = self.transfer_cancel.lock().clone();
        if let Some(flag) = cancel_flag {
            flag.store(true, Ordering::Release);
        }
        let _ = self.transfer_rx_tx.lock().take();
    }

    /// Returns the current live session status snapshot.
    pub fn status_snapshot(&self) -> SerialSessionStatus {
        self.flags.lock().snapshot(self.session_id, &self.profile)
    }

    fn emit_status(&self, control_tx: &mpsc::UnboundedSender<SessionControlEvent>) {
        let snap = self.status_snapshot();
        let flow_label = match self.profile.flow_control {
            crate::config::FlowControl::None => None,
            crate::config::FlowControl::Hardware => Some("RTS/CTS"),
            crate::config::FlowControl::Software => Some("XON/XOFF"),
        };
        let details = vec![
            ConnectionTechDetail::text(ConnectionDetailKind::Protocol, "Serial UART"),
            ConnectionTechDetail::mono(ConnectionDetailKind::Port, snap.port.clone()),
            ConnectionTechDetail::mono(
                ConnectionDetailKind::BaudRate,
                format!("{} bps", snap.baud_rate),
            ),
            ConnectionTechDetail::mono(ConnectionDetailKind::Framing, snap.framing.clone()),
            ConnectionTechDetail::mono(
                ConnectionDetailKind::FlowControl,
                flow_label.unwrap_or("None"),
            ),
            ConnectionTechDetail::mono(ConnectionDetailKind::LineEnding, snap.line_ending.label()),
        ];
        let conn_info = SessionConnectionInfo {
            protocol: "Serial".to_string(),
            endpoint: snap.port.clone(),
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some(format!("{} {}", snap.baud_rate, snap.framing)),
            cipher: flow_label.map(ToString::to_string),
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details,
        };
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(SERIAL_TRANSPORT_ID, self.session_id),
        ));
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
        let xfer_active_rd = Arc::clone(&self.transfer_active);
        let xfer_rx_tx_rd = Arc::clone(&self.transfer_rx_tx);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ser-rd-{session_id}"))
            .spawn(move || {
                run_serial_reader_loop(&SerialReaderLoopArgs {
                    session_id,
                    port: &port_rd,
                    closed: &closed_rd,
                    flags: &flags_rd,
                    output_tx: &out_rd,
                    control_tx: &ctrl_rd,
                    transfer_active: &xfer_active_rd,
                    transfer_rx_tx: &xfer_rx_tx_rd,
                });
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
        // Suppress interactive terminal typing while X/YMODEM owns the serial link.
        if self.transfer_active.load(Ordering::Acquire) {
            return Ok(());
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
        self.cancel_active_transfer();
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
            SerialTransportControl::StartSend { protocol, paths } => {
                self.spawn_xymodem_worker(
                    port,
                    control_tx,
                    SerialTransferTask::Send {
                        protocol: *protocol,
                        paths: paths.clone(),
                    },
                )?;
            }
            SerialTransportControl::StartReceive { protocol, target } => {
                self.spawn_xymodem_worker(
                    port,
                    control_tx,
                    SerialTransferTask::Receive {
                        protocol: *protocol,
                        target: target.clone(),
                    },
                )?;
            }
            SerialTransportControl::CancelTransfer => {
                self.cancel_active_transfer();
            }
        }

        Ok(())
    }
}

impl Drop for SerialTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.cancel_active_transfer();
        let live = self.live.lock().take();
        if let Some(rt) = live {
            rt.port.signal_close();
        }
    }
}

enum SerialTransferTask {
    Send {
        protocol: XyModemProtocol,
        paths: Vec<PathBuf>,
    },
    Receive {
        protocol: XyModemProtocol,
        target: SerialReceiveTarget,
    },
}

trait SerialWireWriter {
    fn write_wire(&self, data: &[u8]) -> Result<(), XyModemError>;
}

impl SerialWireWriter for Arc<OsSerialPort> {
    fn write_wire(&self, data: &[u8]) -> Result<(), XyModemError> {
        self.write_all(data)?;
        Ok(())
    }
}

struct SerialPortXyModemIo<W: SerialWireWriter = Arc<OsSerialPort>> {
    port: W,
    flags: Arc<Mutex<SerialRuntimeFlags>>,
    closed: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    rx: std_mpsc::Receiver<Vec<u8>>,
    buf: VecDeque<u8>,
}

impl<W: SerialWireWriter> XyModemIo for SerialPortXyModemIo<W> {
    fn read_byte(&mut self, timeout: Duration) -> Result<Option<u8>, XyModemError> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(XyModemError::Cancelled);
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(XyModemError::Closed);
        }
        if let Some(b) = self.buf.pop_front() {
            return Ok(Some(b));
        }
        match self.rx.recv_timeout(timeout) {
            Ok(chunk) => {
                self.buf.extend(chunk);
                Ok(self.buf.pop_front())
            }
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                if self.cancel.load(Ordering::Acquire) {
                    Err(XyModemError::Cancelled)
                } else {
                    Ok(None)
                }
            }
            Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                if self.cancel.load(Ordering::Acquire) {
                    Err(XyModemError::Cancelled)
                } else {
                    Err(XyModemError::Closed)
                }
            }
        }
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), XyModemError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(XyModemError::Closed);
        }
        self.port.write_wire(data)?;
        let mut flags = self.flags.lock();
        flags.tx_bytes = flags.tx_bytes.saturating_add(data.len() as u64);
        Ok(())
    }
}

struct SerialTransferCleanupGuard {
    active: Arc<AtomicBool>,
    cancel_slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    rx_tx_slot: Arc<Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>>,
}

impl Drop for SerialTransferCleanupGuard {
    fn drop(&mut self) {
        let _ = self.rx_tx_slot.lock().take();
        let _ = self.cancel_slot.lock().take();
        self.active.store(false, Ordering::Release);
    }
}

impl SerialTransport {
    fn spawn_xymodem_worker(
        &self,
        port: Arc<OsSerialPort>,
        control_tx: mpsc::UnboundedSender<SessionControlEvent>,
        task: SerialTransferTask,
    ) -> Result<(), TransportError> {
        if self.transfer_active.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "a serial file transfer is already active on this session".to_string(),
            ));
        }

        let (rx_tx, rx_rx) = std_mpsc::sync_channel::<Vec<u8>>(256);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        *self.transfer_rx_tx.lock() = Some(rx_tx);
        *self.transfer_cancel.lock() = Some(Arc::clone(&cancel_flag));

        let session_id = self.session_id;
        let flags = Arc::clone(&self.flags);
        let closed = Arc::clone(&self.closed);
        let active_arc = Arc::clone(&self.transfer_active);
        let cancel_slot = Arc::clone(&self.transfer_cancel);
        let rx_tx_slot = Arc::clone(&self.transfer_rx_tx);

        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-ser-xfer-{session_id}"))
            .spawn(move || {
                let _guard = SerialTransferCleanupGuard {
                    active: active_arc,
                    cancel_slot,
                    rx_tx_slot,
                };
                let mut io = SerialPortXyModemIo {
                    port,
                    flags,
                    closed,
                    cancel: Arc::clone(&cancel_flag),
                    rx: rx_rx,
                    buf: VecDeque::new(),
                };
                let cfg = XyModemConfig::default();
                let (protocol, direction, result) = match task {
                    SerialTransferTask::Send { protocol, paths } => {
                        let ctrl = control_tx.clone();
                        let res = xymodem_send(&mut io, protocol, &paths, cfg, &cancel_flag, |p| {
                            let _ = ctrl.send(SessionControlEvent::PluginEvent(
                                SerialPluginEvent::TransferProgress(p)
                                    .into_plugin_event(session_id),
                            ));
                        });
                        (protocol, SerialTransferDirection::Send, res)
                    }
                    SerialTransferTask::Receive { protocol, target } => {
                        let ctrl = control_tx.clone();
                        let res =
                            xymodem_receive(&mut io, protocol, &target, cfg, &cancel_flag, |p| {
                                let _ = ctrl.send(SessionControlEvent::PluginEvent(
                                    SerialPluginEvent::TransferProgress(p)
                                        .into_plugin_event(session_id),
                                ));
                            });
                        (protocol, SerialTransferDirection::Receive, res)
                    }
                };
                let outcome = match result {
                    Ok((files, bytes)) => SerialTransferOutcome::Completed {
                        protocol,
                        direction,
                        files,
                        bytes,
                    },
                    Err(XyModemError::Cancelled) => SerialTransferOutcome::Cancelled {
                        protocol,
                        direction,
                    },
                    Err(err) => SerialTransferOutcome::Failed {
                        protocol,
                        direction,
                        error: err.to_string(),
                    },
                };
                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                    SerialPluginEvent::TransferFinished(outcome).into_plugin_event(session_id),
                ));
            })
        {
            let _ = self.transfer_rx_tx.lock().take();
            let _ = self.transfer_cancel.lock().take();
            self.transfer_active.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn serial transfer thread: {err}"
            )));
        }

        Ok(())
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
        let mut guard = flags.lock();
        guard.tx_bytes = guard.tx_bytes.saturating_add(payload.len() as u64);
    }
}

struct SerialReaderLoopArgs<'a> {
    session_id: SessionId,
    port: &'a OsSerialPort,
    closed: &'a AtomicBool,
    flags: &'a Mutex<SerialRuntimeFlags>,
    output_tx: &'a mpsc::Sender<Bytes>,
    control_tx: &'a mpsc::UnboundedSender<SessionControlEvent>,
    transfer_active: &'a AtomicBool,
    transfer_rx_tx: &'a Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
}

/// Routes one raw chunk read from the OS serial port:
/// - While an X/YMODEM transfer owns the link and its channel sender is live, updates `rx_bytes`
///   under a single lock guard, forwards the raw bytes directly to the transfer worker (bypassing
///   `HexDumpFormatter`), and returns `None`.
/// - Otherwise (normal session or transfer teardown after `transfer_rx_tx` is cleared), updates
///   `rx_bytes` exactly once and returns the terminal output chunk `Some(Bytes)`.
fn route_serial_read_chunk(
    raw: &[u8],
    flags: &Mutex<SerialRuntimeFlags>,
    transfer_active: &AtomicBool,
    transfer_rx_tx: &Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
) -> Option<Bytes> {
    if transfer_active.load(Ordering::Acquire) {
        let sender = transfer_rx_tx.lock().clone();
        if let Some(tx) = sender {
            {
                let mut f = flags.lock();
                f.rx_bytes = f.rx_bytes.saturating_add(raw.len() as u64);
            }
            let _ = tx.send(raw.to_vec());
            return None;
        }
    }
    let mut f = flags.lock();
    f.rx_bytes = f.rx_bytes.saturating_add(raw.len() as u64);
    if f.hex_view {
        Some(Bytes::from(f.hex_formatter.format_chunk_ansi(raw)))
    } else {
        Some(Bytes::copy_from_slice(raw))
    }
}

fn run_serial_reader_loop(args: &SerialReaderLoopArgs<'_>) {
    let mut buf = vec![0u8; SERIAL_READ_BUF_BYTES];
    let mut disconnect_reason: Option<String> = None;

    loop {
        if args.closed.load(Ordering::Acquire) {
            break;
        }
        match args.port.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Some(out_chunk) = route_serial_read_chunk(
                    &buf[..n],
                    args.flags,
                    args.transfer_active,
                    args.transfer_rx_tx,
                ) && args.output_tx.blocking_send(out_chunk).is_err()
                {
                    break;
                }
            }
            Err(err) => {
                if !args.closed.load(Ordering::Acquire) {
                    tracing::error!(session_id = %args.session_id, error = %err, "serial reader exited on error");
                    disconnect_reason = Some(err.to_string());
                    let _ = args
                        .control_tx
                        .send(SessionControlEvent::Error(err.to_string()));
                }
                break;
            }
        }
    }

    tracing::info!(session_id = %args.session_id, reason = ?disconnect_reason, "serial session disconnected");
    args.closed.store(true, Ordering::Release);
    let _ = args.transfer_rx_tx.lock().take();
    let _ = args
        .control_tx
        .send(SessionControlEvent::Exited { code: Some(0) });
    let _ = args.control_tx.send(SessionControlEvent::StateChanged(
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

    #[derive(Clone, Default)]
    struct MockSerialWireWriter(Arc<Mutex<Vec<u8>>>);

    impl SerialWireWriter for MockSerialWireWriter {
        fn write_wire(&self, data: &[u8]) -> Result<(), XyModemError> {
            self.0.lock().extend_from_slice(data);
            Ok(())
        }
    }

    #[test]
    fn cancel_transfer_wakes_disconnected_io_sends_can_can_and_returns_cancelled() {
        let written = MockSerialWireWriter::default();
        let profile = SerialProfile::new("COM9", 115_200);
        let flags = Arc::new(Mutex::new(SerialRuntimeFlags::from_profile(&profile)));
        let closed = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let (rx_tx, rx_rx) = std_mpsc::sync_channel::<Vec<u8>>(8);

        let mut io = SerialPortXyModemIo {
            port: written.clone(),
            flags,
            closed,
            cancel: Arc::clone(&cancel),
            rx: rx_rx,
            buf: VecDeque::new(),
        };

        let cancel_bg = Arc::clone(&cancel);
        let canceler = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            // Mirror `SerialTransport::cancel_active_transfer`: set cancel flag, then drop rx_tx.
            cancel_bg.store(true, Ordering::Release);
            drop(rx_tx);
        });

        let tmp = std::env::temp_dir().join(format!(
            "pawsh-serial-cancel-test-{}.bin",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&tmp, b"cancel-me").unwrap();

        let cfg = XyModemConfig {
            handshake_timeout: Duration::from_secs(2),
            packet_timeout: Duration::from_secs(1),
            max_retries: 2,
            ..XyModemConfig::default()
        };
        let res = xymodem_send(
            &mut io,
            XyModemProtocol::XmodemCrc,
            std::slice::from_ref(&tmp),
            cfg,
            &cancel,
            |_| {},
        );
        canceler.join().unwrap();
        let _ = std::fs::remove_file(&tmp);

        assert!(
            matches!(res, Err(XyModemError::Cancelled)),
            "cancel must yield XyModemError::Cancelled, got {res:?}"
        );
        let wire = written.0.lock().clone();
        assert!(
            wire.ends_with(&[crate::xymodem::CAN, crate::xymodem::CAN]),
            "cancel must transmit [CAN, CAN], got {wire:?}"
        );
    }

    #[test]
    fn reader_hijack_route_accounts_rx_bytes_once_without_deadlock_or_teardown_double_count() {
        let mut profile = SerialProfile::new("COM9", 115_200);
        profile.hex_view = true;
        let flags = Mutex::new(SerialRuntimeFlags::from_profile(&profile));
        let transfer_active = AtomicBool::new(true);
        let (tx, rx) = std_mpsc::sync_channel::<Vec<u8>>(4);
        let transfer_rx_tx = Mutex::new(Some(tx));

        // 1. Active hijack: raw bytes go straight to transfer worker (bypassing hex formatter),
        //    no self-deadlock on `flags`, and `rx_bytes` increments once.
        let out1 =
            route_serial_read_chunk(b"\x01\x02\x03", &flags, &transfer_active, &transfer_rx_tx);
        assert!(out1.is_none());
        assert_eq!(rx.try_recv().unwrap(), b"\x01\x02\x03");
        assert_eq!(flags.lock().rx_bytes, 3);

        // 2. Teardown race (`transfer_active == true`, `transfer_rx_tx == None`):
        //    falls through to terminal output and increments `rx_bytes` ONCE (never double-counted).
        let _ = transfer_rx_tx.lock().take();
        let out2 = route_serial_read_chunk(b"ABCD", &flags, &transfer_active, &transfer_rx_tx);
        assert!(out2.is_some());
        assert_eq!(flags.lock().rx_bytes, 7);

        // 3. Normal idle read after transfer ends: increments `rx_bytes` once.
        transfer_active.store(false, Ordering::Release);
        let out3 = route_serial_read_chunk(b"XY", &flags, &transfer_active, &transfer_rx_tx);
        assert!(out3.is_some());
        assert_eq!(flags.lock().rx_bytes, 9);
    }
}
