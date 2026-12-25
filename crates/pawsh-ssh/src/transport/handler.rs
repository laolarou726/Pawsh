//! `russh::client::Handler` implementation for host-key verification, auth banners,
//! cross-platform agent forwarding, incoming `-R` remote port forwarding, and disconnect reporting.

use crate::agent::{SshAgentPreference, connect_forward_agent_stream};
use crate::known_hosts::{HostKeyVerification, KnownHostsStore};
use crate::prompts::SshPromptBroker;
use crate::session::RemoteForwardRegistry;
use crate::transport::proxy::format_socket_addr;
use crate::transport::x11::{X11ForwardingConfig, connect_x11_target};
use crate::tunnels::CountingIo;
use crate::types::{HostKeyDecision, HostKeyStatus};
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use russh::client::{ChannelOpenHandle, DisconnectReason, Handler, Msg, Session};
use russh::keys::PublicKeyOrCertificate;
use russh::{Channel, ChannelOpenFailure};
use std::sync::Arc;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

/// Custom error type for [`PawshClientHandler`] so host-key rejection and user cancellation
/// propagate cleanly out of `russh::client::connect_stream`.
#[derive(Debug, Error)]
pub(crate) enum SshHandlerError {
    #[error(transparent)]
    Russh(#[from] russh::Error),
    #[error("host key rejected: {0}")]
    HostKeyRejected(String),
    #[error("connection cancelled by user")]
    Cancelled,
}

impl From<SshHandlerError> for TransportError {
    fn from(err: SshHandlerError) -> Self {
        match err {
            SshHandlerError::HostKeyRejected(msg) => TransportError::HostKeyRejected(msg),
            SshHandlerError::Cancelled => TransportError::Closed,
            SshHandlerError::Russh(russh::Error::UnknownKey) => {
                TransportError::HostKeyRejected("server host key rejected".to_string())
            }
            SshHandlerError::Russh(other) => TransportError::ConnectionFailed(other.to_string()),
        }
    }
}

pub(crate) struct PawshClientHandler {
    pub(crate) session_id: SessionId,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) forward_agent: bool,
    pub(crate) agent_preference: SshAgentPreference,
    pub(crate) known_hosts: KnownHostsStore,
    pub(crate) prompts: Arc<SshPromptBroker>,
    pub(crate) output_tx: mpsc::Sender<Bytes>,
    pub(crate) control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    pub(crate) disconnect_reason: Arc<Mutex<Option<String>>>,
    pub(crate) remote_forwards: Arc<RemoteForwardRegistry>,
    /// Active X11 forwarding display target for server-initiated `"x11"` channels.
    pub(crate) x11_forwarding: Option<X11ForwardingConfig>,
    /// When `true` (silent reconnect), suppress auth banners to avoid cluttering terminal scrollback.
    pub(crate) silent_banner: bool,
}

impl Handler for PawshClientHandler {
    type Error = SshHandlerError;

    async fn auth_banner(
        &mut self,
        banner: &str,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.silent_banner && !banner.is_empty() {
            let normalized = banner.replace("\r\n", "\n").replace('\n', "\r\n");
            let _ = self.output_tx.send(Bytes::from(normalized)).await;
        }
        Ok(())
    }

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let pubkey = server_public_key.public_key();
        let verification = self
            .known_hosts
            .verify_server_key_async(&self.host, self.port, server_public_key)
            .await
            .map_err(|err| {
                SshHandlerError::HostKeyRejected(format!(
                    "failed to verify known_hosts for {}:{}: {err}",
                    self.host, self.port
                ))
            })?;

        match verification {
            HostKeyVerification::Trusted => Ok(true),
            HostKeyVerification::Revoked {
                fingerprint,
                key_type,
            } => Err(SshHandlerError::HostKeyRejected(format!(
                "host key for {}:{} ({key_type} {fingerprint}) is marked @revoked in known_hosts",
                self.host, self.port
            ))),
            HostKeyVerification::CertificateInvalid {
                reason,
                fingerprint,
                key_type,
            } => Err(SshHandlerError::HostKeyRejected(format!(
                "host certificate for {}:{} ({key_type} {fingerprint}) failed verification: {reason}",
                self.host, self.port
            ))),
            HostKeyVerification::Unknown {
                fingerprint,
                key_type,
            } => {
                let decision = self
                    .prompts
                    .request_host_key(
                        &self.control_tx,
                        self.session_id,
                        self.host.clone(),
                        self.port,
                        key_type,
                        fingerprint,
                        HostKeyStatus::Unknown,
                    )
                    .await
                    .map_err(|_| SshHandlerError::Cancelled)?;

                match decision {
                    HostKeyDecision::AcceptOnce => Ok(true),
                    HostKeyDecision::AcceptAndSave => {
                        if let Err(err) = self
                            .known_hosts
                            .trust_and_append_async(&self.host, self.port, &pubkey)
                            .await
                        {
                            tracing::warn!(?err, "failed to append trusted key to known_hosts");
                            let _ = self.control_tx.send(SessionControlEvent::Error(format!(
                                "Warning: could not save host key to known_hosts: {err}"
                            )));
                        }
                        Ok(true)
                    }
                    HostKeyDecision::Reject => {
                        tracing::warn!(
                            session_id = %self.session_id,
                            host = %self.host,
                            port = self.port,
                            "SSH unknown host key rejected by user"
                        );
                        Err(SshHandlerError::HostKeyRejected(format!(
                            "{}:{} (rejected by user)",
                            self.host, self.port
                        )))
                    }
                }
            }
            HostKeyVerification::Mismatch {
                expected_fingerprint,
                actual_fingerprint,
                key_type,
            } => {
                // Always surface the MITM mismatch alert to the UI (safe default: Reject).
                tracing::warn!(
                    session_id = %self.session_id,
                    host = %self.host,
                    port = self.port,
                    expected = %expected_fingerprint,
                    actual = %actual_fingerprint,
                    "SSH host key mismatch detected"
                );
                let decision = self
                    .prompts
                    .request_host_key(
                        &self.control_tx,
                        self.session_id,
                        self.host.clone(),
                        self.port,
                        key_type,
                        actual_fingerprint,
                        HostKeyStatus::Mismatch {
                            expected_fingerprint: expected_fingerprint.clone(),
                        },
                    )
                    .await
                    .map_err(|_| SshHandlerError::Cancelled)?;

                match decision {
                    HostKeyDecision::Reject => Err(SshHandlerError::HostKeyRejected(format!(
                        "host key mismatch for {}:{} (expected {expected_fingerprint})",
                        self.host, self.port
                    ))),
                    HostKeyDecision::AcceptOnce => Ok(true),
                    HostKeyDecision::AcceptAndSave => {
                        if let Err(err) = self
                            .known_hosts
                            .replace_host_key_async(&self.host, self.port, &pubkey)
                            .await
                        {
                            tracing::warn!(?err, "failed to replace host key in known_hosts");
                            let _ = self.control_tx.send(SessionControlEvent::Error(format!(
                                "Warning: could not update known_hosts: {err}"
                            )));
                        }
                        Ok(true)
                    }
                }
            }
        }
    }

    async fn server_channel_open_agent_forward(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if !self.forward_agent || matches!(self.agent_preference, SshAgentPreference::Disabled) {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }

        if let Some(mut agent_stream) = connect_forward_agent_stream(&self.agent_preference).await {
            reply.accept().await;
            let mut channel_stream = channel.into_stream();
            tokio::spawn(async move {
                let _ = tokio::io::copy_bidirectional(&mut channel_stream, &mut agent_stream).await;
            });
            return Ok(());
        }

        reply.reject(ChannelOpenFailure::ConnectFailed).await;
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        channel: Channel<Msg>,
        originator_address: &str,
        originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(ref x11_cfg) = self.x11_forwarding else {
            tracing::debug!(
                originator_address,
                originator_port,
                "rejecting unexpected x11 channel when ForwardX11 is disabled"
            );
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };

        match connect_x11_target(&x11_cfg.target).await {
            Ok(mut local_x11) => {
                reply.accept().await;
                let mut channel_stream = channel.into_stream();
                tokio::spawn(async move {
                    let _ =
                        tokio::io::copy_bidirectional(&mut channel_stream, &mut local_x11).await;
                });
            }
            Err(err) => {
                tracing::debug!(
                    display = %x11_cfg.display,
                    %err,
                    "failed to connect to local X11 server for forwarded channel"
                );
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<Msg>,
        connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(target) = u16::try_from(connected_port)
            .ok()
            .and_then(|port| self.remote_forwards.lookup(connected_address, port))
        else {
            tracing::debug!(
                connected_address,
                connected_port,
                "rejecting unmapped forwarded-tcpip channel"
            );
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };

        if *target.cancel_rx.borrow() {
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }

        let addr = format_socket_addr(&target.local_host, target.local_port);
        match TcpStream::connect(&addr).await {
            Ok(local_stream) => {
                let _ = local_stream.set_nodelay(true);
                reply.accept().await;
                let counters = Arc::clone(&target.counters);
                let mut cancel_rx = target.cancel_rx.clone();
                tokio::spawn(async move {
                    let _guard = counters.enter_connection();
                    let mut counted_local =
                        CountingIo::wrap_local(local_stream, Arc::clone(&counters));
                    let mut remote_stream = channel.into_stream();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut counted_local, &mut remote_stream) => {}
                        () = async {
                            if *cancel_rx.borrow() {
                                return;
                            }
                            while cancel_rx.changed().await.is_ok() {
                                if *cancel_rx.borrow() {
                                    break;
                                }
                            }
                        } => {}
                    }
                });
            }
            Err(err) => {
                target.counters.record_failed();
                tracing::debug!(%addr, %err, "remote forward local dial failed");
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                let msg = if info.message.is_empty() {
                    format!("{:?}", info.reason_code)
                } else {
                    info.message
                };
                *self.disconnect_reason.lock() = Some(msg);
                Ok(())
            }
            DisconnectReason::Error(err) => {
                *self.disconnect_reason.lock() = Some(err.to_string());
                Err(err)
            }
        }
    }
}
