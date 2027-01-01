//! `russh::client::Handler` implementation for host-key verification, auth banners,
//! cross-platform agent forwarding, incoming `-R` remote port forwarding, and disconnect reporting.

use crate::agent::{SshAgentPreference, connect_forward_agent_stream};
use crate::connection_info::SshConnectionInfo;
use crate::known_hosts::{HostKeyPolicyOutcome, KnownHostsStore};
use crate::prompts::SshPromptBroker;
use crate::session::RemoteForwardRegistry;
use crate::transport::proxy::format_socket_addr;
use crate::transport::x11::{
    X11_LOCAL_CONNECT_TIMEOUT, X11_SETUP_READ_TIMEOUT, X11ForwardingConfig, proxy_x11_channel,
};
use crate::tunnels::CountingIo;
use crate::types::{HostKeyDecision, HostKeyStatus, SSH_TRANSPORT_ID, SshPluginEvent};
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use russh::client::{ChannelOpenHandle, DisconnectReason, Handler, Msg, Session};
use russh::keys::PublicKeyOrCertificate;
use russh::{Channel, ChannelOpenFailure, Names};
use std::sync::Arc;
use thiserror::Error;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// RAII guard that signals when `PawshClientHandler::check_server_key` is paused awaiting an
/// interactive user host-key decision so handshake `ConnectTimeout` timers suspend cleanly.
struct PromptActiveGuard<'a> {
    tx: Option<&'a watch::Sender<bool>>,
}

impl<'a> PromptActiveGuard<'a> {
    fn activate(tx: Option<&'a watch::Sender<bool>>) -> Self {
        if let Some(tx) = tx {
            let _ = tx.send(true);
        }
        Self { tx }
    }
}

impl Drop for PromptActiveGuard<'_> {
    fn drop(&mut self) {
        if let Some(tx) = self.tx {
            let _ = tx.send(false);
        }
    }
}

/// Custom error type for [`PawshClientHandler`] so host-key rejection and user cancellation
/// propagate cleanly out of `russh::client::connect_stream`.
#[derive(Debug, Error)]
pub(crate) enum SshHandlerError {
    #[error(transparent)]
    Russh(#[from] russh::Error),
    #[error("host key rejected: {0}")]
    HostKeyRejected(String),
    #[error("{0}")]
    PromptTimedOut(String),
    #[error("connection cancelled by user")]
    Cancelled,
}

impl From<SshHandlerError> for TransportError {
    fn from(err: SshHandlerError) -> Self {
        match err {
            SshHandlerError::HostKeyRejected(msg) => TransportError::HostKeyRejected(msg),
            SshHandlerError::PromptTimedOut(msg) => TransportError::ConnectionFailed(msg),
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
    pub(crate) username: String,
    pub(crate) jump_host: Option<String>,
    pub(crate) forward_agent: bool,
    pub(crate) agent_preference: SshAgentPreference,
    pub(crate) known_hosts: KnownHostsStore,
    pub(crate) prompts: Arc<SshPromptBroker>,
    pub(crate) output_tx: mpsc::Sender<Bytes>,
    pub(crate) control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    pub(crate) disconnect_reason: Arc<Mutex<Option<String>>>,
    pub(crate) remote_forwards: Arc<RemoteForwardRegistry>,
    /// Active X11 forwarding display target for server-initiated `"x11"` channels.
    pub(crate) x11_forwarding: Option<Arc<X11ForwardingConfig>>,
    /// When `true` (silent reconnect), suppress auth banners to avoid cluttering terminal scrollback.
    pub(crate) silent_banner: bool,
    /// Optional watch channel toggled to `true` while awaiting an interactive host-key prompt so
    /// the outer handshake `ConnectTimeout` pauses instead of killing an active user prompt.
    pub(crate) prompt_active_tx: Option<watch::Sender<bool>>,
    /// Target-host negotiated KEX metadata slot (`None` for intermediate `ProxyJump` hops so hop
    /// negotiation never leaks into the target session's status bar).
    pub(crate) connection_info: Option<Arc<RwLock<Option<SshConnectionInfo>>>>,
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
        let outcome = self
            .known_hosts
            .evaluate_server_key_policy_async(&self.host, self.port, server_public_key)
            .await
            .map_err(|err| {
                SshHandlerError::HostKeyRejected(format!(
                    "failed to verify known_hosts for {}:{}: {err}",
                    self.host, self.port
                ))
            })?;

        match outcome {
            HostKeyPolicyOutcome::Accept => Ok(true),
            HostKeyPolicyOutcome::AcceptAndSaveNew => {
                tracing::info!(
                    session_id = %self.session_id,
                    host = %self.host,
                    port = self.port,
                    host_key_alias = ?self.known_hosts.host_key_alias(),
                    "StrictHostKeyChecking=accept-new automatically accepted and recorded new host key"
                );
                if let Err(err) = self
                    .known_hosts
                    .trust_and_append_async(&self.host, self.port, &pubkey)
                    .await
                {
                    tracing::warn!(?err, "failed to append accepted host key to known_hosts");
                    let _ = self.control_tx.send(SessionControlEvent::Error(format!(
                        "Warning: could not save host key to known_hosts: {err}"
                    )));
                }
                Ok(true)
            }
            HostKeyPolicyOutcome::BypassWithWarning {
                fingerprint,
                key_type,
            } => {
                tracing::warn!(
                    session_id = %self.session_id,
                    host = %self.host,
                    port = self.port,
                    host_key_alias = ?self.known_hosts.host_key_alias(),
                    %key_type,
                    %fingerprint,
                    "SECURITY WARNING: StrictHostKeyChecking=no bypassed SSH host key verification"
                );
                Ok(true)
            }
            HostKeyPolicyOutcome::Reject { reason } => {
                tracing::warn!(
                    session_id = %self.session_id,
                    host = %self.host,
                    port = self.port,
                    %reason,
                    "SSH host key rejected by known_hosts policy"
                );
                Err(SshHandlerError::HostKeyRejected(reason))
            }
            HostKeyPolicyOutcome::Prompt {
                host,
                port,
                key_type,
                fingerprint,
                status,
            } => {
                let is_mismatch = matches!(status, HostKeyStatus::Mismatch { .. });
                if let HostKeyStatus::Mismatch {
                    ref expected_fingerprint,
                } = status
                {
                    tracing::warn!(
                        session_id = %self.session_id,
                        host = %host,
                        port,
                        expected = %expected_fingerprint,
                        actual = %fingerprint,
                        "SSH host key mismatch detected"
                    );
                }
                let expected_for_err = match &status {
                    HostKeyStatus::Mismatch {
                        expected_fingerprint,
                    } => Some(expected_fingerprint.clone()),
                    HostKeyStatus::Unknown => None,
                };
                let decision = {
                    let _prompt_guard = PromptActiveGuard::activate(self.prompt_active_tx.as_ref());
                    self.prompts
                        .request_host_key(
                            &self.control_tx,
                            self.session_id,
                            host.clone(),
                            port,
                            key_type,
                            fingerprint,
                            status,
                        )
                        .await
                }
                .map_err(|err| match err {
                    TransportError::Closed => SshHandlerError::Cancelled,
                    other => SshHandlerError::PromptTimedOut(other.to_string()),
                })?;

                match decision {
                    HostKeyDecision::AcceptOnce => Ok(true),
                    HostKeyDecision::AcceptAndSave => {
                        let save_res = if is_mismatch {
                            self.known_hosts
                                .replace_host_key_async(&self.host, self.port, &pubkey)
                                .await
                        } else {
                            self.known_hosts
                                .trust_and_append_async(&self.host, self.port, &pubkey)
                                .await
                        };
                        if let Err(err) = save_res {
                            tracing::warn!(?err, "failed to save trusted host key to known_hosts");
                            let _ = self.control_tx.send(SessionControlEvent::Error(format!(
                                "Warning: could not update known_hosts: {err}"
                            )));
                        }
                        Ok(true)
                    }
                    HostKeyDecision::Reject => {
                        if let Some(expected) = expected_for_err {
                            Err(SshHandlerError::HostKeyRejected(format!(
                                "host key mismatch for {host}:{port} (expected {expected})"
                            )))
                        } else {
                            tracing::warn!(
                                session_id = %self.session_id,
                                host = %host,
                                port,
                                "SSH unknown host key rejected by user"
                            );
                            Err(SshHandlerError::HostKeyRejected(format!(
                                "{host}:{port} (rejected by user)"
                            )))
                        }
                    }
                }
            }
        }
    }

    async fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        names: &Names,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let Some(ref slot) = self.connection_info else {
            return Ok(());
        };
        let rekey_count = slot
            .read()
            .as_ref()
            .map_or(0, |prev| prev.rekey_count.saturating_add(1));
        let info = SshConnectionInfo::from_russh_kex(names, session.remote_sshid(), rekey_count);
        *slot.write() = Some(info.clone());
        let endpoint = if self.username.trim().is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("{}@{}:{}", self.username, self.host, self.port)
        };
        let core_info = info.to_session_connection_info(&endpoint, self.jump_host.as_deref());
        let _ = self.control_tx.send(SessionControlEvent::PluginEvent(
            core_info.into_plugin_event(SSH_TRANSPORT_ID, self.session_id),
        ));
        let _ = self.control_tx.send(SessionControlEvent::PluginEvent(
            SshPluginEvent::ConnectionInfoUpdated(info).into_plugin_event(self.session_id),
        ));
        Ok(())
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

        if x11_cfg.is_expired() {
            tracing::warn!(
                session_id = %self.session_id,
                originator_address,
                originator_port,
                display = %x11_cfg.display,
                "rejecting incoming X11 channel because ForwardX11Timeout has expired"
            );
            reply
                .reject(ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        }

        reply.accept().await;
        let session_id = self.session_id;
        let originator = originator_address.to_string();
        let cfg = Arc::clone(x11_cfg);
        let mut channel_stream = channel.into_stream();
        tokio::spawn(async move {
            if let Err(err) = proxy_x11_channel(
                &mut channel_stream,
                &cfg,
                X11_SETUP_READ_TIMEOUT,
                X11_LOCAL_CONNECT_TIMEOUT,
            )
            .await
            {
                tracing::warn!(
                    %session_id,
                    originator_address = %originator,
                    originator_port,
                    display = %cfg.display,
                    %err,
                    "X11 forwarded channel rejected or terminated"
                );
                if let Err(shutdown_err) = channel_stream.shutdown().await {
                    tracing::debug!(
                        %session_id,
                        %shutdown_err,
                        "X11 channel shutdown after rejection failed"
                    );
                }
            }
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::x11::{
        X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE, X11ByteOrder, X11DisplayTarget, X11SetupPacket,
        encode_hex_zeroizing, x11_pad4,
    };
    use russh::client::{self, Config as ClientConfig};
    use russh::server::{self, Auth, Server as _};
    use russh::{Disconnect, MethodKind, MethodSet};
    use ssh_key::{Algorithm, PrivateKey};
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    use tokio::io::AsyncReadExt as _;
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;
    use zeroize::Zeroizing;

    #[derive(Clone)]
    struct X11TestServer {
        handle_tx: Arc<Mutex<Option<oneshot::Sender<server::Handle>>>>,
    }

    struct X11TestConn {
        handle_tx: Arc<Mutex<Option<oneshot::Sender<server::Handle>>>>,
    }

    impl server::Server for X11TestServer {
        type Handler = X11TestConn;

        fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
            X11TestConn {
                handle_tx: Arc::clone(&self.handle_tx),
            }
        }
    }

    impl server::Handler for X11TestConn {
        type Error = russh::Error;

        async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
            if user == "tester" && password == "pw" {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }

        async fn auth_succeeded(
            &mut self,
            session: &mut server::Session,
        ) -> Result<(), Self::Error> {
            let maybe_tx = self.handle_tx.lock().take();
            if let Some(tx) = maybe_tx {
                let _ = tx.send(session.handle());
            }
            Ok(())
        }
    }

    fn build_x11_setup_bytes(order: X11ByteOrder, cookie: &[u8]) -> Vec<u8> {
        let proto = X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.as_bytes();
        let mut out = Vec::new();
        out.push(order.to_byte());
        out.push(0);
        out.extend_from_slice(&order.write_u16(11));
        out.extend_from_slice(&order.write_u16(0));
        out.extend_from_slice(&order.write_u16(u16::try_from(proto.len()).unwrap()));
        out.extend_from_slice(&order.write_u16(u16::try_from(cookie.len()).unwrap()));
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(proto);
        out.resize(out.len() + x11_pad4(proto.len()), 0);
        out.extend_from_slice(cookie);
        out.resize(out.len() + x11_pad4(cookie.len()), 0);
        out
    }

    async fn connect_x11_test_pair(
        x11_cfg: Option<Arc<X11ForwardingConfig>>,
    ) -> (
        client::Handle<PawshClientHandler>,
        server::Handle,
        tokio::task::JoinHandle<()>,
        std::path::PathBuf,
    ) {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::Password);

        let mut cfg = server::Config::default();
        cfg.keys = vec![server_key];
        cfg.methods = methods;
        cfg.auth_rejection_time = Duration::from_millis(5);
        let srv_cfg = Arc::new(cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssh_port = listener.local_addr().unwrap().port();

        let (handle_tx, handle_rx) = oneshot::channel();
        let mut srv = X11TestServer {
            handle_tx: Arc::new(Mutex::new(Some(handle_tx))),
        };
        let srv_task = tokio::spawn(async move {
            let _ = srv.run_on_socket(srv_cfg, &listener).await;
        });

        let kh_dir = std::env::temp_dir().join(format!(
            "pawsh-x11-handler-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&kh_dir).unwrap();
        let kh_path = kh_dir.join("known_hosts");
        std::fs::write(
            &kh_path,
            format!(
                "[127.0.0.1]:{ssh_port} {}\n",
                server_pub.to_openssh().unwrap()
            ),
        )
        .unwrap();

        let (output_tx, _output_rx) = mpsc::channel(8);
        let (control_tx, _control_rx) = mpsc::unbounded_channel();
        let handler = PawshClientHandler {
            session_id: SessionId::new(),
            host: "127.0.0.1".to_string(),
            port: ssh_port,
            username: "tester".to_string(),
            jump_host: None,
            forward_agent: false,
            agent_preference: SshAgentPreference::Disabled,
            known_hosts: KnownHostsStore::at_path(&kh_path),
            prompts: Arc::new(SshPromptBroker::new()),
            output_tx,
            control_tx,
            disconnect_reason: Arc::new(Mutex::new(None)),
            remote_forwards: Arc::new(RemoteForwardRegistry::new()),
            x11_forwarding: x11_cfg,
            silent_banner: true,
            prompt_active_tx: None,
            connection_info: None,
        };

        let tcp = TcpStream::connect(("127.0.0.1", ssh_port)).await.unwrap();
        let mut client_handle =
            client::connect_stream(Arc::new(ClientConfig::default()), tcp, handler)
                .await
                .unwrap();
        let auth = client_handle
            .authenticate_password("tester", "pw")
            .await
            .unwrap();
        assert!(auth.success());

        let server_handle = tokio::time::timeout(Duration::from_secs(3), handle_rx)
            .await
            .unwrap()
            .unwrap();
        (client_handle, server_handle, srv_task, kh_dir)
    }

    #[tokio::test]
    async fn server_channel_open_x11_validates_substitutes_and_rejects_bad_cookie_end_to_end() {
        let fake_cookie = [0x12u8; 16];
        let real_cookie = [0x9au8; 13]; // Intentionally differs in length (requires 3 pad bytes).
        let wrong_cookie = [0xffu8; 16];

        let local_x11_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let x11_port = local_x11_listener.local_addr().unwrap().port();
        let local_accept_count = Arc::new(AtomicUsize::new(0));
        let accept_counter = Arc::clone(&local_accept_count);

        let local_x11_task = tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Ok((mut sock, _)) = local_x11_listener.accept().await {
                accept_counter.fetch_add(1, Ordering::SeqCst);
                let pkt = X11SetupPacket::read_from_async(&mut sock, Duration::from_secs(2))
                    .await
                    .expect("local X11 parses rewritten packet");
                let mut payload = [0u8; 7];
                sock.read_exact(&mut payload).await.unwrap();
                sock.write_all(b"X11_OK").await.unwrap();
                sock.shutdown().await.unwrap();
                seen.push((pkt, payload.to_vec()));
                if seen.len() == 2 {
                    break;
                }
            }
            seen
        });

        let x11_cfg = Arc::new(X11ForwardingConfig {
            display: format!("127.0.0.1:{}", x11_port.saturating_sub(6000)),
            screen: 0,
            target: X11DisplayTarget::Tcp {
                host: "127.0.0.1".to_string(),
                port: x11_port,
            },
            auth_protocol: X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.to_string(),
            auth_cookie_hex: encode_hex_zeroizing(&fake_cookie),
            fake_cookie: Zeroizing::new(fake_cookie.to_vec()),
            real_cookie: Some(Zeroizing::new(real_cookie.to_vec())),
            trusted: true,
            expires_at: None,
        });

        let (client_handle, server_handle, srv_task, kh_dir) =
            connect_x11_test_pair(Some(x11_cfg)).await;

        // 1. Bad cookie channel must be rejected and NEVER connect to local X11 display.
        let bad_ch = server_handle
            .channel_open_x11("127.0.0.1", 40001)
            .await
            .expect("channel open before setup check");
        let mut bad_stream = bad_ch.into_stream();
        bad_stream
            .write_all(&build_x11_setup_bytes(
                X11ByteOrder::LittleEndian,
                &wrong_cookie,
            ))
            .await
            .unwrap();
        let mut bad_resp = Vec::new();
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            bad_stream.read_to_end(&mut bad_resp),
        )
        .await
        .expect("bad x11 channel must close promptly");
        assert_eq!(bad_resp, Vec::<u8>::new());
        assert_eq!(local_accept_count.load(Ordering::SeqCst), 0);

        // 2. Valid fake cookie in both LittleEndian and BigEndian must substitute real cookie.
        for order in [X11ByteOrder::LittleEndian, X11ByteOrder::BigEndian] {
            let ch = server_handle
                .channel_open_x11("127.0.0.1", 40002)
                .await
                .expect("open x11 channel");
            let mut stream = ch.into_stream();
            stream
                .write_all(&build_x11_setup_bytes(order, &fake_cookie))
                .await
                .unwrap();
            stream.write_all(b"REQ_123").await.unwrap();
            let mut reply = Vec::new();
            tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut reply))
                .await
                .expect("read x11 reply")
                .unwrap();
            assert_eq!(reply, b"X11_OK");
        }

        let observed = tokio::time::timeout(Duration::from_secs(2), local_x11_task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0].0.byte_order, X11ByteOrder::LittleEndian);
        assert_eq!(observed[0].0.auth_protocol_data.as_slice(), &real_cookie);
        assert_eq!(observed[0].1, b"REQ_123");
        assert_eq!(observed[1].0.byte_order, X11ByteOrder::BigEndian);
        assert_eq!(observed[1].0.auth_protocol_data.as_slice(), &real_cookie);
        assert_eq!(observed[1].1, b"REQ_123");
        assert_eq!(local_accept_count.load(Ordering::SeqCst), 2);

        let _ = client_handle
            .disconnect(Disconnect::ByApplication, "done", "en")
            .await;
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&kh_dir);
    }

    #[tokio::test]
    async fn server_channel_open_x11_rejects_expired_forward_x11_timeout_immediately() {
        let fake_cookie = [0x34u8; 16];
        let expired = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
        let x11_cfg = Arc::new(X11ForwardingConfig {
            display: ":0".to_string(),
            screen: 0,
            target: X11DisplayTarget::Tcp {
                host: "127.0.0.1".to_string(),
                port: 6000,
            },
            auth_protocol: X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.to_string(),
            auth_cookie_hex: encode_hex_zeroizing(&fake_cookie),
            fake_cookie: Zeroizing::new(fake_cookie.to_vec()),
            real_cookie: Some(Zeroizing::new(vec![0x78u8; 16])),
            trusted: false,
            expires_at: Some(expired),
        });

        let (client_handle, server_handle, srv_task, kh_dir) =
            connect_x11_test_pair(Some(x11_cfg)).await;

        let open_res = server_handle.channel_open_x11("127.0.0.1", 40010).await;
        assert!(
            open_res.is_err(),
            "expired untrusted X11 forwarding must reject channel open immediately"
        );

        let _ = client_handle
            .disconnect(Disconnect::ByApplication, "done", "en")
            .await;
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&kh_dir);
    }

    #[tokio::test]
    async fn kex_done_captures_negotiated_algorithms_and_emits_connection_info_event() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::Password);

        let mut cfg = server::Config::default();
        cfg.keys = vec![server_key];
        cfg.methods = methods;
        cfg.auth_rejection_time = Duration::from_millis(5);
        let srv_cfg = Arc::new(cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ssh_port = listener.local_addr().unwrap().port();

        let (handle_tx, _handle_rx) = oneshot::channel();
        let mut srv = X11TestServer {
            handle_tx: Arc::new(Mutex::new(Some(handle_tx))),
        };
        let srv_task = tokio::spawn(async move {
            let _ = srv.run_on_socket(srv_cfg, &listener).await;
        });

        let kh_dir = std::env::temp_dir().join(format!(
            "pawsh-kex-info-test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&kh_dir).unwrap();
        let kh_path = kh_dir.join("known_hosts");
        std::fs::write(
            &kh_path,
            format!(
                "[127.0.0.1]:{ssh_port} {}\n",
                server_pub.to_openssh().unwrap()
            ),
        )
        .unwrap();

        let sid = SessionId::new();
        let (output_tx, _output_rx) = mpsc::channel(8);
        let (control_tx, mut control_rx) = mpsc::unbounded_channel();
        let conn_info_slot = Arc::new(RwLock::new(None));
        let handler = PawshClientHandler {
            session_id: sid,
            host: "127.0.0.1".to_string(),
            port: ssh_port,
            username: "tester".to_string(),
            jump_host: None,
            forward_agent: false,
            agent_preference: SshAgentPreference::Disabled,
            known_hosts: KnownHostsStore::at_path(&kh_path),
            prompts: Arc::new(SshPromptBroker::new()),
            output_tx,
            control_tx,
            disconnect_reason: Arc::new(Mutex::new(None)),
            remote_forwards: Arc::new(RemoteForwardRegistry::new()),
            x11_forwarding: None,
            silent_banner: true,
            prompt_active_tx: None,
            connection_info: Some(Arc::clone(&conn_info_slot)),
        };

        let tcp = TcpStream::connect(("127.0.0.1", ssh_port)).await.unwrap();
        let client_handle = client::connect_stream(Arc::new(ClientConfig::default()), tcp, handler)
            .await
            .unwrap();

        let captured = conn_info_slot
            .read()
            .clone()
            .expect("kex_done must populate connection_info slot");
        assert_ne!(captured.kex_algorithm, "");
        assert_ne!(captured.cipher_c2s, "");
        assert_ne!(captured.cipher_s2c, "");
        assert_eq!(captured.host_key_algorithm, "ssh-ed25519");
        assert!(captured.server_version.is_some());
        assert_eq!(captured.rekey_count, 0);
        if SshConnectionInfo::is_aead_cipher(&captured.cipher_c2s) {
            assert_eq!(captured.mac_c2s, None);
        }

        let mut saw_event = false;
        while let Ok(ev) = control_rx.try_recv() {
            if let SessionControlEvent::PluginEvent(pe) = ev
                && let Some(SshPluginEvent::ConnectionInfoUpdated(info)) =
                    SshPluginEvent::from_plugin_event(&pe)
            {
                assert_eq!(info, captured);
                saw_event = true;
            }
        }
        assert!(saw_event, "expected ConnectionInfoUpdated control event");

        let _ = client_handle
            .disconnect(Disconnect::ByApplication, "done", "en")
            .await;
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&kh_dir);
    }
}
