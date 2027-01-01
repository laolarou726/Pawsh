//! Cross-platform `portable-pty`-backed [`SessionTransport`] & [`TransportProvider`] for
//! Mosh (`mosh://`) UDP roaming sessions with integrated [`PredictiveEchoEngine`] telemetry.

use crate::SCHEME_MOSH;
use crate::argv::{MoshCommandSpec, build_mosh_argv};
use crate::model::MoshProfile;
use crate::plugin::MoshSharedState;
use crate::prediction::{
    PredictionMetrics, PredictionThresholds, PredictiveEchoEngine, RoamingState,
};
use async_trait::async_trait;
use bytes::{Bytes, BytesMut};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    CONTROL_NETWORK_CHANGED, CONTROL_SYSTEM_WAKE, ConnectionDetailKind, ConnectionSecurityLevel,
    ConnectionState, ConnectionTechDetail, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionConnectionInfo,
    SessionControlEvent, SessionId, SessionNotice, SessionReconnectUpdate, SessionTarget,
    SessionTransport, TerminalSize, TransportControl, TransportError, TransportStreams,
    plan_utf8_pty_locale_env,
};
use pawsh_plugin_api::TransportProvider;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::Instant;
use tokio::sync::mpsc;

const PTY_READ_BUF_BYTES: usize = 64 * 1024;
const PTY_READ_SLAB_BYTES: usize = PTY_READ_BUF_BYTES * 4;
const PTY_WRITE_QUEUE_CAPACITY: usize = 256;
const PTY_WRITE_COALESCE_MAX: usize = 64 * 1024;

/// PTY-backed Mosh UDP roaming [`SessionTransport`] exposing live prediction & roaming telemetry.
pub struct MoshTransport {
    session_id: SessionId,
    target: SessionTarget,
    command: MoshCommandSpec,
    shared: Arc<RwLock<MoshSharedState>>,
    predictor: Arc<Mutex<PredictiveEchoEngine>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    write_tx: Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
    control_tx: Mutex<Option<mpsc::UnboundedSender<SessionControlEvent>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    roaming_started_at: Arc<Mutex<Option<Instant>>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl MoshTransport {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        command: MoshCommandSpec,
        predictor: PredictiveEchoEngine,
        shared: Arc<RwLock<MoshSharedState>>,
    ) -> Self {
        Self {
            session_id,
            target,
            command,
            shared,
            predictor: Arc::new(Mutex::new(predictor)),
            master: Mutex::new(None),
            write_tx: Mutex::new(None),
            control_tx: Mutex::new(None),
            child: Arc::new(Mutex::new(None)),
            roaming_started_at: Arc::new(Mutex::new(None)),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn command_spec(&self) -> &MoshCommandSpec {
        &self.command
    }

    pub fn prediction_metrics(&self) -> PredictionMetrics {
        self.predictor
            .lock()
            .snapshot(pawsh_core::time::unix_epoch_ms())
    }

    fn publish_metrics(&self, metrics: PredictionMetrics) {
        self.shared
            .write()
            .session_telemetry
            .insert(self.session_id, metrics);
    }

    fn build_pty_command(&self) -> CommandBuilder {
        let mut cmd = CommandBuilder::new(&self.command.program);
        cmd.args(&self.command.args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Pawsh");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        let locale_plan =
            plan_utf8_pty_locale_env(|key| cmd.get_env(key).and_then(std::ffi::OsStr::to_str));
        for key in locale_plan.remove {
            cmd.env_remove(key);
        }
        for (key, value) in locale_plan.set {
            cmd.env(key, value);
        }
        #[cfg(target_os = "windows")]
        {
            let existing_wslenv = cmd.get_env("WSLENV").and_then(std::ffi::OsStr::to_str);
            let merged_wslenv = pawsh_core::merge_wslenv_entries(
                existing_wslenv,
                &["LESSCHARSET/u", "COLORTERM/u"],
            );
            cmd.env("WSLENV", merged_wslenv);
        }
        cmd
    }
}

#[async_trait]
impl SessionTransport for MoshTransport {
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
                "Mosh transport already started".to_string(),
            ));
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(to_pty_size(initial_size))
            .map_err(|err| {
                self.started.store(false, Ordering::Release);
                TransportError::Other(format!("failed to open Mosh PTY: {err}"))
            })?;

        let cmd = self.build_pty_command();
        let child = pair.slave.spawn_command(cmd).map_err(|err| {
            self.started.store(false, Ordering::Release);
            TransportError::ConnectionFailed(format!(
                "failed to spawn '{}': {err}",
                self.command.program
            ))
        })?;
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(reader) => reader,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to clone Mosh PTY reader: {err}"
                )));
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(writer) => writer,
            Err(err) => {
                terminate_and_reap(Some(child));
                self.started.store(false, Ordering::Release);
                return Err(TransportError::Other(format!(
                    "failed to acquire Mosh PTY writer: {err}"
                )));
            }
        };

        let (write_tx, write_rx) = std_mpsc::sync_channel::<Vec<u8>>(PTY_WRITE_QUEUE_CAPACITY);
        let session_id = self.session_id;
        let writer_closed = Arc::clone(&self.closed);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-mosh-wr-{session_id}"))
            .spawn(move || {
                run_pty_writer_loop(session_id, writer, write_rx, writer_closed);
            })
        {
            terminate_and_reap(Some(child));
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn Mosh PTY writer thread: {err}"
            )));
        }

        *self.master.lock() = Some(pair.master);
        *self.write_tx.lock() = Some(write_tx);
        *self.child.lock() = Some(child);
        self.closed.store(false, Ordering::Release);

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        *self.control_tx.lock() = Some(control_tx.clone());
        tracing::info!(session_id = %self.session_id, "mosh session started");
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let conn_info = build_mosh_connection_info(&self.target);
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(SCHEME_MOSH, self.session_id),
        ));

        let initial_metrics = self
            .predictor
            .lock()
            .snapshot(pawsh_core::time::unix_epoch_ms());
        self.publish_metrics(initial_metrics);

        let child_arc = Arc::clone(&self.child);
        let closed_flag = Arc::clone(&self.closed);
        let predictor = Arc::clone(&self.predictor);
        let shared = Arc::clone(&self.shared);
        let roaming_started = Arc::clone(&self.roaming_started_at);
        if let Err(err) = std::thread::Builder::new()
            .name(format!("pawsh-mosh-rd-{session_id}"))
            .spawn(move || {
                run_mosh_reader_loop(
                    session_id,
                    reader,
                    child_arc,
                    closed_flag,
                    predictor,
                    shared,
                    roaming_started,
                    output_tx,
                    control_tx,
                );
            })
        {
            self.closed.store(true, Ordering::Release);
            let child = self.child.lock().take();
            let write_tx = self.write_tx.lock().take();
            let master = self.master.lock().take();
            drop(write_tx);
            terminate_and_reap(child);
            drop(master);
            self.started.store(false, Ordering::Release);
            return Err(TransportError::Other(format!(
                "failed to spawn Mosh PTY reader thread: {err}"
            )));
        }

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

        let now = pawsh_core::time::unix_epoch_ms();
        let metrics = {
            let mut pred = self.predictor.lock();
            let _ = pred.on_user_input(data, now);
            pred.snapshot(now)
        };
        self.publish_metrics(metrics);

        let tx = {
            let guard = self.write_tx.lock();
            guard.clone().ok_or(TransportError::Closed)?
        };
        match tx.try_send(data.to_vec()) {
            Ok(()) => Ok(()),
            Err(std_mpsc::TrySendError::Disconnected(_)) => Err(TransportError::Closed),
            Err(std_mpsc::TrySendError::Full(payload)) => tokio::task::spawn_blocking(move || {
                tx.send(payload).map_err(|_| TransportError::Closed)
            })
            .await
            .map_err(|err| TransportError::Other(format!("Mosh PTY write failed: {err}")))?,
        }
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let guard = self.master.lock();
        let Some(master) = guard.as_ref() else {
            return Err(TransportError::Closed);
        };
        master
            .resize(to_pty_size(size))
            .map_err(|err| TransportError::Other(format!("Mosh PTY resize failed: {err}")))
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        {
            let mut pred = self.predictor.lock();
            pred.set_roaming_state(RoamingState::Disconnected);
        }
        self.shared
            .write()
            .session_telemetry
            .remove(&self.session_id);

        let write_tx = self.write_tx.lock().take();
        let child = self.child.lock().take();
        let master = self.master.lock().take();
        let _ = self.control_tx.lock().take();

        tokio::task::spawn_blocking(move || {
            drop(write_tx);
            drop(master);
            terminate_and_reap(child);
        })
        .await
        .map_err(|err| TransportError::Other(format!("Mosh PTY close failed: {err}")))?;
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        let now = pawsh_core::time::unix_epoch_ms();
        match control.kind {
            CONTROL_SYSTEM_WAKE => {
                let metrics = {
                    let mut pred = self.predictor.lock();
                    pred.on_system_wake(now);
                    pred.snapshot(now)
                };
                self.publish_metrics(metrics);
                if let Some(tx) = self.control_tx.lock().as_ref() {
                    emit_mosh_roaming_state(
                        self.session_id,
                        tx,
                        &self.roaming_started_at,
                        "Mosh UDP session resuming after system wake",
                    );
                    let _ = tx.send(SessionControlEvent::Notice(SessionNotice::info(
                        "Mosh UDP session resuming after system wake…",
                        2500,
                    )));
                }
                Ok(())
            }
            CONTROL_NETWORK_CHANGED => {
                let online = parse_network_online_control(&control);
                let metrics = {
                    let mut pred = self.predictor.lock();
                    pred.on_network_change(online, now);
                    pred.snapshot(now)
                };
                self.publish_metrics(metrics);
                if let Some(tx) = self.control_tx.lock().as_ref() {
                    let reason = if online {
                        "Mosh UDP roaming across new network"
                    } else {
                        "Network offline — Mosh session roaming"
                    };
                    emit_mosh_roaming_state(self.session_id, tx, &self.roaming_started_at, reason);
                    let notice = if online {
                        SessionNotice::info("Mosh UDP roaming across new network…", 2500)
                    } else {
                        SessionNotice::warning("Network offline — Mosh session roaming", 0)
                    };
                    let _ = tx.send(SessionControlEvent::Notice(notice));
                }
                Ok(())
            }
            // `CONTROL_SILENT_RECONNECT` intentionally falls through to `Unsupported`: Mosh wraps
            // an external `mosh-client` process and cannot force a fresh handshake in-place, so
            // manual "Reconnect Now" must replace the transport and respawn `mosh-client`.
            _ => Err(TransportError::Unsupported(format!(
                "unsupported Mosh transport control '{}'",
                control.kind
            ))),
        }
    }
}

impl Drop for MoshTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.shared
            .write()
            .session_telemetry
            .remove(&self.session_id);
        let write_tx = self.write_tx.lock().take();
        let child = self.child.lock().take();
        let master = self.master.lock().take();
        drop(write_tx);
        drop(master);
        terminate_and_reap(child);
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "background PTY writer thread owns moved channel receiver and atomic shutdown flag"
)]
fn run_pty_writer_loop(
    session_id: SessionId,
    mut writer: Box<dyn Write + Send>,
    rx: std_mpsc::Receiver<Vec<u8>>,
    closed_flag: Arc<AtomicBool>,
) {
    let mut batch = Vec::with_capacity(1024);
    while let Ok(first) = rx.recv() {
        batch.clear();
        batch.extend_from_slice(&first);
        while batch.len() < PTY_WRITE_COALESCE_MAX {
            match rx.try_recv() {
                Ok(more) => batch.extend_from_slice(&more),
                Err(_) => break,
            }
        }
        if let Err(err) = writer.write_all(&batch).and_then(|()| writer.flush()) {
            if !closed_flag.load(Ordering::Acquire) {
                tracing::debug!(%session_id, error = %err, "Mosh PTY writer loop exited");
            }
            break;
        }
    }
}

#[allow(
    clippy::needless_pass_by_value,
    clippy::too_many_arguments,
    reason = "background Mosh PTY reader thread owns moved handles, predictor, shared state, and channel senders"
)]
fn run_mosh_reader_loop(
    session_id: SessionId,
    mut reader: Box<dyn Read + Send>,
    child_arc: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    closed_flag: Arc<AtomicBool>,
    predictor: Arc<Mutex<PredictiveEchoEngine>>,
    shared: Arc<RwLock<MoshSharedState>>,
    roaming_started_at: Arc<Mutex<Option<Instant>>>,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
) {
    let mut slab = BytesMut::with_capacity(PTY_READ_SLAB_BYTES);
    loop {
        if slab.len() < PTY_READ_BUF_BYTES {
            if slab.capacity() < PTY_READ_BUF_BYTES {
                slab = BytesMut::with_capacity(PTY_READ_SLAB_BYTES);
            }
            slab.resize(PTY_READ_BUF_BYTES, 0);
        }
        match reader.read(&mut slab[..PTY_READ_BUF_BYTES]) {
            Ok(0) => break,
            Ok(n) => {
                let chunk = slab.split_to(n).freeze();
                let now = pawsh_core::time::unix_epoch_ms();
                let (prev_roaming, metrics) = {
                    let mut pred = predictor.lock();
                    let prev = pred.snapshot(now).roaming_state;
                    pred.on_server_output(&chunk, now);
                    (prev, pred.snapshot(now))
                };
                shared.write().session_telemetry.insert(session_id, metrics);
                match (prev_roaming, metrics.roaming_state) {
                    (
                        RoamingState::Connected,
                        RoamingState::Roaming | RoamingState::Reconnecting,
                    ) => {
                        emit_mosh_roaming_state(
                            session_id,
                            &control_tx,
                            &roaming_started_at,
                            "Mosh waiting for server contact",
                        );
                    }
                    (
                        RoamingState::Roaming | RoamingState::Reconnecting,
                        RoamingState::Connected,
                    ) => {
                        let downtime_ms = roaming_started_at.lock().take().map_or(0, |started| {
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
                        });
                        let _ = control_tx.send(SessionControlEvent::StateChanged(
                            ConnectionState::Connected,
                        ));
                        let _ = control_tx.send(SessionControlEvent::PluginEvent(
                            SessionReconnectUpdate::Reconnected {
                                downtime_ms,
                                attempts: 1,
                            }
                            .into_plugin_event(SCHEME_MOSH, session_id),
                        ));
                    }
                    _ => {}
                }
                if output_tx.blocking_send(chunk).is_err() {
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => {
                if !closed_flag.load(Ordering::Acquire) {
                    tracing::debug!(%session_id, error = %err, "Mosh PTY reader loop exited");
                }
                break;
            }
        }
    }

    drop(output_tx);
    drop(reader);

    let maybe_child = child_arc.lock().take();
    let (exit_code, reason) = if let Some(mut child) = maybe_child {
        match child.wait() {
            Ok(status) => {
                let code = if status.signal().is_some() {
                    None
                } else {
                    Some(status.exit_code().cast_signed())
                };
                let reason = if status.success() {
                    None
                } else {
                    Some(status.to_string())
                };
                (code, reason)
            }
            Err(err) => (None, Some(format!("Mosh process wait failed: {err}"))),
        }
    } else {
        (None, Some("session closed".to_string()))
    };

    closed_flag.store(true, Ordering::Release);
    {
        let mut pred = predictor.lock();
        pred.set_roaming_state(RoamingState::Disconnected);
    }
    shared.write().session_telemetry.remove(&session_id);
    let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Disconnected { reason },
    ));
}

fn parse_network_online_control(control: &TransportControl) -> bool {
    if let Some(&online) = control.downcast_ref::<bool>() {
        return online;
    }
    if let Some(s) = control.downcast_ref::<&str>() {
        return !s.eq_ignore_ascii_case("offline");
    }
    if let Some(s) = control.downcast_ref::<String>() {
        return !s.eq_ignore_ascii_case("offline");
    }
    true
}

fn emit_mosh_roaming_state(
    session_id: SessionId,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    roaming_started_at: &Arc<Mutex<Option<Instant>>>,
    reason: &str,
) {
    {
        let mut slot = roaming_started_at.lock();
        if slot.is_none() {
            *slot = Some(Instant::now());
        }
    }
    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Reconnecting { attempt: 1 },
    ));
    let _ = control_tx.send(SessionControlEvent::PluginEvent(
        SessionReconnectUpdate::Reconnecting {
            attempt: 1,
            max_attempts: None,
            next_retry_ms: 0,
            reason: Some(reason.to_string()),
            can_cancel: false,
        }
        .into_plugin_event(SCHEME_MOSH, session_id),
    ));
}

fn terminate_and_reap(child: Option<Box<dyn Child + Send + Sync>>) {
    if let Some(mut child) = child
        && !matches!(child.try_wait(), Ok(Some(_)))
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn build_mosh_connection_info(target: &SessionTarget) -> SessionConnectionInfo {
    let (endpoint, udp_range, predict) = match MoshProfile::from_session_target(target) {
        Ok(profile) => (
            profile.display_address(),
            profile.udp_port_range.to_cli_arg(),
            profile.predict.cli_value().to_string(),
        ),
        Err(_) => (
            target.label.clone(),
            "60000:61000".to_string(),
            "adaptive".to_string(),
        ),
    };
    SessionConnectionInfo {
        protocol: "Mosh".to_string(),
        endpoint: endpoint.clone(),
        security_level: ConnectionSecurityLevel::Modern,
        key_exchange: Some("SSH Bootstrap".to_string()),
        cipher: Some("AES-128-OCB3".to_string()),
        mac: None,
        is_aead: true,
        host_key: None,
        warnings: Vec::new(),
        details: vec![
            ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "Mosh SSP (UDP)"),
            ConnectionTechDetail::mono(ConnectionDetailKind::Endpoint, endpoint),
            ConnectionTechDetail::mono(ConnectionDetailKind::KeyExchange, "SSH Bootstrap"),
            ConnectionTechDetail::mono(ConnectionDetailKind::Cipher, "AES-128-OCB3"),
            ConnectionTechDetail::mono(ConnectionDetailKind::Mac, "OCB3 AEAD"),
            ConnectionTechDetail::mono(ConnectionDetailKind::UdpPort, udp_range),
            ConnectionTechDetail::mono(ConnectionDetailKind::Prediction, predict),
        ],
    }
}

fn to_pty_size(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows.max(1),
        cols: size.cols.max(2),
        pixel_width: size.pixel_width(),
        pixel_height: size.pixel_height(),
    }
}

/// [`TransportProvider`] handling `"mosh"` (`mosh://[user@]host[:ssh_port]`).
pub struct MoshTransportProvider {
    shared: Arc<RwLock<MoshSharedState>>,
}

impl MoshTransportProvider {
    pub fn new(shared: Arc<RwLock<MoshSharedState>>) -> Self {
        Self { shared }
    }
}

#[async_trait]
impl TransportProvider for MoshTransportProvider {
    fn scheme(&self) -> &'static str {
        SCHEME_MOSH
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let profile = MoshProfile::from_session_target(target)?;
        let config = self.shared.read().config.clone();
        let command = build_mosh_argv(&profile, &config)?;
        let thresholds = PredictionThresholds {
            adaptive_enable_ms: config.adaptive_prediction_threshold_ms,
            underline_ms: config.adaptive_underline_threshold_ms,
            ..PredictionThresholds::default()
        };
        let predictor = PredictiveEchoEngine::new(profile.predict, thresholds);
        Ok(Box::new(MoshTransport::new(
            session_id,
            target.clone(),
            command,
            predictor,
            Arc::clone(&self.shared),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MoshPredictMode;

    #[test]
    fn transport_control_updates_roaming_telemetry() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let sid = SessionId::new();
        let profile = MoshProfile::new("roam.example.com");
        let cmd = MoshCommandSpec {
            program: "mosh".to_string(),
            args: vec!["--".to_string(), "roam.example.com".to_string()],
            uses_wsl: false,
            display_command: "mosh -- roam.example.com".to_string(),
        };
        let predictor =
            PredictiveEchoEngine::new(MoshPredictMode::Adaptive, PredictionThresholds::default());
        let transport = MoshTransport::new(
            sid,
            profile.to_session_target(),
            cmd,
            predictor,
            Arc::clone(&shared),
        );

        transport
            .send_control(TransportControl::new(CONTROL_NETWORK_CHANGED, false))
            .unwrap();
        assert_eq!(
            shared.read().session_telemetry[&sid].roaming_state,
            RoamingState::Roaming
        );

        transport
            .send_control(TransportControl::new(CONTROL_SYSTEM_WAKE, ()))
            .unwrap();
        // Still roaming until network comes back online, then reconnecting
        transport
            .send_control(TransportControl::new(CONTROL_NETWORK_CHANGED, true))
            .unwrap();
        assert_eq!(
            shared.read().session_telemetry[&sid].roaming_state,
            RoamingState::Reconnecting
        );
    }

    #[test]
    fn transport_control_parses_string_network_payload_and_emits_reconnect_state() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let sid = SessionId::new();
        let profile = MoshProfile::new("roam2.example.com");
        let cmd = MoshCommandSpec {
            program: "mosh".to_string(),
            args: vec!["--".to_string(), "roam2.example.com".to_string()],
            uses_wsl: false,
            display_command: "mosh -- roam2.example.com".to_string(),
        };
        let predictor =
            PredictiveEchoEngine::new(MoshPredictMode::Adaptive, PredictionThresholds::default());
        let transport = MoshTransport::new(
            sid,
            profile.to_session_target(),
            cmd,
            predictor,
            Arc::clone(&shared),
        );
        let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel();
        *transport.control_tx.lock() = Some(ctrl_tx);

        transport
            .send_control(TransportControl::new(CONTROL_NETWORK_CHANGED, "offline"))
            .unwrap();
        assert_eq!(
            shared.read().session_telemetry[&sid].roaming_state,
            RoamingState::Roaming
        );

        let mut saw_state = false;
        let mut saw_update = false;
        while let Ok(ev) = ctrl_rx.try_recv() {
            match ev {
                SessionControlEvent::StateChanged(ConnectionState::Reconnecting { attempt: 1 }) => {
                    saw_state = true;
                }
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SessionReconnectUpdate::Reconnecting {
                        attempt: 1,
                        can_cancel: false,
                        ..
                    }) = SessionReconnectUpdate::from_plugin_event(&pe)
                    {
                        saw_update = true;
                    }
                }
                _ => {}
            }
        }
        assert!(saw_state, "expected StateChanged(Reconnecting)");
        assert!(saw_update, "expected SessionReconnectUpdate::Reconnecting");

        // Manual "Reconnect Now" (`CONTROL_SILENT_RECONNECT`) must return Unsupported so
        // PawshWorkbench falls through to `replace_transport` and respawns `mosh-client`.
        let err = transport
            .send_control(TransportControl::new(
                pawsh_core::CONTROL_SILENT_RECONNECT,
                (),
            ))
            .expect_err("MoshTransport must reject CONTROL_SILENT_RECONNECT as Unsupported");
        assert!(
            matches!(err, TransportError::Unsupported(_)),
            "expected TransportError::Unsupported, got: {err:?}"
        );
    }
}
