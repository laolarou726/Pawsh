//! Pure-Rust asynchronous SSH transport (`russh` + `tokio`) adapting SSH sessions to
//! [`pawsh_core::SessionTransport`] with bounded output streams and generic [`TransportControl`].

mod auth;
mod channel;
mod handler;

use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::transport::channel::{TransportCommand, run_ssh_session};
use crate::types::{AuthResponse, HostKeyDecision, SshProfile, SshTransportControl};
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionControlEvent, SessionId,
    SessionTarget, SessionTransport, TerminalSize, TransportControl, TransportError,
    TransportStreams,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Default TCP/handshake connect timeout for SSH sessions.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

struct ActiveSession {
    cmd_tx: mpsc::UnboundedSender<TransportCommand>,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
}

/// Pure-Rust asynchronous SSH transport powered by `russh` + `tokio`.
pub struct SshTransport {
    session_id: SessionId,
    profile: SshProfile,
    target: SessionTarget,
    known_hosts: KnownHostsStore,
    prompts: Arc<SshPromptBroker>,
    connect_timeout: Duration,
    active: Mutex<Option<ActiveSession>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl SshTransport {
    pub fn new(session_id: SessionId, profile: SshProfile) -> Self {
        Self::with_known_hosts(session_id, profile, KnownHostsStore::default_store())
    }

    /// Constructs an [`SshTransport`] from a transport-agnostic [`SessionTarget`] (`"ssh"`).
    pub fn from_target(session_id: SessionId, target: &SessionTarget) -> Result<Self, TransportError> {
        let profile = SshProfile::from_session_target(target)?;
        Ok(Self::new(session_id, profile))
    }

    pub fn with_known_hosts(
        session_id: SessionId,
        profile: SshProfile,
        known_hosts: KnownHostsStore,
    ) -> Self {
        let target = profile.to_session_target();
        Self {
            session_id,
            profile,
            target,
            known_hosts,
            prompts: Arc::new(SshPromptBroker::new()),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            active: Mutex::new(None),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    /// Configures the TCP connection timeout for this transport.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    pub fn profile(&self) -> &SshProfile {
        &self.profile
    }

    pub fn connect_timeout(&self) -> Duration {
        self.connect_timeout
    }

    pub fn known_hosts(&self) -> &KnownHostsStore {
        &self.known_hosts
    }

    pub fn prompt_broker(&self) -> &Arc<SshPromptBroker> {
        &self.prompts
    }

    /// Returns the most recent fatal connection/authentication error, if any.
    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    /// Convenience helper resolving an active host-key prompt via [`SessionTransport::send_control`].
    pub fn respond_host_key(
        &self,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Result<(), TransportError> {
        self.send_control(
            SshTransportControl::HostKeyResponse {
                request_id,
                decision,
            }
            .into_transport_control(),
        )
    }

    /// Convenience helper resolving an active auth prompt via [`SessionTransport::send_control`].
    pub fn respond_auth(
        &self,
        request_id: u64,
        response: AuthResponse,
    ) -> Result<(), TransportError> {
        self.send_control(
            SshTransportControl::AuthResponse {
                request_id,
                response,
            }
            .into_transport_control(),
        )
    }

    /// Connects a raw TCP stream to `host:port` with a bounded timeout and `TCP_NODELAY`.
    pub async fn dial_tcp(
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<TcpStream, TransportError> {
        let addr = format_socket_addr(host, port);
        let stream = tokio::time::timeout(timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| {
                TransportError::ConnectionFailed(format!(
                    "connection to {addr} timed out after {}s",
                    timeout.as_secs()
                ))
            })?
            .map_err(|err| {
                TransportError::ConnectionFailed(format!("failed to connect to {addr}: {err}"))
            })?;
        let _ = stream.set_nodelay(true);
        Ok(stream)
    }

    fn closed_or_failed_error(&self) -> TransportError {
        if let Some(err) = self.last_error.lock().clone() {
            TransportError::ConnectionFailed(err)
        } else {
            TransportError::Closed
        }
    }
}

#[async_trait]
impl SessionTransport for SshTransport {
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
        let profile = self.profile.clone();
        if profile.host.trim().is_empty() {
            return Err(TransportError::ConnectionFailed(
                "SSH host cannot be empty".to_string(),
            ));
        }
        if profile.port == 0 {
            return Err(TransportError::ConnectionFailed(
                "SSH port cannot be 0".to_string(),
            ));
        }

        {
            let guard = self.active.lock();
            if let Some(ref active) = *guard
                && !*active.done_rx.borrow()
            {
                return Err(TransportError::Other(
                    "SSH transport session has already been started".to_string(),
                ));
            }
        }

        *self.last_error.lock() = None;

        // Bounded data channel (64 chunks) provides natural SSH window backpressure;
        // separate unbounded control channel guarantees prompts/state are never delayed.
        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (done_tx, done_rx) = watch::channel(false);

        *self.active.lock() = Some(ActiveSession {
            cmd_tx,
            cancel_tx,
            done_rx,
        });

        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connecting,
        ));

        let session_id = self.session_id;
        let known_hosts = self.known_hosts.clone();
        let prompts = Arc::clone(&self.prompts);
        let connect_timeout = self.connect_timeout;
        let last_error = Arc::clone(&self.last_error);

        tokio::spawn(async move {
            run_ssh_session(
                session_id,
                profile,
                initial_size,
                known_hosts,
                prompts,
                connect_timeout,
                output_tx,
                control_tx,
                cmd_rx,
                cancel_rx,
                last_error,
            )
            .await;
            let _ = done_tx.send(true);
        });

        Ok(TransportStreams {
            output_rx,
            control_rx,
        })
    }

    async fn write(&self, data: &[u8]) -> Result<(), TransportError> {
        let sender = self
            .active
            .lock()
            .as_ref()
            .map(|active| active.cmd_tx.clone());
        let Some(cmd_tx) = sender else {
            return Err(self.closed_or_failed_error());
        };
        cmd_tx
            .send(TransportCommand::Write(data.to_vec()))
            .map_err(|_| self.closed_or_failed_error())
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        let sender = self
            .active
            .lock()
            .as_ref()
            .map(|active| active.cmd_tx.clone());
        let Some(cmd_tx) = sender else {
            return Err(self.closed_or_failed_error());
        };
        cmd_tx
            .send(TransportCommand::Resize(size))
            .map_err(|_| self.closed_or_failed_error())
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.prompts.close();
        let mut maybe_done_rx = None;
        if let Some(ref active) = *self.active.lock() {
            let _ = active.cancel_tx.send(true);
            let _ = active.cmd_tx.send(TransportCommand::Close);
            maybe_done_rx = Some(active.done_rx.clone());
        }
        if let Some(mut done_rx) = maybe_done_rx
            && !*done_rx.borrow()
        {
            let _ = tokio::time::timeout(Duration::from_secs(2), done_rx.changed()).await;
        }
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        match SshTransportControl::from_transport_control(&control) {
            Some(SshTransportControl::HostKeyResponse {
                request_id,
                decision,
            }) => self.prompts.resolve_host_key(request_id, decision),
            Some(SshTransportControl::AuthResponse {
                request_id,
                response,
            }) => self.prompts.resolve_auth(request_id, response),
            None => Err(TransportError::Unsupported(format!(
                "unsupported SSH transport control kind '{}'",
                control.kind
            ))),
        }
    }
}

fn format_socket_addr(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::known_hosts::HostKeyVerification;
    use crate::types::{AuthPromptKind, HostKeyStatus, SshAuthMethod, SshPluginEvent};
    use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
    use russh::{Channel, ChannelId, MethodKind, MethodSet};
    use ssh_key::{Algorithm, LineEnding, PrivateKey};
    use std::borrow::Cow;
    use std::collections::HashMap;
    use std::fs;
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::net::TcpListener;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ssh-transport-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Minimal in-process `russh` SSH server for deterministic end-to-end loopback tests.
    #[derive(Clone)]
    struct MockSshServer {
        expected_password: Option<String>,
        allowed_pubkey: Option<ssh_key::PublicKey>,
        kbi_answer: Option<String>,
        observed_resizes: Arc<Mutex<Vec<(u32, u32)>>>,
    }

    struct MockSshConn {
        cfg: MockSshServer,
        channels: HashMap<ChannelId, Channel<ServerMsg>>,
    }

    impl server::Server for MockSshServer {
        type Handler = MockSshConn;

        fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
            MockSshConn {
                cfg: self.clone(),
                channels: HashMap::new(),
            }
        }
    }

    impl server::Handler for MockSshConn {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            user: &str,
            password: &str,
        ) -> Result<Auth, Self::Error> {
            if user == "tester" && self.cfg.expected_password.as_deref() == Some(password) {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }

        async fn auth_publickey(
            &mut self,
            user: &str,
            public_key: server::VerifiedPublicKey<'_>,
        ) -> Result<Auth, Self::Error> {
            if user == "tester"
                && self
                    .cfg
                    .allowed_pubkey
                    .as_ref()
                    .is_some_and(|k| k.key_data() == public_key.public_key.key_data())
            {
                Ok(Auth::Accept)
            } else {
                Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                })
            }
        }

        async fn auth_keyboard_interactive<'a>(
            &'a mut self,
            user: &str,
            _submethods: &str,
            response: Option<server::Response<'a>>,
        ) -> Result<Auth, Self::Error> {
            if user != "tester" || self.cfg.kbi_answer.is_none() {
                return Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                });
            }
            match response {
                None => Ok(Auth::Partial {
                    name: Cow::Borrowed("2FA"),
                    instructions: Cow::Borrowed("Enter OTP"),
                    prompts: Cow::Borrowed(&[(Cow::Borrowed("Code: "), false)]),
                }),
                Some(mut resp) => {
                    let answer = resp
                        .next()
                        .and_then(|b| std::str::from_utf8(&b).ok().map(ToOwned::to_owned));
                    if answer == self.cfg.kbi_answer {
                        Ok(Auth::Accept)
                    } else {
                        Ok(Auth::Reject {
                            proceed_with_methods: None,
                            partial_success: false,
                        })
                    }
                }
            }
        }

        async fn channel_open_session(
            &mut self,
            channel: Channel<ServerMsg>,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.channels.insert(channel.id(), channel);
            reply.accept().await;
            Ok(())
        }

        async fn pty_request(
            &mut self,
            channel: ChannelId,
            _term: &str,
            col_width: u32,
            row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            _modes: &[(russh::Pty, u32)],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.cfg
                .observed_resizes
                .lock()
                .push((col_width, row_height));
            session.channel_success(channel)?;
            Ok(())
        }

        async fn shell_request(
            &mut self,
            channel: ChannelId,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            session.data(channel, b"WELCOME\r\n".as_slice())?;
            session.extended_data(channel, 1, b"STDERR_OK\r\n".as_slice())?;
            Ok(())
        }

        async fn window_change_request(
            &mut self,
            channel: ChannelId,
            col_width: u32,
            row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.cfg
                .observed_resizes
                .lock()
                .push((col_width, row_height));
            session.channel_success(channel)?;
            Ok(())
        }

        async fn data(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let mut echoed = b"ECHO:".to_vec();
            echoed.extend_from_slice(data);
            session.data(channel, echoed)?;
            Ok(())
        }
    }

    async fn spawn_mock_server(
        server_key: PrivateKey,
        mock: MockSshServer,
    ) -> (u16, tokio::task::JoinHandle<()>) {
        let mut methods = MethodSet::empty();
        if mock.expected_password.is_some() {
            methods.push(MethodKind::Password);
        }
        if mock.allowed_pubkey.is_some() {
            methods.push(MethodKind::PublicKey);
        }
        if mock.kbi_answer.is_some() {
            methods.push(MethodKind::KeyboardInteractive);
        }
        let config = Arc::new(server::Config {
            keys: vec![server_key],
            methods,
            auth_rejection_time: Duration::from_millis(10),
            ..Default::default()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            let mut srv = mock;
            let _ = srv.run_on_socket(config, &listener).await;
        });
        (port, handle)
    }

    #[tokio::test]
    async fn refused_local_port_returns_structured_error_and_emits_state_change() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unused_port = listener.local_addr().unwrap().port();
        drop(listener);

        let dial_err = SshTransport::dial_tcp("127.0.0.1", unused_port, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(matches!(dial_err, TransportError::ConnectionFailed(_)));

        let mut profile = SshProfile::new("refused", "127.0.0.1", "tester");
        profile.port = unused_port;
        profile.auth = SshAuthMethod::Password;

        let dir = unique_temp_dir("refused");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_connect_timeout(Duration::from_secs(2));

        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut saw_connecting = false;
        let mut saw_error = false;
        let mut saw_failed = false;

        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(3), streams.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::StateChanged(ConnectionState::Connecting) => {
                    saw_connecting = true
                }
                SessionControlEvent::Error(_) => saw_error = true,
                SessionControlEvent::StateChanged(ConnectionState::Failed { .. }) => {
                    saw_failed = true;
                    break;
                }
                _ => {}
            }
        }

        assert!(saw_connecting, "expected Connecting state");
        assert!(saw_error, "expected Error event");
        assert!(saw_failed, "expected Failed state");

        let write_err = transport.write(b"hi").await.unwrap_err();
        assert!(matches!(write_err, TransportError::ConnectionFailed(_)));

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn end_to_end_password_auth_host_key_trust_io_resize_and_close() {
        let server_key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .unwrap();
        let server_pub = server_key.public_key().clone();
        let resizes = Arc::new(Mutex::new(Vec::new()));

        let mock = MockSshServer {
            expected_password: Some("s3cr3t!".into()),
            allowed_pubkey: None,
            kbi_answer: None,
            observed_resizes: Arc::clone(&resizes),
        };
        let (port, srv_handle) = spawn_mock_server(server_key, mock).await;

        let dir = unique_temp_dir("e2e-pw");
        let kh_path = dir.join("known_hosts");
        let kh = KnownHostsStore::at_path(&kh_path);

        let mut profile = SshProfile::new("loopback", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;
        profile.keepalive_interval_secs = Some(30);

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh.clone());
        let mut streams = transport.start(TerminalSize::new(100, 30)).await.unwrap();
        let transport: Arc<dyn SessionTransport> = Arc::new(transport);

        let mut saw_connected = false;
        let mut output_buf = Vec::new();

        // Drive host-key challenge + password prompt through generic SessionTransport::send_control
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(saw_connected && output_buf.windows(7).any(|w| w == b"WELCOME")) {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for SSH welcome");
            tokio::select! {
                ctrl = tokio::time::timeout(remaining, streams.control_rx.recv()) => {
                    let Some(ev) = ctrl.expect("control timeout") else { break };
                    match ev {
                        SessionControlEvent::PluginEvent(pe) => match SshPluginEvent::from_plugin_event(&pe) {
                            Some(SshPluginEvent::HostKeyChallenge(prompt)) => {
                                assert_eq!(prompt.status, HostKeyStatus::Unknown);
                                assert_eq!(prompt.port, port);
                                transport
                                    .send_control(
                                        SshTransportControl::HostKeyResponse {
                                            request_id: prompt.request_id,
                                            decision: HostKeyDecision::AcceptAndSave,
                                        }
                                        .into_transport_control(),
                                    )
                                    .unwrap();
                            }
                            Some(SshPluginEvent::AuthChallenge(prompt)) => {
                                assert_eq!(prompt.kind, AuthPromptKind::Password);
                                transport
                                    .send_control(
                                        SshTransportControl::AuthResponse {
                                            request_id: prompt.request_id,
                                            response: AuthResponse::Submit("s3cr3t!".into()),
                                        }
                                        .into_transport_control(),
                                    )
                                    .unwrap();
                            }
                            None => panic!("unexpected plugin event: {pe:?}"),
                        },
                        SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                            saw_connected = true;
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                            panic!("unexpected failure: {error}");
                        }
                        _ => {}
                    }
                }
                chunk = streams.output_rx.recv() => {
                    if let Some(bytes) = chunk {
                        output_buf.extend_from_slice(&bytes);
                    }
                }
            }
        }
        assert!(saw_connected);
        assert_eq!(
            kh.verify_public_key("127.0.0.1", port, &server_pub).unwrap(),
            HostKeyVerification::Trusted
        );

        // Write input and verify echoed output on bounded output_rx
        transport.write(b"ping").await.unwrap();
        let mut saw_echo = false;
        while let Ok(Some(bytes)) =
            tokio::time::timeout(Duration::from_secs(3), streams.output_rx.recv()).await
        {
            output_buf.extend_from_slice(&bytes);
            if output_buf.windows(9).any(|w| w == b"ECHO:ping") {
                saw_echo = true;
                break;
            }
        }
        assert!(saw_echo);

        // Live resize
        transport.resize(TerminalSize::new(132, 42)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        {
            let recorded = resizes.lock();
            assert!(recorded.contains(&(100, 30)));
            assert!(recorded.contains(&(132, 42)));
        }

        // Clean close emits Disconnected
        transport.close().await.unwrap();
        let mut saw_disconnected = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(2), streams.control_rx.recv()).await
        {
            if matches!(
                ev,
                SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })
            ) {
                saw_disconnected = true;
                break;
            }
        }
        assert!(saw_disconnected);

        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn end_to_end_encrypted_private_key_with_passphrase_and_mismatch_reject() {
        let server_key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .unwrap();
        let client_key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .unwrap();
        let client_pub = client_key.public_key().clone();
        let other_host_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let dir = unique_temp_dir("e2e-key");
        let enc_key_path = dir.join("id_ed25519_enc");
        let encrypted_pem = client_key
            .encrypt(&mut russh::keys::key::safe_rng(), "keypass123")
            .unwrap()
            .to_openssh(LineEnding::LF)
            .unwrap();
        fs::write(&enc_key_path, encrypted_pem.as_str()).unwrap();

        let mock = MockSshServer {
            expected_password: None,
            allowed_pubkey: Some(client_pub),
            kbi_answer: None,
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key.clone(), mock).await;

        let kh_path = dir.join("known_hosts");
        let kh = KnownHostsStore::at_path(&kh_path);
        kh.trust_and_append("127.0.0.1", port, other_host_key.public_key())
            .unwrap();

        let mut profile = SshProfile::new("key-test", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::PrivateKey {
            path: enc_key_path.clone(),
            passphrase_protected: false,
        };

        let mut mismatch_transport =
            SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone());
        let mut streams = mismatch_transport
            .start(TerminalSize::new(80, 24))
            .await
            .unwrap();
        let mismatch_transport = Arc::new(mismatch_transport);

        let mut saw_mismatch = false;
        let mut saw_failed = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(3), streams.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::HostKeyChallenge(p)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(matches!(p.status, HostKeyStatus::Mismatch { .. }));
                        saw_mismatch = true;
                        mismatch_transport
                            .respond_host_key(p.request_id, HostKeyDecision::Reject)
                            .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { .. }) => {
                    saw_failed = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_mismatch);
        assert!(saw_failed);

        kh.replace_host_key("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh);
        let mut streams2 = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let transport = Arc::new(transport);

        let mut saw_passphrase_prompt = false;
        let mut saw_connected = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams2.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(matches!(
                            prompt.kind,
                            AuthPromptKind::KeyPassphrase { .. }
                        ));
                        saw_passphrase_prompt = true;
                        transport
                            .respond_auth(
                                prompt.request_id,
                                AuthResponse::Submit("keypass123".into()),
                            )
                            .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("unexpected failure: {error}");
                }
                _ => {}
            }
        }
        assert!(saw_passphrase_prompt);
        assert!(saw_connected);

        transport.close().await.unwrap();
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn end_to_end_keyboard_interactive_and_extended_data() {
        let server_key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
            .unwrap();
        let mock = MockSshServer {
            expected_password: None,
            allowed_pubkey: None,
            kbi_answer: Some("424242".into()),
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key.clone(), mock).await;

        let dir = unique_temp_dir("e2e-kbi");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let mut profile = SshProfile::new("kbi-test", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::KeyboardInteractive;

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh);
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let transport = Arc::new(transport);

        let mut saw_kbi = false;
        let mut saw_connected = false;
        let mut output_buf = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(saw_connected && output_buf.windows(9).any(|w| w == b"STDERR_OK")) {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for KBI output");
            tokio::select! {
                ctrl = tokio::time::timeout(remaining, streams.control_rx.recv()) => {
                    let Some(ev) = ctrl.expect("kbi control timeout") else { break };
                    match ev {
                        SessionControlEvent::PluginEvent(pe) => {
                            if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                                SshPluginEvent::from_plugin_event(&pe)
                            {
                                match &prompt.kind {
                                    AuthPromptKind::KeyboardInteractive {
                                        instruction,
                                        prompt: p,
                                        echo,
                                    } => {
                                        assert!(instruction.contains("2FA"));
                                        assert!(instruction.contains("Enter OTP"));
                                        assert_eq!(p, "Code: ");
                                        assert!(!echo);
                                        saw_kbi = true;
                                    }
                                    other => panic!("expected KeyboardInteractive prompt, got {other:?}"),
                                }
                                transport
                                    .respond_auth(prompt.request_id, AuthResponse::Submit("424242".into()))
                                    .unwrap();
                            }
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                            saw_connected = true;
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                            panic!("unexpected failure: {error}");
                        }
                        _ => {}
                    }
                }
                chunk = streams.output_rx.recv() => {
                    if let Some(bytes) = chunk {
                        output_buf.extend_from_slice(&bytes);
                    }
                }
            }
        }
        assert!(saw_kbi);
        assert!(saw_connected);
        assert!(output_buf.windows(7).any(|w| w == b"WELCOME"));
        assert!(output_buf.windows(9).any(|w| w == b"STDERR_OK"));

        transport.close().await.unwrap();
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn start_rejects_empty_host_or_zero_port() {
        let mut bad_host = SshProfile::new("bad", "   ", "tester");
        let mut t1 = SshTransport::new(SessionId::new(), bad_host.clone());
        assert!(matches!(
            t1.start(TerminalSize::new(80, 24)).await,
            Err(TransportError::ConnectionFailed(_))
        ));

        bad_host.host = "example.com".into();
        bad_host.port = 0;
        let mut t2 = SshTransport::new(SessionId::new(), bad_host);
        assert!(matches!(
            t2.start(TerminalSize::new(80, 24)).await,
            Err(TransportError::ConnectionFailed(_))
        ));
    }

    #[test]
    fn send_control_rejects_unknown_control_payload() {
        let profile = SshProfile::new("demo", "127.0.0.1", "tester");
        let transport = SshTransport::new(SessionId::new(), profile);
        let bogus = TransportControl::new("other.command", 123u32);
        assert!(matches!(
            transport.send_control(bogus),
            Err(TransportError::Unsupported(_))
        ));
    }
}
