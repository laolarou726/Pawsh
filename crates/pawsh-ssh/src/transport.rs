use crate::known_hosts::{HostKeyVerification, KnownHostsStore};
use crate::prompts::SshPromptBroker;
use crate::ssh_config::expand_tilde;
use async_trait::async_trait;
use parking_lot::Mutex;
use pawsh_core::{
    AuthPromptKind, AuthResponse, ConnectionState, ConnectionTarget, HostKeyDecision,
    HostKeyStatus, SessionEvent, SessionId, SessionTransport, SshAuthMethod, SshProfile,
    TerminalSize, TransportError,
};
use russh::client::{
    self, AuthResult, ChannelOpenHandle, Config as RusshConfig, DisconnectReason, Handle, Handler,
    KeyboardInteractiveAuthResponse, Msg, Session,
};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{Channel, ChannelMsg, ChannelOpenFailure, Disconnect, MethodKind, MethodSet, SshId};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

/// Default TCP/handshake connect timeout for SSH sessions.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum interactive password / passphrase retry attempts per authentication phase.
const MAX_INTERACTIVE_AUTH_ATTEMPTS: usize = 3;

/// Internal command channel sent from `SshTransport` methods to the active Tokio driver task.
enum TransportCommand {
    Write(Vec<u8>),
    Resize(TerminalSize),
    Close,
}

struct ActiveSession {
    cmd_tx: mpsc::UnboundedSender<TransportCommand>,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
}

/// Pure-Rust asynchronous SSH transport powered by `russh` + `tokio`.
pub struct SshTransport {
    session_id: SessionId,
    target: ConnectionTarget,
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

    pub fn with_known_hosts(
        session_id: SessionId,
        profile: SshProfile,
        known_hosts: KnownHostsStore,
    ) -> Self {
        Self {
            session_id,
            target: ConnectionTarget::Ssh(profile),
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

    fn ssh_profile(&self) -> Result<SshProfile, TransportError> {
        match &self.target {
            ConnectionTarget::Ssh(profile) => Ok(profile.clone()),
            ConnectionTarget::LocalShell(_) => Err(TransportError::Unsupported(
                "SshTransport requires ConnectionTarget::Ssh".to_string(),
            )),
        }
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

    fn target(&self) -> &ConnectionTarget {
        &self.target
    }

    async fn start(
        &mut self,
        initial_size: TerminalSize,
    ) -> Result<mpsc::UnboundedReceiver<SessionEvent>, TransportError> {
        let profile = self.ssh_profile()?;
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

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (done_tx, done_rx) = watch::channel(false);

        *self.active.lock() = Some(ActiveSession {
            cmd_tx,
            cancel_tx,
            done_rx,
        });

        let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Connecting));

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
                event_tx,
                cmd_rx,
                cancel_rx,
                last_error,
            )
            .await;
            let _ = done_tx.send(true);
        });

        Ok(event_rx)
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

    fn respond_host_key(
        &self,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Result<(), TransportError> {
        self.prompts.resolve_host_key(request_id, decision)
    }

    fn respond_auth(
        &self,
        request_id: u64,
        response: AuthResponse,
    ) -> Result<(), TransportError> {
        self.prompts.resolve_auth(request_id, response)
    }
}

/// Custom error type for [`PawshClientHandler`] so host-key rejection and user cancellation
/// propagate cleanly out of `russh::client::connect_stream`.
#[derive(Debug, Error)]
enum SshHandlerError {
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

struct PawshClientHandler {
    session_id: SessionId,
    host: String,
    port: u16,
    forward_agent: bool,
    known_hosts: KnownHostsStore,
    prompts: Arc<SshPromptBroker>,
    event_tx: mpsc::UnboundedSender<SessionEvent>,
    disconnect_reason: Arc<Mutex<Option<String>>>,
}

impl Handler for PawshClientHandler {
    type Error = SshHandlerError;

    async fn auth_banner(&mut self, banner: &str, _session: &mut Session) -> Result<(), Self::Error> {
        if !banner.is_empty() {
            let normalized = banner.replace("\r\n", "\n").replace('\n', "\r\n");
            let _ = self
                .event_tx
                .send(SessionEvent::Output(normalized.into_bytes()));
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
            .verify_public_key(&self.host, self.port, &pubkey)
            .map_err(|err| {
                SshHandlerError::HostKeyRejected(format!(
                    "failed to verify known_hosts for {}:{}: {err}",
                    self.host, self.port
                ))
            })?;

        match verification {
            HostKeyVerification::Trusted => Ok(true),
            HostKeyVerification::Unknown {
                fingerprint,
                key_type,
            } => {
                let decision = self
                    .prompts
                    .request_host_key(
                        &self.event_tx,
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
                        if let Err(err) =
                            self.known_hosts
                                .trust_and_append(&self.host, self.port, &pubkey)
                        {
                            tracing::warn!(?err, "failed to append trusted key to known_hosts");
                            let _ = self.event_tx.send(SessionEvent::Error(format!(
                                "Warning: could not save host key to known_hosts: {err}"
                            )));
                        }
                        Ok(true)
                    }
                    HostKeyDecision::Reject => Err(SshHandlerError::HostKeyRejected(format!(
                        "{}:{} (rejected by user)",
                        self.host, self.port
                    ))),
                }
            }
            HostKeyVerification::Mismatch {
                expected_fingerprint,
                actual_fingerprint,
                key_type,
            } => {
                // Always surface the MITM mismatch alert to the UI (safe default: Reject).
                let decision = self
                    .prompts
                    .request_host_key(
                        &self.event_tx,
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
                        if let Err(err) =
                            self.known_hosts
                                .replace_host_key(&self.host, self.port, &pubkey)
                        {
                            tracing::warn!(?err, "failed to replace host key in known_hosts");
                            let _ = self.event_tx.send(SessionEvent::Error(format!(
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
        if !self.forward_agent {
            reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
            return Ok(());
        }

        #[cfg(unix)]
        {
            if let Ok(sock_path) = std::env::var("SSH_AUTH_SOCK")
                && let Ok(mut agent_stream) = tokio::net::UnixStream::connect(&sock_path).await
            {
                reply.accept().await;
                let mut channel_stream = channel.into_stream();
                tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut channel_stream, &mut agent_stream)
                        .await;
                });
                return Ok(());
            }
        }

        #[cfg(not(unix))]
        let _ = channel;

        reply.reject(ChannelOpenFailure::ConnectFailed).await;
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

#[allow(clippy::too_many_arguments)]
async fn run_ssh_session(
    session_id: SessionId,
    profile: SshProfile,
    initial_size: TerminalSize,
    known_hosts: KnownHostsStore,
    prompts: Arc<SshPromptBroker>,
    connect_timeout: Duration,
    event_tx: mpsc::UnboundedSender<SessionEvent>,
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
        &event_tx,
        Arc::clone(&disconnect_reason),
        &mut cancel_rx,
    )
    .await;

    let (handle, _jump_handle) = match connect_result {
        Ok(pair) => pair,
        Err(TransportError::Closed) => {
            let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Disconnected {
                reason: Some("cancelled".to_string()),
            }));
            return;
        }
        Err(err) => {
            let msg = err.to_string();
            *last_error.lock() = Some(msg.clone());
            let _ = event_tx.send(SessionEvent::Error(msg.clone()));
            let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Failed {
                error: msg,
            }));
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
                let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Disconnected {
                    reason: Some("closed by user".to_string()),
                }));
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
            let _ = event_tx.send(SessionEvent::Error(msg.clone()));
            let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Failed {
                error: msg,
            }));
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
        let _ = event_tx.send(SessionEvent::Error(msg.clone()));
        let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Failed {
            error: msg,
        }));
        let _ = handle
            .disconnect(Disconnect::ByApplication, "pty request failed", "en")
            .await;
        return;
    }

    if let Err(err) = channel.request_shell(true).await {
        let msg = format!("failed to start remote shell: {err}");
        *last_error.lock() = Some(msg.clone());
        let _ = event_tx.send(SessionEvent::Error(msg.clone()));
        let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Failed {
            error: msg,
        }));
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

    let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Connected));

    let (mut read_half, write_half) = channel.split();
    let mut user_closed = false;
    let mut exit_code: Option<i32> = None;

    loop {
        tokio::select! {
            msg = read_half.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        if event_tx.send(SessionEvent::Output(data.to_vec())).is_err() {
                            user_closed = true;
                            break;
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, ext: _ }) => {
                        if event_tx.send(SessionEvent::Output(data.to_vec())).is_err() {
                            user_closed = true;
                            break;
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_code = Some(exit_status as i32);
                        let _ = event_tx.send(SessionEvent::Exited { code: exit_code });
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, error_message, .. }) => {
                        let reason = if error_message.is_empty() {
                            format!("terminated by signal {signal_name:?}")
                        } else {
                            format!("terminated by signal {signal_name:?}: {error_message}")
                        };
                        *disconnect_reason.lock() = Some(reason);
                        let _ = event_tx.send(SessionEvent::Exited { code: None });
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

    let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Disconnected {
        reason,
    }));
}

#[allow(clippy::too_many_arguments)]
async fn establish_and_authenticate(
    session_id: SessionId,
    profile: &SshProfile,
    known_hosts: &KnownHostsStore,
    prompts: &Arc<SshPromptBroker>,
    connect_timeout: Duration,
    event_tx: &mpsc::UnboundedSender<SessionEvent>,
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
            event_tx: event_tx.clone(),
            disconnect_reason: Arc::new(Mutex::new(None)),
        };
        let mut jump_handle = tokio::select! {
            res = client::connect_stream(build_russh_config(&jump_profile), jump_tcp, jump_handler) => {
                res.map_err(TransportError::from)?
            }
            _ = wait_cancelled(cancel_rx) => return Err(TransportError::Closed),
        };

        let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Authenticating));
        tokio::select! {
            res = authenticate_handle(&mut jump_handle, session_id, &jump_profile, prompts, event_tx) => res?,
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
            event_tx: event_tx.clone(),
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
            event_tx: event_tx.clone(),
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

    let _ = event_tx.send(SessionEvent::StateChanged(ConnectionState::Authenticating));

    tokio::select! {
        res = authenticate_handle(&mut handle, session_id, profile, prompts, event_tx) => res?,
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

/// Cached lazy query for `Handle::best_supported_rsa_hash`.
struct RsaHashCache {
    fetched: bool,
    hash_alg: Option<HashAlg>,
}

impl RsaHashCache {
    fn new() -> Self {
        Self {
            fetched: false,
            hash_alg: None,
        }
    }

    async fn get(&mut self, handle: &Handle<PawshClientHandler>) -> Option<HashAlg> {
        if !self.fetched {
            self.fetched = true;
            self.hash_alg = match handle.best_supported_rsa_hash().await {
                Ok(Some(alg)) => alg,
                Ok(None) | Err(_) => Some(HashAlg::Sha256),
            };
        }
        self.hash_alg
    }
}

async fn authenticate_handle(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    event_tx: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<(), TransportError> {
    let mut rsa_cache = RsaHashCache::new();

    match &profile.auth {
        SshAuthMethod::Agent => {
            match try_agent_auth(handle, &profile.username, &mut rsa_cache).await? {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        prompts,
                        event_tx,
                        &remaining,
                        0,
                    )
                    .await
                }
                AuthAttemptOutcome::Failed(_) => Err(TransportError::AuthFailed(
                    "SSH agent authentication failed or no matching keys in agent".to_string(),
                )),
            }
        }
        SshAuthMethod::PrivateKey {
            path,
            passphrase_protected,
        } => {
            let expanded = expand_tilde(&path.to_string_lossy(), dirs::home_dir().as_deref());
            let key = load_private_key_with_prompt(
                &expanded,
                *passphrase_protected,
                true,
                session_id,
                profile,
                prompts,
                event_tx,
            )
            .await?
            .ok_or_else(|| {
                TransportError::AuthFailed(format!(
                    "private key authentication cancelled for {}",
                    expanded.display()
                ))
            })?;

            match authenticate_with_private_key(handle, &profile.username, key, &mut rsa_cache)
                .await?
            {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        prompts,
                        event_tx,
                        &remaining,
                        0,
                    )
                    .await
                }
                AuthAttemptOutcome::Failed(_) => Err(TransportError::AuthFailed(format!(
                    "server rejected private key {}",
                    expanded.display()
                ))),
            }
        }
        SshAuthMethod::Password => {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
                event_tx,
                true,
                true,
                0,
            )
            .await
        }
        SshAuthMethod::KeyboardInteractive => {
            authenticate_keyboard_interactive(handle, session_id, profile, prompts, event_tx, 0)
                .await
        }
        SshAuthMethod::Auto => {
            let mut remaining: Option<MethodSet> = None;

            // 1. Try SSH Agent (gracefully skipped if unavailable).
            match try_agent_auth(handle, &profile.username, &mut rsa_cache).await {
                Ok(AuthAttemptOutcome::Authenticated) => return Ok(()),
                Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                    return complete_partial_auth(
                        handle, session_id, profile, prompts, event_tx, &rem, 0,
                    )
                    .await;
                }
                Ok(AuthAttemptOutcome::Failed(rem)) => {
                    if let Some(r) = rem {
                        remaining = Some(r);
                    }
                }
                Err(err) => {
                    tracing::debug!(?err, "SSH agent auth attempt skipped");
                }
            }

            // 2. Try configured IdentityFile and default private keys in ~/.ssh/.
            if method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                for key_path in candidate_key_paths(profile) {
                    if !key_path.is_file() {
                        continue;
                    }
                    let maybe_key = match load_private_key_with_prompt(
                        &key_path, false, false, session_id, profile, prompts, event_tx,
                    )
                    .await
                    {
                        Ok(k) => k,
                        Err(TransportError::Closed) => return Err(TransportError::Closed),
                        Err(err) => {
                            tracing::debug!(path = %key_path.display(), ?err, "skipping unreadable key");
                            continue;
                        }
                    };
                    let Some(key) = maybe_key else {
                        continue;
                    };
                    match authenticate_with_private_key(
                        handle,
                        &profile.username,
                        key,
                        &mut rsa_cache,
                    )
                    .await?
                    {
                        AuthAttemptOutcome::Authenticated => return Ok(()),
                        AuthAttemptOutcome::PartialSuccess(rem) => {
                            return complete_partial_auth(
                                handle, session_id, profile, prompts, event_tx, &rem, 0,
                            )
                            .await;
                        }
                        AuthAttemptOutcome::Failed(rem) => {
                            if let Some(r) = rem {
                                remaining = Some(r);
                                if !method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            // 3. Fallback to interactive Password / Keyboard-Interactive.
            let allow_password = method_allowed(remaining.as_ref(), MethodKind::Password);
            let allow_kbi = method_allowed(remaining.as_ref(), MethodKind::KeyboardInteractive);
            if !allow_password && !allow_kbi {
                return Err(TransportError::AuthFailed(format!(
                    "no supported authentication methods remaining for {}@{}",
                    profile.username, profile.host
                )));
            }
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
                event_tx,
                allow_password,
                allow_kbi,
                0,
            )
            .await
        }
    }
}

enum AuthAttemptOutcome {
    Authenticated,
    PartialSuccess(MethodSet),
    Failed(Option<MethodSet>),
}

fn method_allowed(remaining: Option<&MethodSet>, kind: MethodKind) -> bool {
    match remaining {
        None => true,
        Some(set) => set.is_empty() || set.contains(&kind),
    }
}

const MAX_PARTIAL_AUTH_DEPTH: usize = 4;

fn complete_partial_auth<'a>(
    handle: &'a mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &'a SshProfile,
    prompts: &'a Arc<SshPromptBroker>,
    event_tx: &'a mpsc::UnboundedSender<SessionEvent>,
    remaining: &'a MethodSet,
    depth: usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), TransportError>> + Send + 'a>> {
    Box::pin(async move {
        if depth >= MAX_PARTIAL_AUTH_DEPTH {
            return Err(TransportError::AuthFailed(
                "exceeded maximum multi-factor authentication steps".to_string(),
            ));
        }
        let allow_kbi = remaining.contains(&MethodKind::KeyboardInteractive);
        let allow_password = remaining.contains(&MethodKind::Password);
        if allow_kbi {
            authenticate_keyboard_interactive(
                handle,
                session_id,
                profile,
                prompts,
                event_tx,
                depth + 1,
            )
            .await
        } else if allow_password {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
                event_tx,
                true,
                false,
                depth + 1,
            )
            .await
        } else {
            Err(TransportError::AuthFailed(
                "server requires an additional unsupported authentication method".to_string(),
            ))
        }
    })
}

async fn authenticate_with_private_key(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    key: PrivateKey,
    rsa_cache: &mut RsaHashCache,
) -> Result<AuthAttemptOutcome, TransportError> {
    let hash_alg = if key.algorithm().is_rsa() {
        rsa_cache.get(handle).await
    } else {
        None
    };
    let key_with_hash = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
    let res = handle
        .authenticate_publickey(username, key_with_hash)
        .await
        .map_err(|err| TransportError::AuthFailed(format!("publickey auth error: {err}")))?;

    Ok(match res {
        AuthResult::Success => AuthAttemptOutcome::Authenticated,
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => AuthAttemptOutcome::PartialSuccess(remaining_methods),
        AuthResult::Failure {
            remaining_methods,
            partial_success: false,
        } => AuthAttemptOutcome::Failed(Some(remaining_methods)),
    })
}

async fn load_private_key_with_prompt(
    path: &Path,
    prompt_immediately: bool,
    fail_on_cancel: bool,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    event_tx: &mpsc::UnboundedSender<SessionEvent>,
) -> Result<Option<PrivateKey>, TransportError> {
    if !prompt_immediately {
        match russh::keys::load_secret_key(path, None) {
            Ok(key) => return Ok(Some(key)),
            Err(russh::keys::Error::KeyIsEncrypted) => {}
            Err(err) => {
                return Err(TransportError::AuthFailed(format!(
                    "failed to load private key {}: {err}",
                    path.display()
                )));
            }
        }
    }

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth(
                event_tx,
                session_id,
                profile.host.clone(),
                profile.username.clone(),
                AuthPromptKind::KeyPassphrase {
                    key_path: path.to_path_buf(),
                },
            )
            .await?;

        let passphrase = match response {
            AuthResponse::Submit(pass) => pass,
            AuthResponse::Cancel => {
                return if fail_on_cancel {
                    Err(TransportError::AuthFailed(
                        "key passphrase prompt cancelled by user".to_string(),
                    ))
                } else {
                    Ok(None)
                };
            }
        };

        match russh::keys::load_secret_key(path, Some(&passphrase)) {
            Ok(key) => return Ok(Some(key)),
            Err(err) => {
                tracing::debug!(attempt, ?err, path = %path.display(), "passphrase decrypt failed");
                if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS {
                    let _ = event_tx.send(SessionEvent::Error(format!(
                        "Incorrect passphrase for {}. Please try again.",
                        path.display()
                    )));
                } else {
                    return Err(TransportError::AuthFailed(format!(
                        "failed to decrypt private key {} after {} attempts",
                        path.display(),
                        MAX_INTERACTIVE_AUTH_ATTEMPTS
                    )));
                }
            }
        }
    }

    Ok(None)
}

async fn try_agent_auth(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    rsa_cache: &mut RsaHashCache,
) -> Result<AuthAttemptOutcome, TransportError> {
    #[cfg(unix)]
    {
        use russh::keys::agent::client::AgentClient;
        let mut agent = match AgentClient::connect_env().await {
            Ok(client) => client,
            Err(err) => {
                tracing::debug!(?err, "SSH_AUTH_SOCK agent unavailable");
                return Ok(AuthAttemptOutcome::Failed(None));
            }
        };
        authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await
    }

    #[cfg(windows)]
    {
        use russh::keys::agent::client::AgentClient;
        if let Ok(mut agent) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await
        {
            return authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await;
        }
        if let Ok(mut agent) = AgentClient::connect_pageant().await {
            return authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await;
        }
        Ok(AuthAttemptOutcome::Failed(None))
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (handle, username, rsa_cache);
        Ok(AuthAttemptOutcome::Failed(None))
    }
}

#[cfg(any(unix, windows))]
async fn authenticate_with_agent_client<S>(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
    rsa_cache: &mut RsaHashCache,
) -> Result<AuthAttemptOutcome, TransportError>
where
    S: russh::keys::agent::client::AgentStream + Send + Unpin + 'static,
{
    use russh::keys::agent::AgentIdentity;

    if let Some(binding) = handle.agent_session_binding() {
        let _ = agent.bind_session(binding, false).await;
    }

    let identities = match agent.request_identities().await {
        Ok(ids) => ids,
        Err(err) => {
            tracing::debug!(?err, "failed to request SSH agent identities");
            return Ok(AuthAttemptOutcome::Failed(None));
        }
    };

    let mut last_remaining: Option<MethodSet> = None;

    for identity in identities {
        let auth_res = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash_alg = if key.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_publickey_with(username, key, hash_alg, agent)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let hash_alg = if certificate.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_certificate_with(username, certificate, hash_alg, agent)
                    .await
            }
        };

        match auth_res {
            Ok(AuthResult::Success) => return Ok(AuthAttemptOutcome::Authenticated),
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            }) => return Ok(AuthAttemptOutcome::PartialSuccess(remaining_methods)),
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success: false,
            }) => {
                let still_pubkey = remaining_methods.contains(&MethodKind::PublicKey);
                last_remaining = Some(remaining_methods);
                if !still_pubkey {
                    break;
                }
            }
            Err(err) => {
                tracing::debug!(?err, "agent signing attempt failed; trying next identity");
            }
        }
    }

    Ok(AuthAttemptOutcome::Failed(last_remaining))
}

#[allow(clippy::too_many_arguments)]
async fn authenticate_password_or_kbi(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    event_tx: &mpsc::UnboundedSender<SessionEvent>,
    allow_password: bool,
    allow_kbi: bool,
    partial_depth: usize,
) -> Result<(), TransportError> {
    if !allow_password && allow_kbi {
        return authenticate_keyboard_interactive(
            handle,
            session_id,
            profile,
            prompts,
            event_tx,
            partial_depth,
        )
        .await;
    }

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth(
                event_tx,
                session_id,
                profile.host.clone(),
                profile.username.clone(),
                AuthPromptKind::Password,
            )
            .await?;

        let password = match response {
            AuthResponse::Submit(pw) => pw,
            AuthResponse::Cancel => {
                return Err(TransportError::AuthFailed(
                    "authentication cancelled by user".to_string(),
                ));
            }
        };

        let result = handle
            .authenticate_password(&profile.username, password)
            .await
            .map_err(|err| TransportError::AuthFailed(format!("password auth error: {err}")))?;

        match result {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => {
                return complete_partial_auth(
                    handle,
                    session_id,
                    profile,
                    prompts,
                    event_tx,
                    &remaining_methods,
                    partial_depth,
                )
                .await;
            }
            AuthResult::Failure {
                remaining_methods,
                partial_success: false,
            } => {
                let server_allows_pw =
                    remaining_methods.is_empty() || remaining_methods.contains(&MethodKind::Password);
                let server_allows_kbi =
                    remaining_methods.contains(&MethodKind::KeyboardInteractive);

                if !server_allows_pw && allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        prompts,
                        event_tx,
                        partial_depth,
                    )
                    .await;
                }

                if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS && server_allows_pw {
                    let _ = event_tx.send(SessionEvent::Error(
                        "Authentication failed. Check credentials and try again.".to_string(),
                    ));
                } else if allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        prompts,
                        event_tx,
                        partial_depth,
                    )
                    .await;
                } else {
                    return Err(TransportError::AuthFailed(format!(
                        "password authentication failed for {}@{}",
                        profile.username, profile.host
                    )));
                }
            }
        }
    }

    Err(TransportError::AuthFailed(format!(
        "authentication failed for {}@{}",
        profile.username, profile.host
    )))
}

async fn authenticate_keyboard_interactive(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    event_tx: &mpsc::UnboundedSender<SessionEvent>,
    partial_depth: usize,
) -> Result<(), TransportError> {
    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let mut response = handle
            .authenticate_keyboard_interactive_start(&profile.username, None)
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("keyboard-interactive auth error: {err}"))
            })?;

        loop {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    if partial_success {
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            prompts,
                            event_tx,
                            &remaining_methods,
                            partial_depth,
                        )
                        .await;
                    }
                    let can_retry = remaining_methods.is_empty()
                        || remaining_methods.contains(&MethodKind::KeyboardInteractive);
                    if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS && can_retry {
                        let _ = event_tx.send(SessionEvent::Error(
                            "Authentication failed. Check credentials and try again.".to_string(),
                        ));
                        break;
                    }
                    return Err(TransportError::AuthFailed(format!(
                        "keyboard-interactive authentication failed for {}@{}",
                        profile.username, profile.host
                    )));
                }
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name,
                    instructions,
                    prompts: kbi_prompts,
                } => {
                    let combined_instruction = match (name.trim(), instructions.trim()) {
                        ("", "") => String::new(),
                        (n, "") => n.to_string(),
                        ("", i) => i.to_string(),
                        (n, i) => format!("{n}\n{i}"),
                    };

                    let mut answers = Vec::with_capacity(kbi_prompts.len());
                    for kbi_prompt in kbi_prompts {
                        let user_reply = prompts
                            .request_auth(
                                event_tx,
                                session_id,
                                profile.host.clone(),
                                profile.username.clone(),
                                AuthPromptKind::KeyboardInteractive {
                                    instruction: combined_instruction.clone(),
                                    prompt: kbi_prompt.prompt,
                                    echo: kbi_prompt.echo,
                                },
                            )
                            .await?;

                        match user_reply {
                            AuthResponse::Submit(val) => answers.push(val),
                            AuthResponse::Cancel => {
                                return Err(TransportError::AuthFailed(
                                    "keyboard-interactive authentication cancelled by user"
                                        .to_string(),
                                ));
                            }
                        }
                    }

                    response = handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(|err| {
                            TransportError::AuthFailed(format!(
                                "keyboard-interactive response error: {err}"
                            ))
                        })?;
                }
            }
        }
    }

    Err(TransportError::AuthFailed(format!(
        "keyboard-interactive authentication failed for {}@{}",
        profile.username, profile.host
    )))
}

fn candidate_key_paths(profile: &SshProfile) -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    if let Some(ref id_file) = profile.identity_file {
        let expanded = expand_tilde(&id_file.to_string_lossy(), home.as_deref());
        if seen.insert(expanded.clone()) {
            paths.push(expanded);
        }
    }

    if let Some(ref home_dir) = home {
        let ssh_dir = home_dir.join(".ssh");
        for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
            let p = ssh_dir.join(name);
            if seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }

    paths
}

fn format_socket_addr(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Parses an OpenSSH `ProxyJump` target (`[user@]host[:port]` or `[user@][ipv6]:port`).
fn parse_jump_spec(spec: &str, default_user: &str) -> (String, String, u16) {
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
    use crate::known_hosts::HostKeyVerification;
    use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
    use russh::ChannelId;
    use ssh_key::{Algorithm, LineEnding, PrivateKey};
    use std::collections::HashMap;
    use std::fs;
    use std::net::SocketAddr;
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
        // Bind and immediately drop a listener to obtain a guaranteed closed loopback port.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unused_port = listener.local_addr().unwrap().port();
        drop(listener);

        // Direct dial_tcp returns structured ConnectionFailed error
        let dial_err = SshTransport::dial_tcp("127.0.0.1", unused_port, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(matches!(dial_err, TransportError::ConnectionFailed(_)));

        // Full SshTransport emits Connecting -> Error -> Failed state change
        let mut profile = SshProfile::new("refused", "127.0.0.1", "tester");
        profile.port = unused_port;
        profile.auth = SshAuthMethod::Password;

        let dir = unique_temp_dir("refused");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_connect_timeout(Duration::from_secs(2));

        let mut rx = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut saw_connecting = false;
        let mut saw_error = false;
        let mut saw_failed = false;

        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
            match ev {
                SessionEvent::StateChanged(ConnectionState::Connecting) => saw_connecting = true,
                SessionEvent::Error(_) => saw_error = true,
                SessionEvent::StateChanged(ConnectionState::Failed { .. }) => {
                    saw_failed = true;
                    break;
                }
                _ => {}
            }
        }

        assert!(saw_connecting, "expected Connecting state");
        assert!(saw_error, "expected Error event");
        assert!(saw_failed, "expected Failed state");

        // Subsequent write returns structured ConnectionFailed error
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
        let mut rx = transport.start(TerminalSize::new(100, 30)).await.unwrap();
        let transport = Arc::new(transport);

        let mut saw_connected = false;
        let mut output_buf = Vec::new();

        // Drive host-key challenge + password prompt until Connected & WELCOME received
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            match ev {
                SessionEvent::HostKeyChallenge(prompt) => {
                    assert_eq!(prompt.status, HostKeyStatus::Unknown);
                    assert_eq!(prompt.port, port);
                    transport
                        .respond_host_key(prompt.request_id, HostKeyDecision::AcceptAndSave)
                        .unwrap();
                }
                SessionEvent::AuthChallenge(prompt) => {
                    assert_eq!(prompt.kind, AuthPromptKind::Password);
                    transport
                        .respond_auth(prompt.request_id, AuthResponse::Submit("s3cr3t!".into()))
                        .unwrap();
                }
                SessionEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                }
                SessionEvent::Output(bytes) => {
                    output_buf.extend_from_slice(&bytes);
                    if saw_connected && output_buf.windows(7).any(|w| w == b"WELCOME") {
                        break;
                    }
                }
                SessionEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("unexpected failure: {error}");
                }
                _ => {}
            }
        }
        assert!(saw_connected);
        assert_eq!(
            kh.verify_public_key("127.0.0.1", port, &server_pub).unwrap(),
            HostKeyVerification::Trusted
        );

        // Write input and verify echoed output
        transport.write(b"ping").await.unwrap();
        let mut saw_echo = false;
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
            if let SessionEvent::Output(bytes) = ev {
                output_buf.extend_from_slice(&bytes);
                if output_buf.windows(9).any(|w| w == b"ECHO:ping") {
                    saw_echo = true;
                    break;
                }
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
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            if matches!(ev, SessionEvent::StateChanged(ConnectionState::Disconnected { .. })) {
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

        // First: seed known_hosts with a DIFFERENT key and verify Mismatch + Reject aborts cleanly!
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
        let mut rx = mismatch_transport
            .start(TerminalSize::new(80, 24))
            .await
            .unwrap();
        let mismatch_transport = Arc::new(mismatch_transport);

        let mut saw_mismatch = false;
        let mut saw_failed = false;
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(3), rx.recv()).await {
            match ev {
                SessionEvent::HostKeyChallenge(p) => {
                    assert!(matches!(p.status, HostKeyStatus::Mismatch { .. }));
                    saw_mismatch = true;
                    mismatch_transport
                        .respond_host_key(p.request_id, HostKeyDecision::Reject)
                        .unwrap();
                }
                SessionEvent::StateChanged(ConnectionState::Failed { .. }) => {
                    saw_failed = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_mismatch);
        assert!(saw_failed);

        // Now trust the real host key and authenticate with encrypted private key via passphrase prompt!
        kh.replace_host_key("127.0.0.1", port, server_key.public_key())
            .unwrap();

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh);
        let mut rx2 = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let transport = Arc::new(transport);

        let mut saw_passphrase_prompt = false;
        let mut saw_connected = false;
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(5), rx2.recv()).await {
            match ev {
                SessionEvent::AuthChallenge(prompt) => {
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
                SessionEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                    break;
                }
                SessionEvent::StateChanged(ConnectionState::Failed { error }) => {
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
        let mut rx = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let transport = Arc::new(transport);

        let mut saw_kbi = false;
        let mut saw_connected = false;
        let mut output_buf = Vec::new();
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            match ev {
                SessionEvent::AuthChallenge(prompt) => {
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
                SessionEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                }
                SessionEvent::Output(bytes) => {
                    output_buf.extend_from_slice(&bytes);
                    if saw_connected && output_buf.windows(9).any(|w| w == b"STDERR_OK") {
                        break;
                    }
                }
                SessionEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("unexpected failure: {error}");
                }
                _ => {}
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
}
