//! Async SSH connection lifecycle, single-hop `ProxyJump` tunneling, PTY/shell channel
//! I/O pump with bounded flow-control backpressure, and graceful shutdown.

use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::transport::SshTransport;
use crate::transport::auth::authenticate_handle;
use crate::transport::handler::PawshClientHandler;
use crate::types::{SshAuthMethod, SshProfile};
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, SessionControlEvent, SessionId, TerminalSize, TransportError,
};
use russh::client::{self, Config as RusshConfig, Handle};
use russh::{ChannelMsg, Disconnect, SshId};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Internal command channel sent from [`SshTransport`] methods to the active Tokio driver task.
pub(super) enum TransportCommand {
    Write(Vec<u8>),
    Resize(TerminalSize),
    Close,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_ssh_session(
    session_id: SessionId,
    profile: SshProfile,
    initial_size: TerminalSize,
    known_hosts: KnownHostsStore,
    prompts: Arc<SshPromptBroker>,
    connect_timeout: Duration,
    output_tx: mpsc::Sender<Bytes>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<TransportCommand>,
    mut cancel_rx: watch::Receiver<bool>,
    last_error: Arc<Mutex<Option<String>>>,
) {
    let disconnect_reason = Arc::new(Mutex::new(None));
    let mut current_size = initial_size;

    let connect_result = establish_and_authenticate(
        session_id,
        &profile,
        &known_hosts,
        &prompts,
        connect_timeout,
        &output_tx,
        &control_tx,
        Arc::clone(&disconnect_reason),
        &mut cancel_rx,
    )
    .await;

    let (handle, _jump_handle) = match connect_result {
        Ok(pair) => pair,
        Err(TransportError::Closed) => {
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected {
                    reason: Some("cancelled".to_string()),
                },
            ));
            return;
        }
        Err(err) => {
            let msg = err.to_string();
            *last_error.lock() = Some(msg.clone());
            let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Failed { error: msg },
            ));
            return;
        }
    };

    // Apply any Resize commands that arrived while connecting/authenticating.
    while let Ok(cmd) = cmd_rx.try_recv() {
        match cmd {
            TransportCommand::Resize(sz) => current_size = sz,
            TransportCommand::Close => {
                let _ = handle
                    .disconnect(Disconnect::ByApplication, "closed by user", "en")
                    .await;
                let _ = control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected {
                        reason: Some("closed by user".to_string()),
                    },
                ));
                return;
            }
            TransportCommand::Write(_) => {}
        }
    }

    // Open session channel, request PTY, and launch interactive shell.
    let channel = match handle.channel_open_session().await {
        Ok(ch) => ch,
        Err(err) => {
            let msg = format!("failed to open SSH session channel: {err}");
            *last_error.lock() = Some(msg.clone());
            let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Failed { error: msg },
            ));
            let _ = handle
                .disconnect(Disconnect::ByApplication, "channel open failed", "en")
                .await;
            return;
        }
    };

    if profile.forward_agent {
        let _ = channel.agent_forward(false).await;
    }

    if let Err(err) = channel
        .request_pty(
            true,
            "xterm-256color",
            current_size.cols.max(1) as u32,
            current_size.rows.max(1) as u32,
            0,
            0,
            &[],
        )
        .await
    {
        let msg = format!("failed to allocate remote PTY: {err}");
        *last_error.lock() = Some(msg.clone());
        let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Failed { error: msg },
        ));
        let _ = handle
            .disconnect(Disconnect::ByApplication, "pty request failed", "en")
            .await;
        return;
    }

    if let Err(err) = channel.request_shell(true).await {
        let msg = format!("failed to start remote shell: {err}");
        *last_error.lock() = Some(msg.clone());
        let _ = control_tx.send(SessionControlEvent::Error(msg.clone()));
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Failed { error: msg },
        ));
        let _ = handle
            .disconnect(Disconnect::ByApplication, "shell request failed", "en")
            .await;
        return;
    }

    if let Some(ref startup_cmd) = profile.startup_command {
        let trimmed = startup_cmd.trim();
        if !trimmed.is_empty() {
            let payload = format!("{trimmed}\n").into_bytes();
            let _ = channel.data_bytes(payload).await;
        }
    }

    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Connected,
    ));

    let (mut read_half, write_half) = channel.split();
    let mut user_closed = false;
    let mut exit_code: Option<i32> = None;

    loop {
        tokio::select! {
            msg = read_half.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        let chunk = Bytes::copy_from_slice(&data);
                        // Bounded `output_tx.send` naturally applies SSH flow-control backpressure
                        // when the terminal worker falls behind, while staying cancel-safe on close.
                        if !send_output_or_cancel(&output_tx, chunk, &mut cancel_rx).await {
                            user_closed = true;
                            break;
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, ext: _ }) => {
                        let chunk = Bytes::copy_from_slice(&data);
                        if !send_output_or_cancel(&output_tx, chunk, &mut cancel_rx).await {
                            user_closed = true;
                            break;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_code = Some(exit_status as i32);
                        let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, error_message, .. }) => {
                        let reason = if error_message.is_empty() {
                            format!("terminated by signal {signal_name:?}")
                        } else {
                            format!("terminated by signal {signal_name:?}: {error_message}")
                        };
                        *disconnect_reason.lock() = Some(reason);
                        let _ = control_tx.send(SessionControlEvent::Exited { code: None });
                    }
                    Some(ChannelMsg::Eof) => {
                        tracing::debug!(%session_id, "SSH channel received EOF");
                    }
                    Some(ChannelMsg::Close) | None => {
                        break;
                    }
                    Some(ChannelMsg::Failure) => {
                        tracing::warn!(%session_id, "SSH channel request failed");
                    }
                    Some(_) => {}
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(TransportCommand::Write(bytes)) => {
                        if let Err(err) = write_half.data_bytes(bytes).await {
                            tracing::debug!(?err, "SSH channel write failed");
                            *disconnect_reason.lock() = Some(format!("write failed: {err}"));
                            break;
                        }
                    }
                    Some(TransportCommand::Resize(new_size)) => {
                        if let Err(err) = write_half
                            .window_change(
                                new_size.cols.max(1) as u32,
                                new_size.rows.max(1) as u32,
                                new_size.pixel_width() as u32,
                                new_size.pixel_height() as u32,
                            )
                            .await
                        {
                            tracing::debug!(?err, "SSH window_change failed");
                        }
                    }
                    Some(TransportCommand::Close) | None => {
                        user_closed = true;
                        break;
                    }
                }
            }
            _ = wait_cancelled(&mut cancel_rx) => {
                user_closed = true;
                break;
            }
        }
    }

    if user_closed {
        let _ = write_half.eof().await;
        let _ = write_half.close().await;
        let _ = handle
            .disconnect(Disconnect::ByApplication, "closed by user", "en")
            .await;
    } else {
        let _ = handle
            .disconnect(Disconnect::ByApplication, "session closed", "en")
            .await;
    }

    if let Some(jump) = _jump_handle {
        let _ = jump
            .disconnect(Disconnect::ByApplication, "session closed", "en")
            .await;
    }

    let reason = if user_closed {
        Some("closed by user".to_string())
    } else {
        disconnect_reason
            .lock()
            .clone()
            .or_else(|| exit_code.map(|c| format!("exited with status {c}")))
    };

    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Disconnected { reason },
    ));
}

async fn send_output_or_cancel(
    output_tx: &mpsc::Sender<Bytes>,
    chunk: Bytes,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        biased;
        _ = wait_cancelled(cancel_rx) => false,
        res = output_tx.send(chunk) => res.is_ok(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn establish_and_authenticate(
    session_id: SessionId,
    profile: &SshProfile,
    known_hosts: &KnownHostsStore,
    prompts: &Arc<SshPromptBroker>,
    connect_timeout: Duration,
    output_tx: &mpsc::Sender<Bytes>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    disconnect_reason: Arc<Mutex<Option<String>>>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<
    (
        Handle<PawshClientHandler>,
        Option<Handle<PawshClientHandler>>,
    ),
    TransportError,
> {
    let config = build_russh_config(profile);

    // Optional single-hop ProxyJump tunnel via direct-tcpip.
    let (mut handle, jump_handle) = if let Some(ref jump_spec) = profile.jump_host
        && !jump_spec.trim().is_empty()
        && !jump_spec.trim().eq_ignore_ascii_case("none")
    {
        let (jump_user, jump_host, jump_port) = parse_jump_spec(jump_spec, &profile.username);
        let jump_profile = {
            let mut p = SshProfile::new(jump_host.clone(), jump_host.clone(), jump_user);
            p.port = jump_port;
            p.auth = SshAuthMethod::Auto;
            p.identity_file = profile.identity_file.clone();
            p.keepalive_interval_secs = profile.keepalive_interval_secs;
            p
        };

        let jump_tcp = tokio::select! {
            res = SshTransport::dial_tcp(&jump_profile.host, jump_profile.port, connect_timeout) => res?,
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };
        let jump_handler = PawshClientHandler {
            session_id,
            host: jump_profile.host.clone(),
            port: jump_profile.port,
            forward_agent: false,
            known_hosts: known_hosts.clone(),
            prompts: Arc::clone(prompts),
            output_tx: output_tx.clone(),
            control_tx: control_tx.clone(),
            disconnect_reason: Arc::new(Mutex::new(None)),
        };
        let mut jump_handle = tokio::select! {
            res = client::connect_stream(build_russh_config(&jump_profile), jump_tcp, jump_handler) => {
                res.map_err(TransportError::from)?
            }
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };

        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Authenticating,
        ));
        tokio::select! {
            res = authenticate_handle(&mut jump_handle, session_id, &jump_profile, prompts, control_tx) => res?,
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };

        let direct_channel = jump_handle
            .channel_open_direct_tcpip(&profile.host, profile.port as u32, "127.0.0.1", 0)
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "ProxyJump direct-tcpip to {}:{} failed: {err}",
                    profile.host, profile.port
                ))
            })?;

        let target_handler = PawshClientHandler {
            session_id,
            host: profile.host.clone(),
            port: profile.port,
            forward_agent: profile.forward_agent,
            known_hosts: known_hosts.clone(),
            prompts: Arc::clone(prompts),
            output_tx: output_tx.clone(),
            control_tx: control_tx.clone(),
            disconnect_reason,
        };

        let target_handle = tokio::select! {
            res = client::connect_stream(config, direct_channel.into_stream(), target_handler) => {
                res.map_err(TransportError::from)?
            }
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };
        (target_handle, Some(jump_handle))
    } else {
        let tcp_stream = tokio::select! {
            res = SshTransport::dial_tcp(&profile.host, profile.port, connect_timeout) => res?,
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };
        let handler = PawshClientHandler {
            session_id,
            host: profile.host.clone(),
            port: profile.port,
            forward_agent: profile.forward_agent,
            known_hosts: known_hosts.clone(),
            prompts: Arc::clone(prompts),
            output_tx: output_tx.clone(),
            control_tx: control_tx.clone(),
            disconnect_reason,
        };
        let target_handle = tokio::select! {
            res = client::connect_stream(config, tcp_stream, handler) => {
                res.map_err(TransportError::from)?
            }
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };
        (target_handle, None)
    };

    let _ = control_tx.send(SessionControlEvent::StateChanged(
        ConnectionState::Authenticating,
    ));

    tokio::select! {
        res = authenticate_handle(&mut handle, session_id, profile, prompts, control_tx) => res?,
        _ = wait_cancelled(cancel_rx) => {
            let _ = handle.disconnect(Disconnect::AuthCancelledByUser, "cancelled", "en").await;
            return Err(TransportError::Closed);
        }
    };

    Ok((handle, jump_handle))
}

fn build_russh_config(profile: &SshProfile) -> Arc<RusshConfig> {
    let keepalive_interval = profile
        .keepalive_interval_secs
        .filter(|&secs| secs > 0)
        .map(Duration::from_secs);

    Arc::new(RusshConfig {
        client_id: SshId::Standard(Cow::Borrowed("SSH-2.0-Pawsh_0.1.0")),
        keepalive_interval,
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    })
}

async fn wait_cancelled(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
}

/// Parses an OpenSSH `ProxyJump` target (`[user@]host[:port]` or `[user@][ipv6]:port`).
pub(super) fn parse_jump_spec(spec: &str, default_user: &str) -> (String, String, u16) {
    // If comma-separated jump chain is given, connect to the first hop.
    let first_hop = spec.split(',').next().unwrap_or(spec).trim();
    let (user, host_port) = match first_hop.split_once('@') {
        Some((u, rest)) if !u.is_empty() => (u.to_string(), rest),
        _ => (default_user.to_string(), first_hop),
    };

    if let Some(rest) = host_port.strip_prefix('[')
        && let Some((ipv6, after)) = rest.split_once(']')
    {
        let port = after
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(22);
        return (user, ipv6.to_string(), port);
    }

    if let Some((host, port_str)) = host_port.rsplit_once(':')
        && !host.contains(':')
        && let Ok(port) = port_str.parse::<u16>()
    {
        return (user, host.to_string(), port);
    }

    (user, host_port.to_string(), 22)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proxy_jump_specs() {
        assert_eq!(
            parse_jump_spec("bastion.example.com", "alice"),
            ("alice".into(), "bastion.example.com".into(), 22)
        );
        assert_eq!(
            parse_jump_spec("jump@bastion.example.com:2222", "alice"),
            ("jump".into(), "bastion.example.com".into(), 2222)
        );
        assert_eq!(
            parse_jump_spec("ops@[::1]:2200,hop2", "alice"),
            ("ops".into(), "::1".into(), 2200)
        );
    }

    #[tokio::test]
    async fn bounded_output_sender_unblocks_immediately_on_cancel() {
        let (tx, _rx) = mpsc::channel::<Bytes>(1);
        let (cancel_tx, mut cancel_rx) = watch::channel(false);

        // Fill the bounded channel to capacity.
        assert!(send_output_or_cancel(&tx, Bytes::from_static(b"first"), &mut cancel_rx).await);

        let blocked = tokio::spawn(async move {
            send_output_or_cancel(&tx, Bytes::from_static(b"second"), &mut cancel_rx).await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!blocked.is_finished(), "bounded channel should apply backpressure");

        cancel_tx.send(true).unwrap();
        let sent = tokio::time::timeout(Duration::from_secs(1), blocked)
            .await
            .expect("cancel must unblock backpressured send")
            .unwrap();
        assert!(!sent);
    }
}
