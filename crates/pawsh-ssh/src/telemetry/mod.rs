//! Lightweight SSH remote host telemetry collector running on a dedicated, pausable
//! non-PTY `exec` channel (zero impact on the interactive terminal).

pub mod parser;

pub use parser::{
    RawCounters, RemoteHostStaticInfo, RemoteTelemetrySample, TELEM_PREFIX, TelemetryDeltaState,
    TelemetryWireLine, build_probe_command, parse_telemetry_line,
};

use crate::session::LiveSshSession;
use pawsh_core::TransportError;
use russh::ChannelMsg;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Default timeout waiting for the remote host's first `PAWSH_TELEM_V1` frame before
/// classifying the target as unsupported (e.g. network appliances, restricted shells).
const INITIAL_HEADER_TIMEOUT: Duration = Duration::from_secs(6);

/// Live state published by [`RemoteTelemetryHandle`] via a `tokio::sync::watch` channel.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "Active is the primary steady-state status variant published over watch channel"
)]
pub enum RemoteTelemetryStatus {
    Connecting,
    Paused,
    Active {
        info: RemoteHostStaticInfo,
        latest: Option<RemoteTelemetrySample>,
    },
    Unsupported {
        reason: String,
    },
    Stopped,
}

/// Handle controlling a background remote telemetry stream attached to a [`LiveSshSession`].
///
/// Automatically pauses/resumes cleanly (releasing the remote `exec` channel while paused),
/// re-attaches automatically across silent SSH reconnect epochs, and gracefully degrades to
/// [`RemoteTelemetryStatus::Unsupported`] on non-POSIX or restricted targets.
pub struct RemoteTelemetryHandle {
    status_rx: watch::Receiver<RemoteTelemetryStatus>,
    paused_tx: watch::Sender<bool>,
    stop_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl RemoteTelemetryHandle {
    /// Starts streaming remote host telemetry every `interval` (clamped to `1..=60` seconds).
    pub fn start(session: LiveSshSession, interval: Duration) -> Self {
        let interval_secs = interval.as_secs().clamp(1, 60);
        let (status_tx, status_rx) = watch::channel(RemoteTelemetryStatus::Connecting);
        let (paused_tx, paused_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);

        let task = tokio::spawn(run_telemetry_loop(
            session,
            interval_secs,
            status_tx,
            paused_rx,
            stop_rx,
        ));

        Self {
            status_rx,
            paused_tx,
            stop_tx,
            task,
        }
    }

    /// Returns a cloned watch receiver for UI subscription without extra channels.
    pub fn subscribe(&self) -> watch::Receiver<RemoteTelemetryStatus> {
        self.status_rx.clone()
    }

    /// Returns the most recently published [`RemoteTelemetryStatus`].
    pub fn current_status(&self) -> RemoteTelemetryStatus {
        self.status_rx.borrow().clone()
    }

    /// Pauses or resumes telemetry collection (closes remote exec channel while paused).
    pub fn set_paused(&self, paused: bool) {
        let _ = self.paused_tx.send(paused);
    }

    /// Permanently stops the telemetry collector and closes its remote exec channel.
    pub fn stop(self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

impl Drop for RemoteTelemetryHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        self.task.abort();
    }
}

/// Collects a single one-shot telemetry snapshot (`INFO` + `STAT`) from `session`.
pub async fn collect_once(
    session: &LiveSshSession,
    timeout: Duration,
) -> Result<(RemoteHostStaticInfo, Option<RemoteTelemetrySample>), TransportError> {
    let cmd = build_probe_command(1, true);
    let out = session.exec_oneshot(&cmd, timeout).await?;
    let stdout = out.stdout_lossy();
    let mut info: Option<RemoteHostStaticInfo> = None;
    let mut delta = TelemetryDeltaState::new();
    let mut sample: Option<RemoteTelemetrySample> = None;

    for line in stdout.lines() {
        match parse_telemetry_line(line) {
            Some(TelemetryWireLine::Info(i)) => info = Some(i),
            Some(TelemetryWireLine::Stat(raw)) => sample = Some(delta.push(raw)),
            Some(TelemetryWireLine::Unsupported(reason)) => {
                return Err(TransportError::Unsupported(reason));
            }
            None => {}
        }
    }

    let info = info.ok_or_else(|| {
        TransportError::Unsupported(
            "remote host did not emit PAWSH_TELEM_V1 telemetry header".to_string(),
        )
    })?;
    Ok((info, sample))
}

async fn run_telemetry_loop(
    session: LiveSshSession,
    interval_secs: u64,
    status_tx: watch::Sender<RemoteTelemetryStatus>,
    mut paused_rx: watch::Receiver<bool>,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut epoch_rx = session.subscribe_epoch();
    let cmd = build_probe_command(interval_secs, false);

    loop {
        if *stop_rx.borrow() {
            let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
            return;
        }

        // Wait while paused (zero remote SSH traffic when telemetry UI is hidden).
        if *paused_rx.borrow() {
            let _ = status_tx.send(RemoteTelemetryStatus::Paused);
            loop {
                tokio::select! {
                    biased;
                    () = wait_flag(&mut stop_rx) => {
                        let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                        return;
                    }
                    res = paused_rx.changed() => {
                        if res.is_err() {
                            let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                            return;
                        }
                        if !*paused_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        }

        if !session.is_connected() {
            // Wait for reconnect epoch or stop.
            let _ = status_tx.send(RemoteTelemetryStatus::Connecting);
            tokio::select! {
                biased;
                () = wait_flag(&mut stop_rx) => {
                    let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                    return;
                }
                res = epoch_rx.changed() => {
                    if res.is_err() {
                        let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                        return;
                    }
                    continue;
                }
            }
        }

        let _ = status_tx.send(RemoteTelemetryStatus::Connecting);
        let channel = match session.open_session_channel().await {
            Ok(ch) => ch,
            Err(err) => {
                // If session dropped, wait for reconnect; otherwise mark unsupported.
                if !session.is_connected() {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
                let _ = status_tx.send(RemoteTelemetryStatus::Unsupported {
                    reason: format!("exec channel unavailable: {err}"),
                });
                return;
            }
        };

        if let Err(err) = channel.exec(true, cmd.as_bytes().to_vec()).await {
            let _ = status_tx.send(RemoteTelemetryStatus::Unsupported {
                reason: format!("remote host rejected telemetry exec: {err}"),
            });
            return;
        }

        let mut line_buf = Vec::with_capacity(512);
        let mut host_info: Option<RemoteHostStaticInfo> = None;
        let mut delta = TelemetryDeltaState::new();
        let mut channel = channel;
        let mut current_epoch = session.epoch();
        let header_deadline = tokio::time::Instant::now() + INITIAL_HEADER_TIMEOUT;

        let stream_outcome: StreamOutcome = 'stream: loop {
            tokio::select! {
                biased;
                () = wait_flag(&mut stop_rx) => {
                    let _ = channel.close().await;
                    break StreamOutcome::Stop;
                }
                res = paused_rx.changed() => {
                    if res.is_err() {
                        let _ = channel.close().await;
                        break StreamOutcome::Stop;
                    }
                    if *paused_rx.borrow() {
                        let _ = channel.close().await;
                        break StreamOutcome::Paused;
                    }
                }
                res = epoch_rx.changed() => {
                    if res.is_ok() && *epoch_rx.borrow() > current_epoch {
                        current_epoch = *epoch_rx.borrow();
                        let _ = channel.close().await;
                        break StreamOutcome::Reconnect;
                    }
                }
                () = tokio::time::sleep_until(header_deadline), if host_info.is_none() => {
                    let _ = channel.close().await;
                    break StreamOutcome::Unsupported(
                        "timed out waiting for remote telemetry header".to_string(),
                    );
                }
                msg = channel.wait() => {
                    match msg {
                        Some(ChannelMsg::Data { data }) => {
                            line_buf.extend_from_slice(&data);
                            while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                                let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                                let text = String::from_utf8_lossy(&raw_line);
                                match parse_telemetry_line(&text) {
                                    Some(TelemetryWireLine::Info(info)) => {
                                        host_info = Some(info.clone());
                                        let _ = status_tx.send(RemoteTelemetryStatus::Active {
                                            info,
                                            latest: None,
                                        });
                                    }
                                    Some(TelemetryWireLine::Stat(counters)) => {
                                        let sample = delta.push(counters);
                                        let info = host_info.clone().unwrap_or_default();
                                        let _ = status_tx.send(RemoteTelemetryStatus::Active {
                                            info,
                                            latest: Some(sample),
                                        });
                                    }
                                    Some(TelemetryWireLine::Unsupported(reason)) => {
                                        let _ = channel.close().await;
                                        break 'stream StreamOutcome::Unsupported(reason);
                                    }
                                    None => {}
                                }
                            }
                            // Guard against runaway output from a non-standard remote shell.
                            if line_buf.len() > 16 * 1024 {
                                let _ = channel.close().await;
                                break StreamOutcome::Unsupported(
                                    "remote shell produced non-telemetry output".to_string(),
                                );
                            }
                        }
                        Some(ChannelMsg::Failure) => {
                            break StreamOutcome::Unsupported(
                                "remote server rejected telemetry command".to_string(),
                            );
                        }
                        Some(ChannelMsg::Close) | None => {
                            if host_info.is_none() {
                                break StreamOutcome::Unsupported(
                                    "remote telemetry command exited without producing data".to_string(),
                                );
                            }
                            break StreamOutcome::Reconnect;
                        }
                        _ => {}
                    }
                }
            }
        };

        match stream_outcome {
            StreamOutcome::Stop => {
                let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                return;
            }
            StreamOutcome::Paused => {
                // Loop back to top which enters paused state cleanly.
            }
            StreamOutcome::Unsupported(reason) => {
                let _ = status_tx.send(RemoteTelemetryStatus::Unsupported { reason });
                return;
            }
            StreamOutcome::Reconnect => {
                // Wait briefly before re-opening after a reconnect or transient exec EOF.
                tokio::select! {
                    () = wait_flag(&mut stop_rx) => {
                        let _ = status_tx.send(RemoteTelemetryStatus::Stopped);
                        return;
                    }
                    () = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        }
    }
}

enum StreamOutcome {
    Stop,
    Paused,
    Reconnect,
    Unsupported(String),
}

async fn wait_flag(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}
