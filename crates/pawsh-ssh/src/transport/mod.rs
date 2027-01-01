//! Pure-Rust asynchronous SSH transport (`russh` + `tokio`) adapting SSH sessions to
//! [`pawsh_core::SessionTransport`] with bounded output streams and generic [`TransportControl`].

pub mod algorithms;
pub(crate) mod auth;
pub(crate) mod channel;
pub(crate) mod exec;
pub(crate) mod gssapi;
pub(crate) mod handler;
pub(crate) mod jump;
pub(crate) mod proxy;
pub(crate) mod proxy_command;
pub mod shell_integration;
pub(crate) mod x11;
pub(crate) mod x11_auth;
pub(crate) mod x11_proto;

pub use exec::SshExecTransport;

use crate::agent::{Fido2Provider, SystemFido2Provider};
use crate::credentials::{CredentialPolicy, CredentialStore, SystemCredentialStore};
use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::reconnect::{ReconnectPolicy, SystemLifecycleMonitor};
use crate::session::{LiveSshSession, SshSessionRegistry};
use crate::transport::channel::{SessionDriverConfig, TransportCommand, run_ssh_session};
use crate::transport::jump::{JumpHostResolver, ProfileJumpHostResolver};
use crate::transport::proxy::dial_tcp_raw;
use crate::types::{AuthResponse, HostKeyDecision, SshProfile, SshTransportControl};
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    CONTROL_CANCEL_RECONNECT, CONTROL_NETWORK_CHANGED, CONTROL_SILENT_RECONNECT,
    CONTROL_SYSTEM_WAKE, ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionControlEvent,
    SessionId, SessionTarget, SessionTransport, TerminalSize, TransportControl, TransportError,
    TransportStreams,
};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Lazily loads `~/.ssh/config` only when a `ProxyJump` hop actually queries an alias.
#[derive(Default)]
struct LazySshConfigJumpResolver {
    inner: OnceLock<ProfileJumpHostResolver>,
}

impl JumpHostResolver for LazySshConfigJumpResolver {
    fn resolve_alias(&self, alias: &str) -> Option<SshProfile> {
        self.inner
            .get_or_init(ProfileJumpHostResolver::from_default_ssh_config)
            .resolve_alias(alias)
    }
}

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
    credential_store: Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: Arc<SshPromptBroker>,
    session_registry: Arc<SshSessionRegistry>,
    jump_resolver: Arc<dyn JumpHostResolver>,
    fido2_provider: Arc<dyn Fido2Provider>,
    reconnect_policy: ReconnectPolicy,
    lifecycle_monitor: Option<SystemLifecycleMonitor>,
    connect_timeout: Duration,
    default_term: String,
    active: Mutex<Option<ActiveSession>>,
    live_session: Arc<Mutex<Option<LiveSshSession>>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl SshTransport {
    pub fn new(session_id: SessionId, profile: SshProfile) -> Self {
        Self::with_known_hosts(session_id, profile, KnownHostsStore::default_store())
    }

    /// Constructs an [`SshTransport`] from a transport-agnostic [`SessionTarget`] (`"ssh"`).
    pub fn from_target(
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Self, TransportError> {
        let profile = SshProfile::from_session_target(target)?;
        Ok(Self::new(session_id, profile))
    }

    pub fn with_known_hosts(
        session_id: SessionId,
        profile: SshProfile,
        known_hosts: KnownHostsStore,
    ) -> Self {
        let target = profile.to_session_target();
        let reconnect_policy = profile.reconnect.unwrap_or_default();
        Self {
            session_id,
            profile,
            target,
            known_hosts,
            credential_store: SystemCredentialStore::default_store(),
            credential_policy: CredentialPolicy::default(),
            prompts: Arc::new(SshPromptBroker::new()),
            session_registry: Arc::clone(SshSessionRegistry::global()),
            jump_resolver: Arc::new(LazySshConfigJumpResolver::default()),
            fido2_provider: SystemFido2Provider::default_provider(),
            reconnect_policy,
            lifecycle_monitor: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            default_term: crate::types::DEFAULT_SSH_TERM.to_string(),
            active: Mutex::new(None),
            live_session: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    /// Configures the fallback `TERM` string sent in SSH `pty-req` when the host profile does
    /// not specify a per-host `term` override.
    pub fn with_default_term(mut self, term: impl Into<String>) -> Self {
        let raw = term.into();
        self.default_term = crate::types::sanitize_ssh_term(&raw)
            .unwrap_or_else(|| crate::types::DEFAULT_SSH_TERM.to_string());
        self
    }

    /// Returns the effective `TERM` string that will be sent in SSH `pty-req`.
    pub fn effective_term(&self) -> String {
        self.profile.effective_term(&self.default_term)
    }

    /// Configures the TCP connection timeout for this transport.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Configures the timeout applied to interactive host-key and auth prompts.
    pub fn with_prompt_timeout(mut self, timeout: Duration) -> Self {
        self.prompts = Arc::new(SshPromptBroker::with_timeout(timeout));
        self
    }

    /// Overrides the OS credential store backend (e.g. `InMemoryCredentialStore` for tests).
    pub fn with_credential_store(mut self, store: Arc<dyn CredentialStore>) -> Self {
        self.credential_store = store;
        self
    }

    /// Configures whether and how this session reads/writes the credential store.
    pub fn with_credential_policy(mut self, policy: CredentialPolicy) -> Self {
        self.credential_policy = policy;
        self
    }

    /// Overrides the [`SshSessionRegistry`] where this session publishes its [`LiveSshSession`].
    pub fn with_session_registry(mut self, registry: Arc<SshSessionRegistry>) -> Self {
        self.session_registry = registry;
        self
    }

    /// Overrides the `ProxyJump` alias resolver (e.g. saved profiles + `~/.ssh/config`).
    pub fn with_jump_resolver(mut self, resolver: Arc<dyn JumpHostResolver>) -> Self {
        self.jump_resolver = resolver;
        self
    }

    /// Overrides the FIDO2 hardware security key provider (e.g. `MockFido2Provider` in tests).
    pub fn with_fido2_provider(mut self, provider: Arc<dyn Fido2Provider>) -> Self {
        self.fido2_provider = provider;
        self
    }

    /// Overrides the seamless reconnect policy for this session.
    pub fn with_reconnect_policy(mut self, policy: ReconnectPolicy) -> Self {
        self.reconnect_policy = policy;
        self
    }

    /// Overrides the OS wake/network-change lifecycle monitor (useful for deterministic tests).
    pub fn with_lifecycle_monitor(mut self, monitor: SystemLifecycleMonitor) -> Self {
        self.lifecycle_monitor = Some(monitor);
        self
    }

    /// Returns the active shareable [`LiveSshSession`] handle once connected, if still alive.
    pub fn live_session(&self) -> Option<LiveSshSession> {
        self.live_session.lock().clone()
    }

    pub fn credential_store(&self) -> &Arc<dyn CredentialStore> {
        &self.credential_store
    }

    pub fn credential_policy(&self) -> CredentialPolicy {
        self.credential_policy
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

    /// Requests an immediate silent reconnect (or skips backoff wait if already reconnecting).
    pub fn reconnect_now(&self) -> Result<(), TransportError> {
        self.send_control(SshTransportControl::ReconnectNow.into_transport_control())
    }

    /// Cancels an active seamless reconnect loop.
    pub fn cancel_reconnect(&self) -> Result<(), TransportError> {
        self.send_control(SshTransportControl::CancelReconnect.into_transport_control())
    }

    fn send_command(&self, cmd: TransportCommand) -> Result<(), TransportError> {
        let sender = self
            .active
            .lock()
            .as_ref()
            .map(|active| active.cmd_tx.clone());
        let Some(cmd_tx) = sender else {
            return Err(self.closed_or_failed_error());
        };
        cmd_tx.send(cmd).map_err(|_| self.closed_or_failed_error())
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
        dial_tcp_raw(host, port, timeout).await
    }

    fn closed_or_failed_error(&self) -> TransportError {
        let last_error = self.last_error.lock().clone();
        if let Some(err) = last_error {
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

        let driver_cfg = SessionDriverConfig {
            session_id: self.session_id,
            profile,
            initial_size,
            known_hosts: self.known_hosts.clone(),
            credential_store: Arc::clone(&self.credential_store),
            credential_policy: self.credential_policy,
            prompts: Arc::clone(&self.prompts),
            session_registry: Arc::clone(&self.session_registry),
            jump_resolver: Arc::clone(&self.jump_resolver),
            fido2_provider: Arc::clone(&self.fido2_provider),
            reconnect_policy: self.reconnect_policy,
            lifecycle_monitor: self.lifecycle_monitor.clone(),
            live_session_slot: Arc::clone(&self.live_session),
            connect_timeout: self.connect_timeout,
            default_term: self.default_term.clone(),
            output_tx,
            control_tx,
            cmd_rx,
            cancel_rx,
            last_error: Arc::clone(&self.last_error),
        };

        tokio::spawn(async move {
            run_ssh_session(driver_cfg).await;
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
        match control.kind {
            CONTROL_SYSTEM_WAKE => {
                return self.send_command(TransportCommand::TriggerWakeProbe);
            }
            CONTROL_NETWORK_CHANGED => {
                if is_network_offline_control(&control) {
                    // Never proactively probe/kill sessions on transient `"offline"` transitions;
                    // wait for `"online"` (or actual socket error) before probing liveness.
                    return Ok(());
                }
                return self.send_command(TransportCommand::TriggerNetworkProbe);
            }
            CONTROL_SILENT_RECONNECT => {
                return self.send_command(TransportCommand::ReconnectNow);
            }
            CONTROL_CANCEL_RECONNECT => {
                return self.send_command(TransportCommand::CancelReconnect);
            }
            _ => {}
        }

        match SshTransportControl::from_transport_control(&control) {
            Some(SshTransportControl::HostKeyResponse {
                request_id,
                decision,
            }) => self.prompts.resolve_host_key(request_id, decision),
            Some(SshTransportControl::AuthResponse {
                request_id,
                response,
            }) => self.prompts.resolve_auth(request_id, response),
            Some(SshTransportControl::ReconnectNow) => {
                self.send_command(TransportCommand::ReconnectNow)
            }
            Some(SshTransportControl::CancelReconnect) => {
                self.send_command(TransportCommand::CancelReconnect)
            }
            Some(SshTransportControl::CancelHardwareTouch) => {
                self.prompts.cancel_hardware_touch();
                Ok(())
            }
            None => Err(TransportError::Unsupported(format!(
                "unsupported SSH transport control kind '{}'",
                control.kind
            ))),
        }
    }
}

fn is_network_offline_control(control: &TransportControl) -> bool {
    if control
        .downcast_ref::<&str>()
        .is_some_and(|s| s.eq_ignore_ascii_case("offline"))
    {
        return true;
    }
    if control
        .downcast_ref::<String>()
        .is_some_and(|s| s.eq_ignore_ascii_case("offline"))
    {
        return true;
    }
    if control
        .downcast_ref::<bool>()
        .is_some_and(|online| !*online)
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{CredentialKey, InMemoryCredentialStore};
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

        async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
            if user == "tester" && self.cfg.expected_password.as_deref() == Some(password) {
                Ok(Auth::Accept)
            } else {
                let mut proceed = MethodSet::empty();
                if self.cfg.expected_password.is_some() {
                    proceed.push(MethodKind::Password);
                }
                if self.cfg.kbi_answer.is_some() {
                    proceed.push(MethodKind::KeyboardInteractive);
                }
                Ok(Auth::Reject {
                    proceed_with_methods: Some(proceed),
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

        async fn env_request(
            &mut self,
            channel: ChannelId,
            _variable_name: &str,
            _variable_value: &str,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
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
        let mut cfg = server::Config::default();
        cfg.keys = vec![server_key];
        cfg.methods = methods;
        cfg.auth_rejection_time = Duration::from_millis(10);
        let config = Arc::new(cfg);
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
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()))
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
                    saw_connecting = true;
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
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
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

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh.clone())
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()));
        let mut streams = transport.start(TerminalSize::new(100, 30)).await.unwrap();
        let transport_concrete = Arc::new(transport);
        let transport: Arc<dyn SessionTransport> = transport_concrete.clone();

        let mut saw_connected = false;
        let mut saw_connection_info = false;
        let mut saw_core_connection_info = false;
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
                        SessionControlEvent::PluginEvent(pe) => {
                            if let Some(core_info) =
                                pawsh_core::SessionConnectionInfo::from_plugin_event(&pe)
                            {
                                assert_eq!(core_info.protocol, "SSH");
                                assert!(core_info.key_exchange.is_some());
                                assert!(core_info.cipher.is_some());
                                assert!(core_info.host_key.is_some());
                                saw_core_connection_info = true;
                                continue;
                            }
                            match SshPluginEvent::from_plugin_event(&pe) {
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
                            Some(SshPluginEvent::ConnectionInfoUpdated(info)) => {
                                assert_ne!(info.kex_algorithm, "");
                                assert_ne!(info.cipher_c2s, "");
                                assert_ne!(info.host_key_algorithm, "");
                                assert!(info.server_version.is_some());
                                assert_eq!(info.rekey_count, 0);
                                saw_connection_info = true;
                            }
                            Some(_) => {}
                            None => panic!("unexpected plugin event: {pe:?}"),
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
        assert!(saw_connected);
        assert!(
            saw_connection_info,
            "expected ConnectionInfoUpdated event from initial SSH KEX"
        );
        assert!(
            saw_core_connection_info,
            "expected unified SessionConnectionInfo event from initial SSH KEX"
        );
        let live_info = transport_concrete
            .live_session()
            .and_then(|s| s.connection_info());
        assert!(
            live_info.is_some(),
            "expected live session to expose negotiated connection info"
        );
        assert_eq!(
            kh.verify_public_key("127.0.0.1", port, &server_pub)
                .unwrap(),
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
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let client_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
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
            SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone())
                .with_credential_store(Arc::new(InMemoryCredentialStore::new()));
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

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()));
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
                        assert!(matches!(prompt.kind, AuthPromptKind::KeyPassphrase { .. }));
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
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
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

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()));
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

    #[test]
    fn auth_response_debug_is_redacted() {
        let r1 = AuthResponse::Submit("my-secret-pw".into());
        let r2 = AuthResponse::SubmitAndSave("my-saved-pw".into());
        assert!(!format!("{r1:?}").contains("my-secret-pw"));
        assert!(!format!("{r2:?}").contains("my-saved-pw"));
        assert!(format!("{r1:?}").contains("REDACTED"));
        assert!(format!("{r2:?}").contains("REDACTED"));
    }

    #[test]
    fn kbi_password_classifier_excludes_otp_and_echo_prompts() {
        use crate::transport::auth::is_password_like_kbi_prompt;
        assert!(is_password_like_kbi_prompt("Password: ", false));
        assert!(is_password_like_kbi_prompt(
            "tester@host's password:",
            false
        ));
        assert!(!is_password_like_kbi_prompt("Password: ", true));
        assert!(!is_password_like_kbi_prompt(
            "One-time password (OTP): ",
            false
        ));
        assert!(!is_password_like_kbi_prompt("Verification code: ", false));
        assert!(!is_password_like_kbi_prompt("Authenticator token: ", false));
        assert!(!is_password_like_kbi_prompt(
            "Enter password + 2FA code: ",
            false
        ));
        assert!(!is_password_like_kbi_prompt("PIN: ", false));
    }

    #[derive(Clone)]
    struct MockPamPasswordKbiServer {
        expected_password: String,
    }

    struct MockPamPasswordKbiConn {
        expected: String,
    }

    impl server::Server for MockPamPasswordKbiServer {
        type Handler = MockPamPasswordKbiConn;
        fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
            MockPamPasswordKbiConn {
                expected: self.expected_password.clone(),
            }
        }
    }

    impl server::Handler for MockPamPasswordKbiConn {
        type Error = russh::Error;

        async fn auth_keyboard_interactive<'a>(
            &'a mut self,
            user: &str,
            _submethods: &str,
            response: Option<server::Response<'a>>,
        ) -> Result<Auth, Self::Error> {
            if user != "tester" {
                return Ok(Auth::Reject {
                    proceed_with_methods: None,
                    partial_success: false,
                });
            }
            match response {
                None => Ok(Auth::Partial {
                    name: Cow::Borrowed(""),
                    instructions: Cow::Borrowed(""),
                    prompts: Cow::Borrowed(&[(Cow::Borrowed("Password: "), false)]),
                }),
                Some(mut resp) => {
                    let answer = resp
                        .next()
                        .and_then(|b| std::str::from_utf8(&b).ok().map(ToOwned::to_owned));
                    if answer.as_deref() == Some(self.expected.as_str()) {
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
            _channel: Channel<ServerMsg>,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn env_request(
            &mut self,
            channel: ChannelId,
            _variable_name: &str,
            _variable_value: &str,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }

        async fn pty_request(
            &mut self,
            channel: ChannelId,
            _term: &str,
            _col_width: u32,
            _row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            _modes: &[(russh::Pty, u32)],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }

        async fn shell_request(
            &mut self,
            channel: ChannelId,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            session.channel_success(channel)?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn password_auth_saves_to_credential_store_and_reuses_silently() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mock = MockSshServer {
            expected_password: Some("vault-pass-1!".into()),
            allowed_pubkey: None,
            kbi_answer: None,
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key.clone(), mock).await;

        let dir = unique_temp_dir("cred-save");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let store = Arc::new(InMemoryCredentialStore::new());
        let mut profile = SshProfile::new("pw-save", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        // 1st connect: prompt appears with can_save=true; submit & save.
        let mut t1 = SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone())
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut streams1 = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        let t1 = Arc::new(t1);
        let mut prompted1 = false;
        let mut connected1 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams1.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(prompt.can_save);
                        assert_eq!(prompt.port, port);
                        prompted1 = true;
                        t1.respond_auth(
                            prompt.request_id,
                            AuthResponse::SubmitAndSave("vault-pass-1!".into()),
                        )
                        .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected1 = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("first connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(prompted1 && connected1);
        t1.close().await.unwrap();
        assert_eq!(store.store_calls(), 1);

        // 2nd connect: reuses stored password with ZERO prompt.
        let mut t2 = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut streams2 = t2.start(TerminalSize::new(80, 24)).await.unwrap();
        let mut prompted2 = false;
        let mut connected2 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams2.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if matches!(
                        SshPluginEvent::from_plugin_event(&pe),
                        Some(SshPluginEvent::AuthChallenge(_))
                    ) {
                        prompted2 = true;
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected2 = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("second connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(
            !prompted2,
            "second connect must not prompt when credential is saved"
        );
        assert!(connected2);
        assert_eq!(store.verification_calls(), 1);
        t2.close().await.unwrap();

        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_saved_password_falls_back_to_prompt_and_updates_store() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mock = MockSshServer {
            expected_password: Some("new-pw!".into()),
            allowed_pubkey: None,
            kbi_answer: None,
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key.clone(), mock).await;

        let dir = unique_temp_dir("cred-stale");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let cred_key = CredentialKey::password("127.0.0.1", port, "tester");
        let store = Arc::new(InMemoryCredentialStore::new());
        store.insert_sync(&cred_key, "old-wrong-pw");

        let mut profile = SshProfile::new("pw-stale", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let mut t1 = SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone())
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut streams1 = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        let t1 = Arc::new(t1);
        let mut saw_hint = false;
        let mut connected = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams1.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(prompt.status_hint.is_some());
                        saw_hint = true;
                        t1.respond_auth(
                            prompt.request_id,
                            AuthResponse::SubmitAndSave("new-pw!".into()),
                        )
                        .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("unexpected failure: {error}");
                }
                _ => {}
            }
        }
        assert!(saw_hint && connected);
        assert_eq!(store.peek_sync(&cred_key).unwrap().expose(), "new-pw!");
        t1.close().await.unwrap();

        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn canceled_os_verification_fails_closed_and_prompts_interactively() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mock = MockSshServer {
            expected_password: Some("good-pw".into()),
            allowed_pubkey: None,
            kbi_answer: None,
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key.clone(), mock).await;

        let dir = unique_temp_dir("cred-cancel");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let cred_key = CredentialKey::password("127.0.0.1", port, "tester");
        let store = Arc::new(InMemoryCredentialStore::new());
        store.insert_sync(&cred_key, "good-pw");
        store.set_force_cancel(true);

        let mut profile = SshProfile::new("pw-cancel", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let mut t1 = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut streams = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        let t1 = Arc::new(t1);
        let mut saw_cancel_hint = false;
        let mut connected = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        let hint = prompt.status_hint.unwrap_or_default();
                        assert!(hint.to_ascii_lowercase().contains("canceled"));
                        saw_cancel_hint = true;
                        t1.respond_auth(prompt.request_id, AuthResponse::Submit("good-pw".into()))
                            .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("unexpected failure: {error}");
                }
                _ => {}
            }
        }
        assert!(saw_cancel_hint && connected);
        assert_eq!(store.store_calls(), 0);
        t1.close().await.unwrap();

        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypted_key_passphrase_saves_and_unlocks_automatically() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let client_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let client_pub = client_key.public_key().clone();

        let dir = unique_temp_dir("cred-key");
        let enc_key_path = dir.join("id_ed25519_enc");
        let encrypted_pem = client_key
            .encrypt(&mut russh::keys::key::safe_rng(), "keypass-vault")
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

        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let store = Arc::new(InMemoryCredentialStore::new());
        let mut profile = SshProfile::new("key-vault", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::PrivateKey {
            path: enc_key_path.clone(),
            passphrase_protected: true,
        };

        // 1st connect: unlock & save passphrase.
        let mut t1 = SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone())
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut s1 = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        let t1 = Arc::new(t1);
        let mut prompted1 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), s1.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(prompt.can_save);
                        assert!(matches!(prompt.kind, AuthPromptKind::KeyPassphrase { .. }));
                        prompted1 = true;
                        t1.respond_auth(
                            prompt.request_id,
                            AuthResponse::SubmitAndSave("keypass-vault".into()),
                        )
                        .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => break,
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("1st key connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(prompted1);
        t1.close().await.unwrap();
        assert_eq!(store.store_calls(), 1);

        // 2nd connect: unlocks silently using saved passphrase.
        let mut t2 = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut s2 = t2.start(TerminalSize::new(80, 24)).await.unwrap();
        let mut prompted2 = false;
        let mut connected2 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), s2.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if matches!(
                        SshPluginEvent::from_plugin_event(&pe),
                        Some(SshPluginEvent::AuthChallenge(_))
                    ) {
                        prompted2 = true;
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected2 = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("2nd key connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(!prompted2 && connected2);
        t2.close().await.unwrap();

        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn kbi_password_prompt_uses_store_while_otp_never_saves() {
        // Part A: 2FA/OTP KBI prompt has can_save=false and never reads/writes store.
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let otp_mock = MockSshServer {
            expected_password: None,
            allowed_pubkey: None,
            kbi_answer: Some("123456".into()),
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (otp_port, otp_handle) = spawn_mock_server(server_key.clone(), otp_mock).await;
        let dir = unique_temp_dir("cred-kbi");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", otp_port, server_key.public_key())
            .unwrap();

        let store = Arc::new(InMemoryCredentialStore::new());
        let mut otp_profile = SshProfile::new("otp-test", "127.0.0.1", "tester");
        otp_profile.port = otp_port;
        otp_profile.auth = SshAuthMethod::KeyboardInteractive;

        let mut t_otp = SshTransport::with_known_hosts(SessionId::new(), otp_profile, kh.clone())
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut s_otp = t_otp.start(TerminalSize::new(80, 24)).await.unwrap();
        let t_otp = Arc::new(t_otp);
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), s_otp.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(!prompt.can_save, "OTP KBI prompt must never allow saving");
                        t_otp
                            .respond_auth(
                                prompt.request_id,
                                AuthResponse::SubmitAndSave("123456".into()),
                            )
                            .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => break,
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("otp connect failed: {error}");
                }
                _ => {}
            }
        }
        assert_eq!(store.store_calls(), 0);
        assert_eq!(store.get_calls(), 0);
        t_otp.close().await.unwrap();
        otp_handle.abort();

        // Part B: PAM-style single "Password: " KBI prompt allows saving & auto-fills on reconnect.
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::KeyboardInteractive);
        let mut cfg = server::Config::default();
        cfg.keys = vec![server_key.clone()];
        cfg.methods = methods;
        cfg.auth_rejection_time = Duration::from_millis(10);
        let config = Arc::new(cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pam_port = listener.local_addr().unwrap().port();
        let pam_handle = tokio::spawn(async move {
            let mut srv = MockPamPasswordKbiServer {
                expected_password: "pam-secret".into(),
            };
            let _ = srv.run_on_socket(config, &listener).await;
        });

        kh.trust_and_append("127.0.0.1", pam_port, server_key.public_key())
            .unwrap();
        let mut pam_profile = SshProfile::new("pam-test", "127.0.0.1", "tester");
        pam_profile.port = pam_port;
        pam_profile.auth = SshAuthMethod::KeyboardInteractive;

        let mut t1 =
            SshTransport::with_known_hosts(SessionId::new(), pam_profile.clone(), kh.clone())
                .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut s1 = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        let t1 = Arc::new(t1);
        let mut prompted1 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), s1.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        assert!(prompt.can_save);
                        prompted1 = true;
                        t1.respond_auth(
                            prompt.request_id,
                            AuthResponse::SubmitAndSave("pam-secret".into()),
                        )
                        .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => break,
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("pam 1st connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(prompted1);
        assert_eq!(store.store_calls(), 1);
        t1.close().await.unwrap();

        let mut t2 = SshTransport::with_known_hosts(SessionId::new(), pam_profile, kh)
            .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
        let mut s2 = t2.start(TerminalSize::new(80, 24)).await.unwrap();
        let mut prompted2 = false;
        let mut connected2 = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), s2.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if matches!(
                        SshPluginEvent::from_plugin_event(&pe),
                        Some(SshPluginEvent::AuthChallenge(_))
                    ) {
                        prompted2 = true;
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected2 = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("pam 2nd connect failed: {error}");
                }
                _ => {}
            }
        }
        assert!(!prompted2 && connected2);
        t2.close().await.unwrap();

        pam_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn network_changed_offline_control_is_ignored_without_probing() {
        assert!(is_network_offline_control(&TransportControl::new(
            CONTROL_NETWORK_CHANGED,
            "offline",
        )));
        assert!(is_network_offline_control(&TransportControl::new(
            CONTROL_NETWORK_CHANGED,
            "offline".to_string(),
        )));
        assert!(is_network_offline_control(&TransportControl::new(
            CONTROL_NETWORK_CHANGED,
            false,
        )));
        assert!(!is_network_offline_control(&TransportControl::new(
            CONTROL_NETWORK_CHANGED,
            "online",
        )));
        assert!(!is_network_offline_control(&TransportControl::new(
            CONTROL_NETWORK_CHANGED,
            true,
        )));
    }

    #[tokio::test]
    async fn ssh_remote_shell_integration_inject_memory_and_install_remote_warning() {
        use crate::types::{RemoteShellIntegrationMode, SshSessionWarningKind};

        #[derive(Clone)]
        struct ShellIntegMockServer {
            received_shell_data: Arc<Mutex<Vec<u8>>>,
            received_exec_cmds: Arc<Mutex<Vec<String>>>,
            exec_exit_code: u32,
            exec_stderr: String,
        }

        struct ShellIntegMockConn {
            cfg: ShellIntegMockServer,
            channels: HashMap<ChannelId, Channel<ServerMsg>>,
        }

        impl server::Server for ShellIntegMockServer {
            type Handler = ShellIntegMockConn;

            fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
                ShellIntegMockConn {
                    cfg: self.clone(),
                    channels: HashMap::new(),
                }
            }
        }

        impl server::Handler for ShellIntegMockConn {
            type Error = russh::Error;

            async fn auth_password(
                &mut self,
                user: &str,
                password: &str,
            ) -> Result<Auth, Self::Error> {
                if user == "tester" && password == "pw" {
                    Ok(Auth::Accept)
                } else {
                    Ok(Auth::Reject {
                        proceed_with_methods: None,
                        partial_success: false,
                    })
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

            async fn env_request(
                &mut self,
                channel: ChannelId,
                _name: &str,
                _value: &str,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                Ok(())
            }

            async fn pty_request(
                &mut self,
                channel: ChannelId,
                _term: &str,
                _cols: u32,
                _rows: u32,
                _pw: u32,
                _ph: u32,
                _modes: &[(russh::Pty, u32)],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                Ok(())
            }

            async fn shell_request(
                &mut self,
                channel: ChannelId,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                session.data(channel, b"MOTD_BANNER\r\n".as_slice())?;
                Ok(())
            }

            async fn exec_request(
                &mut self,
                channel: ChannelId,
                data: &[u8],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                self.cfg
                    .received_exec_cmds
                    .lock()
                    .push(String::from_utf8_lossy(data).into_owned());
                session.channel_success(channel)?;
                if !self.cfg.exec_stderr.is_empty() {
                    session.extended_data(channel, 1, self.cfg.exec_stderr.as_bytes().to_vec())?;
                }
                session.exit_status_request(channel, self.cfg.exec_exit_code)?;
                session.close(channel)?;
                Ok(())
            }

            async fn data(
                &mut self,
                channel: ChannelId,
                data: &[u8],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                self.cfg.received_shell_data.lock().extend_from_slice(data);
                let text = String::from_utf8_lossy(data);
                let mut reply = data.to_vec();
                // Simulate a POSIX shell executing chunk 0's `printf '%s%s\n' 'PAWSH_R_' '<nonce>'`.
                if let Some(idx) = text.find(": PAWSH_S_")
                    && text.contains("'PAWSH_R_'")
                {
                    let rest = &text[idx + ": PAWSH_S_".len()..];
                    if let Some(semi) = rest.find(';') {
                        let nonce = &rest[..semi];
                        reply.extend_from_slice(format!("PAWSH_R_{nonce}\r\n").as_bytes());
                    }
                }
                // Once the final `# PAWSH_E_` marker arrives, emit a clean integrated prompt!
                if text.contains("# PAWSH_E_") {
                    reply.extend_from_slice(b"\x1b]133;A\x07remote$ \x1b]133;B\x07");
                }
                session.data(channel, reply)?;
                Ok(())
            }
        }

        async fn run_case(
            mode: RemoteShellIntegrationMode,
            exec_exit_code: u32,
            exec_stderr: &str,
        ) -> (String, Vec<String>, Vec<SshSessionWarningKind>, String) {
            let server_key =
                PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
            let server_pub = server_key.public_key().clone();
            let shell_data = Arc::new(Mutex::new(Vec::new()));
            let exec_cmds = Arc::new(Mutex::new(Vec::new()));
            let mock = ShellIntegMockServer {
                received_shell_data: Arc::clone(&shell_data),
                received_exec_cmds: Arc::clone(&exec_cmds),
                exec_exit_code,
                exec_stderr: exec_stderr.to_string(),
            };
            let mut methods = MethodSet::empty();
            methods.push(MethodKind::Password);
            let mut server_cfg = server::Config::default();
            server_cfg.keys = vec![server_key];
            server_cfg.methods = methods;
            server_cfg.auth_rejection_time = Duration::from_millis(10);
            let cfg = Arc::new(server_cfg);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let srv = tokio::spawn(async move {
                let mut s = mock;
                let _ = s.run_on_socket(cfg, &listener).await;
            });

            let dir = unique_temp_dir("remote-shell-integ");
            let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
            kh.trust_and_append("127.0.0.1", port, &server_pub).unwrap();
            let store = Arc::new(InMemoryCredentialStore::new());
            store
                .store(
                    &CredentialKey::password("127.0.0.1", port, "tester"),
                    &crate::credentials::SecretString::new("pw".to_string()),
                )
                .await
                .unwrap();

            let mut profile = SshProfile::new("boot", "127.0.0.1", "tester");
            profile.port = port;
            profile.auth = SshAuthMethod::Password;
            profile.remote_shell_integration = mode;

            let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
                .with_credential_store(store);
            let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

            let mut warnings = Vec::new();
            while let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_secs(5), streams.control_rx.recv()).await
            {
                match ev {
                    SessionControlEvent::PluginEvent(pe) => {
                        if let Some(SshPluginEvent::SessionWarning(w)) =
                            SshPluginEvent::from_plugin_event(&pe)
                        {
                            warnings.push(w.kind);
                        }
                    }
                    SessionControlEvent::StateChanged(ConnectionState::Connected) => break,
                    SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                        panic!("connect failed: {error}");
                    }
                    _ => {}
                }
            }

            let mut output = Vec::new();
            let deadline = tokio::time::sleep(Duration::from_millis(1_500));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    () = &mut deadline => break,
                    chunk = streams.output_rx.recv() => {
                        if let Some(b) = chunk {
                            output.extend_from_slice(&b);
                            if output
                                .windows(b"\x1b]133;B\x07".len())
                                .any(|w| w == b"\x1b]133;B\x07")
                            {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
            transport.close().await.unwrap();
            srv.abort();
            let _ = fs::remove_dir_all(&dir);

            let sent = String::from_utf8_lossy(&shell_data.lock()).into_owned();
            let execs = exec_cmds.lock().clone();
            let out_str = String::from_utf8_lossy(&output).into_owned();
            (sent, execs, warnings, out_str)
        }

        // 1. InjectMemory: streams short-line leading-space bootstrap over interactive channel
        //    (zero files / zero exec channels), strips echoed bootstrap + PAWSH_R_ while preserving
        //    MOTD & prompt!
        let (sent_mem, execs_mem, warns_mem, out_mem) =
            run_case(RemoteShellIntegrationMode::InjectMemory, 0, "").await;
        assert!(sent_mem.starts_with(" : PAWSH_S_"));
        assert!(sent_mem.contains("base64"));
        assert!(sent_mem.contains("# PAWSH_E_"));
        assert!(
            sent_mem.lines().all(|line| line.len() <= 512),
            "every InjectMemory line must stay well below MAX_CANON=1024"
        );
        assert_eq!(execs_mem, Vec::<String>::new());
        assert_eq!(warns_mem, Vec::<SshSessionWarningKind>::new());
        assert!(out_mem.contains("MOTD_BANNER"), "MOTD lost: {out_mem:?}");
        assert!(
            out_mem.contains("\x1b]133;A\x07remote$ \x1b]133;B\x07"),
            "prompt lost: {out_mem:?}"
        );
        assert!(
            !out_mem.contains("PAWSH_S_")
                && !out_mem.contains("PAWSH_R_")
                && !out_mem.contains("PAWSH_E_"),
            "echoed bootstrap sequence leaked into terminal output: {out_mem:?}"
        );

        // 2. InstallRemote success: installs via exec channel to ~/.config/pawsh/shell-integration.sh
        //    and sources it cleanly without warnings!
        let (sent_inst, execs_inst, warns_inst, out_inst) =
            run_case(RemoteShellIntegrationMode::InstallRemote, 0, "").await;
        assert_eq!(execs_inst.len(), 1);
        assert!(execs_inst[0].contains("pawsh"));
        assert!(execs_inst[0].contains("shell-integration.sh"));
        assert!(sent_inst.contains("pawsh/shell-integration.sh"));
        assert_eq!(warns_inst, Vec::<SshSessionWarningKind>::new());
        assert!(out_inst.contains("MOTD_BANNER"));
        assert!(!out_inst.contains("PAWSH_S_"));

        // 3. InstallRemote failure: surfaces RemoteShellIntegrationFailed warning cleanly and does
        //    NOT send a broken source command!
        let (sent_fail, execs_fail, warns_fail, _out_fail) = run_case(
            RemoteShellIntegrationMode::InstallRemote,
            1,
            "mkdir: read-only file system",
        )
        .await;
        assert_eq!(execs_fail.len(), 1);
        assert_eq!(sent_fail, "");
        assert!(matches!(
            warns_fail.as_slice(),
            [SshSessionWarningKind::RemoteShellIntegrationFailed { detail }]
                if detail.contains("read-only file system")
        ));
    }

    #[tokio::test]
    async fn ssh_remote_shell_integration_handles_slow_debian_motd_fish_appliances_native_osc133_and_non_pty()
     {
        use crate::types::{RemoteShellIntegrationMode, RequestTty};

        #[derive(Clone)]
        struct ScenarioMockServer {
            received_shell_data: Arc<Mutex<Vec<u8>>>,
            received_exec_cmds: Arc<Mutex<Vec<String>>>,
            exec_stdout: String,
            /// Ordered `(delay_ms, payload)` bursts emitted by `shell_request`.
            shell_bursts: Vec<(u64, Vec<u8>)>,
            /// When true, simulates Readline xenl wrap (`S\rS` / `E\rE`) in echoed markers.
            wrap_echo: bool,
        }

        struct ScenarioMockConn {
            cfg: ScenarioMockServer,
            channels: HashMap<ChannelId, Channel<ServerMsg>>,
        }

        impl server::Server for ScenarioMockServer {
            type Handler = ScenarioMockConn;

            fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
                ScenarioMockConn {
                    cfg: self.clone(),
                    channels: HashMap::new(),
                }
            }
        }

        impl server::Handler for ScenarioMockConn {
            type Error = russh::Error;

            async fn auth_password(
                &mut self,
                user: &str,
                password: &str,
            ) -> Result<Auth, Self::Error> {
                if user == "tester" && password == "pw" {
                    Ok(Auth::Accept)
                } else {
                    Ok(Auth::Reject {
                        proceed_with_methods: None,
                        partial_success: false,
                    })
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

            async fn env_request(
                &mut self,
                channel: ChannelId,
                _name: &str,
                _value: &str,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                Ok(())
            }

            async fn pty_request(
                &mut self,
                channel: ChannelId,
                _term: &str,
                _cols: u32,
                _rows: u32,
                _pw: u32,
                _ph: u32,
                _modes: &[(russh::Pty, u32)],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                Ok(())
            }

            async fn shell_request(
                &mut self,
                channel: ChannelId,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                let handle = session.handle();
                let bursts = self.cfg.shell_bursts.clone();
                tokio::spawn(async move {
                    for (delay_ms, payload) in bursts {
                        if delay_ms > 0 {
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        }
                        let _ = handle.data(channel, payload).await;
                    }
                });
                Ok(())
            }

            async fn exec_request(
                &mut self,
                channel: ChannelId,
                data: &[u8],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                self.cfg
                    .received_exec_cmds
                    .lock()
                    .push(String::from_utf8_lossy(data).into_owned());
                session.channel_success(channel)?;
                if !self.cfg.exec_stdout.is_empty() {
                    session.data(channel, self.cfg.exec_stdout.as_bytes().to_vec())?;
                }
                session.exit_status_request(channel, 0)?;
                session.close(channel)?;
                Ok(())
            }

            async fn data(
                &mut self,
                channel: ChannelId,
                data: &[u8],
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                self.cfg.received_shell_data.lock().extend_from_slice(data);
                let text = String::from_utf8_lossy(data);
                let mut reply = if self.cfg.wrap_echo {
                    text.replace("PAWSH_S_", "PAWSH_S\rS_")
                        .replace("PAWSH_E_", "PAWSH_E\rE_")
                        .into_bytes()
                } else {
                    data.to_vec()
                };
                if let Some(idx) = text.find("PAWSH_S_")
                    && text.contains("'PAWSH_R_'")
                {
                    let rest = &text[idx + "PAWSH_S_".len()..];
                    if let Some(semi) = rest.find(';') {
                        let nonce = &rest[..semi];
                        reply.extend_from_slice(format!("PAWSH_R_{nonce}\r\n").as_bytes());
                    }
                }
                if text.contains("PAWSH_E_") {
                    reply.extend_from_slice(
                        b"\r\x1b[2K\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07",
                    );
                }
                session.data(channel, reply)?;
                Ok(())
            }
        }

        async fn run_scenario(
            mode: RemoteShellIntegrationMode,
            request_tty: RequestTty,
            exec_stdout: &str,
            shell_bursts: Vec<(u64, Vec<u8>)>,
            wrap_echo: bool,
            early_user_write: Option<&[u8]>,
            wait_ms: u64,
        ) -> (String, Vec<String>, String) {
            let server_key =
                PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
            let server_pub = server_key.public_key().clone();
            let shell_data = Arc::new(Mutex::new(Vec::new()));
            let exec_cmds = Arc::new(Mutex::new(Vec::new()));
            let mock = ScenarioMockServer {
                received_shell_data: Arc::clone(&shell_data),
                received_exec_cmds: Arc::clone(&exec_cmds),
                exec_stdout: exec_stdout.to_string(),
                shell_bursts,
                wrap_echo,
            };
            let mut methods = MethodSet::empty();
            methods.push(MethodKind::Password);
            let mut server_cfg = server::Config::default();
            server_cfg.keys = vec![server_key];
            server_cfg.methods = methods;
            server_cfg.auth_rejection_time = Duration::from_millis(10);
            let cfg = Arc::new(server_cfg);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let srv = tokio::spawn(async move {
                let mut s = mock;
                let _ = s.run_on_socket(cfg, &listener).await;
            });

            let dir = unique_temp_dir("remote-si-scenario");
            let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
            kh.trust_and_append("127.0.0.1", port, &server_pub).unwrap();
            let store = Arc::new(InMemoryCredentialStore::new());
            store
                .store(
                    &CredentialKey::password("127.0.0.1", port, "tester"),
                    &crate::credentials::SecretString::new("pw".to_string()),
                )
                .await
                .unwrap();

            let mut profile = SshProfile::new("scenario", "127.0.0.1", "tester");
            profile.port = port;
            profile.auth = SshAuthMethod::Password;
            profile.remote_shell_integration = mode;
            profile.request_tty = request_tty;

            let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
                .with_credential_store(store);
            let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

            while let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_secs(5), streams.control_rx.recv()).await
            {
                match ev {
                    SessionControlEvent::StateChanged(ConnectionState::Connected) => break,
                    SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                        panic!("connect failed: {error}");
                    }
                    _ => {}
                }
            }

            if let Some(bytes) = early_user_write {
                transport.write(bytes).await.unwrap();
            }

            let mut output = Vec::new();
            let deadline = tokio::time::sleep(Duration::from_millis(wait_ms));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    () = &mut deadline => break,
                    chunk = streams.output_rx.recv() => {
                        if let Some(b) = chunk {
                            output.extend_from_slice(&b);
                            if early_user_write.is_none()
                                && output
                                    .windows(b"\r\x1b[2K\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07".len())
                                    .any(|w| w == b"\r\x1b[2K\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07")
                            {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
            transport.close().await.unwrap();
            srv.abort();
            let _ = fs::remove_dir_all(&dir);

            let sent = String::from_utf8_lossy(&shell_data.lock()).into_owned();
            let execs = exec_cmds.lock().clone();
            let out_str = String::from_utf8_lossy(&output).into_owned();
            (sent, execs, out_str)
        }

        // 1. Slow Debian RainYun MOTD + `You have new mail.` + `Last login:` + `root@localhost:~# `
        //    + Readline xenl-wrapped echo (`S\rS` / `E\rE`): preserves all MOTD lines, activates
        //    OSC 133 cleanly, and leaks zero bootstrap markers!
        let (sent_debian, execs_debian, out_debian) = run_scenario(
            RemoteShellIntegrationMode::InjectMemory,
            RequestTty::Auto,
            "",
            vec![
                (
                    10,
                    b"Linux localhost 5.10.0-34-amd64 #1 SMP Debian 5.10.234-1 x86_64\r\nWelcome to RainYun Cloud Services\r\n".to_vec(),
                ),
                (
                    220,
                    b"You have new mail.\r\nLast login: Mon Dec 28 20:45:09 2026 from 142.249.36.198\r\n".to_vec(),
                ),
                (180, b"\x1b[?2004hroot@localhost:~# ".to_vec()),
            ],
            true,
            None,
            2_500,
        )
        .await;
        assert_eq!(execs_debian, Vec::<String>::new());
        assert!(sent_debian.starts_with(" : PAWSH_S_"));
        assert!(sent_debian.contains("# PAWSH_E_"));
        assert!(out_debian.contains("Welcome to RainYun Cloud Services"));
        assert!(out_debian.contains("You have new mail."));
        assert!(out_debian.contains("Last login: Mon Dec 28"));
        assert!(out_debian.contains("\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07"));
        assert!(
            !out_debian.contains("PAWSH_S_")
                && !out_debian.contains("PAWSH_R_")
                && !out_debian.contains("PAWSH_E_"),
            "wrapped echo leaked into output: {out_debian:?}"
        );

        // 2. InstallRemote on Fish login shell: detects `__PAWSH_SHELL__=/usr/bin/fish` and
        //    sources `~/.config/pawsh/shell-integration.fish` cleanly!
        let (sent_fish, execs_fish, out_fish) = run_scenario(
            RemoteShellIntegrationMode::InstallRemote,
            RequestTty::Auto,
            "__PAWSH_SHELL__=/usr/bin/fish\n",
            vec![(10, b"user@host ~> ".to_vec())],
            false,
            None,
            1_500,
        )
        .await;
        assert_eq!(execs_fish.len(), 1);
        assert!(sent_fish.starts_with(" true PAWSH_S_"));
        assert!(sent_fish.contains("shell-integration.fish"));
        assert!(out_fish.contains("\x1b]133;A\x07root@localhost:~# \x1b]133;B\x07"));

        // 3. InstallRemote on unsupported shell (`tcsh`): installs without error but sends ZERO
        //    broken POSIX syntax into the PTY!
        let (sent_tcsh, execs_tcsh, _out_tcsh) = run_scenario(
            RemoteShellIntegrationMode::InstallRemote,
            RequestTty::Auto,
            "__PAWSH_SHELL__=/bin/tcsh\n",
            vec![(10, b"host% ".to_vec())],
            false,
            None,
            300,
        )
        .await;
        assert_eq!(execs_tcsh.len(), 1);
        assert_eq!(sent_tcsh, "", "must not inject POSIX script into tcsh");

        // 4. Native OSC 133 already present -> skips injection completely!
        let (sent_native, _, _) = run_scenario(
            RemoteShellIntegrationMode::InjectMemory,
            RequestTty::Auto,
            "",
            vec![(10, b"\x1b]133;A\x07user@host:~$ \x1b]133;B\x07".to_vec())],
            false,
            None,
            300,
        )
        .await;
        assert_eq!(
            sent_native, "",
            "must skip injection when OSC 133 already active"
        );

        // 5. Network appliance / password / alt-screen TUI -> sends ZERO bytes!
        for unsafe_banner in [
            b"Router(config)# ".as_slice(),
            b"Password: ".as_slice(),
            b"\x1b[?1049hTUI Menu".as_slice(),
        ] {
            let (sent_unsafe, _, _) = run_scenario(
                RemoteShellIntegrationMode::InjectMemory,
                RequestTty::Auto,
                "",
                vec![(10, unsafe_banner.to_vec())],
                false,
                None,
                300,
            )
            .await;
            assert_eq!(
                sent_unsafe,
                "",
                "must never inject into unsafe/appliance banner {:?}",
                String::from_utf8_lossy(unsafe_banner)
            );
        }

        // 6. RequestTTY = No (`!pty_allocated`) -> sends ZERO execs and ZERO PTY bytes!
        let (sent_notty, execs_notty, _) = run_scenario(
            RemoteShellIntegrationMode::InstallRemote,
            RequestTty::No,
            "__PAWSH_SHELL__=/bin/bash\n",
            vec![(10, b"root@localhost:~# ".to_vec())],
            false,
            None,
            300,
        )
        .await;
        assert_eq!(execs_notty, Vec::<String>::new());
        assert_eq!(sent_notty, "");

        // 7. User types before prompt settles -> cancels deferred bootstrap cleanly!
        let (sent_user, _, _) = run_scenario(
            RemoteShellIntegrationMode::InjectMemory,
            RequestTty::Auto,
            "",
            vec![(100, b"root@localhost:~# ".to_vec())],
            false,
            Some(b"ls\n"),
            300,
        )
        .await;
        assert_eq!(
            sent_user, "ls\n",
            "user input before prompt settle must cancel bootstrap without interleaving"
        );
    }

    #[test]
    fn ssh_transport_propagates_configured_term_and_per_host_override() {
        let mut profile = SshProfile::new("prod", "10.0.0.10", "ops");
        // Default without overrides falls back to xterm-256color.
        let t_default = SshTransport::new(SessionId::new(), profile.clone());
        assert_eq!(t_default.effective_term(), "xterm-256color");

        // Global terminal.term setting propagates cleanly to SSH transport.
        let t_global =
            SshTransport::new(SessionId::new(), profile.clone()).with_default_term("pawsh");
        assert_eq!(t_global.effective_term(), "pawsh");

        // Invalid/unsafe TERM string sanitizes back to xterm-256color.
        let t_bad =
            SshTransport::new(SessionId::new(), profile.clone()).with_default_term("bad term\n");
        assert_eq!(t_bad.effective_term(), "xterm-256color");

        // Per-host SSH profile override wins over global default_term and round-trips via SessionTarget.
        profile.term = Some("xterm-direct".to_string());
        let target = profile.to_session_target();
        let restored = SshProfile::from_session_target(&target).expect("roundtrip SshProfile");
        assert_eq!(restored.term.as_deref(), Some("xterm-direct"));
        let t_override = SshTransport::new(SessionId::new(), restored).with_default_term("pawsh");
        assert_eq!(t_override.effective_term(), "xterm-direct");
    }

    #[tokio::test]
    async fn totp_keyboard_interactive_autofill_succeeds_and_loop_guard_stops_repeat_on_rejection()
    {
        use crate::credentials::SecretString;
        use crate::totp::{TotpConfig, generate_totp_now_from_base32, totp_credential_key};

        let secret_b32 = SecretString::new("JBSWY3DPEHPK3PXP");
        let totp_cfg = TotpConfig {
            enabled: true,
            digits: 6,
            period_secs: 30,
            ..TotpConfig::default()
        };
        let expected_code = generate_totp_now_from_base32(&secret_b32, &totp_cfg)
            .unwrap()
            .expose_code()
            .to_string();

        // 1. Auto-fill happy path: server expects live RFC 6238 code and accepts with ZERO prompts!
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mock = MockSshServer {
            expected_password: None,
            allowed_pubkey: None,
            kbi_answer: Some(expected_code),
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port, srv_handle) = spawn_mock_server(server_key, mock).await;

        let dir = unique_temp_dir("totp-autofill");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, &server_pub).unwrap();

        let mut profile = SshProfile::new("totp-srv", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::KeyboardInteractive;
        profile.totp = Some(totp_cfg.clone());

        let store = Arc::new(InMemoryCredentialStore::new());
        store.insert_sync(&totp_credential_key(&profile.id), secret_b32.clone());

        let mut transport =
            SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh.clone())
                .with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>)
                .with_connect_timeout(Duration::from_secs(5));
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut saw_connected = false;
        let mut saw_autofill_notice = false;
        let mut saw_auth_prompt = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                    break;
                }
                SessionControlEvent::Notice(notice) => {
                    if notice.message.contains("TOTP") {
                        saw_autofill_notice = true;
                    }
                }
                SessionControlEvent::PluginEvent(pe) => {
                    if matches!(
                        SshPluginEvent::from_plugin_event(&pe),
                        Some(SshPluginEvent::AuthChallenge(_))
                    ) {
                        saw_auth_prompt = true;
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("expected TOTP auto-fill success, got failure: {error}");
                }
                _ => {}
            }
        }
        assert!(saw_connected, "TOTP auto-fill should authenticate cleanly");
        assert!(
            saw_autofill_notice,
            "TOTP auto-fill should emit bilingual notice"
        );
        assert!(
            !saw_auth_prompt,
            "TOTP auto-fill must not prompt user when server accepts live code"
        );
        transport.close().await.unwrap();
        srv_handle.abort();

        // 2. Loop-guard path: server rejects auto-filled code -> MUST fall back to interactive
        //    AuthChallenge with status_hint instead of infinitely auto-submitting!
        let server_key2 =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub2 = server_key2.public_key().clone();
        let mock2 = MockSshServer {
            expected_password: None,
            allowed_pubkey: None,
            kbi_answer: Some("999999-manual-override".to_string()),
            observed_resizes: Arc::new(Mutex::new(Vec::new())),
        };
        let (port2, srv_handle2) = spawn_mock_server(server_key2, mock2).await;
        kh.trust_and_append("127.0.0.1", port2, &server_pub2)
            .unwrap();

        let mut profile2 = profile;
        profile2.port = port2;
        let store2 = Arc::new(InMemoryCredentialStore::new());
        store2.insert_sync(&totp_credential_key(&profile2.id), secret_b32);

        let mut transport2 = SshTransport::with_known_hosts(SessionId::new(), profile2, kh)
            .with_credential_store(Arc::clone(&store2) as Arc<dyn CredentialStore>)
            .with_connect_timeout(Duration::from_secs(5));
        let mut streams2 = transport2.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut saw_manual_fallback_hint = false;
        let mut connected_after_manual = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams2.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SshPluginEvent::AuthChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        if prompt
                            .status_hint
                            .as_deref()
                            .is_some_and(|h| h.contains("TOTP"))
                        {
                            saw_manual_fallback_hint = true;
                        }
                        transport2
                            .respond_auth(
                                prompt.request_id,
                                AuthResponse::Submit("999999-manual-override".into()),
                            )
                            .unwrap();
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    connected_after_manual = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("expected manual fallback success, got failure: {error}");
                }
                _ => {}
            }
        }
        assert!(
            saw_manual_fallback_hint,
            "loop guard must fall back to manual prompt with TOTP rejection hint"
        );
        assert!(connected_after_manual);
        // Keychain read for TOTP secret happened strictly ONCE (loop guard stopped repeat fetches!)
        assert_eq!(store2.get_calls(), 1);
        transport2.close().await.unwrap();
        srv_handle2.abort();
        let _ = fs::remove_dir_all(&dir);
    }
}
