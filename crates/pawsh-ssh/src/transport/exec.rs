//! Multiplexed SSH `exec` channel [`SessionTransport`] running a command over an already
//! authenticated [`LiveSshSession`] with optional PTY allocation and terminal resize support.
//!
//! Zero re-authentication and zero impact on the host session's interactive shell.

use crate::session::LiveSshSession;
use crate::transport::x11::resolve_process_pty_env_vars;
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use pawsh_core::{
    ConnectionState, DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionControlEvent, SessionId,
    SessionTarget, SessionTransport, TerminalSize, TransportError, TransportStreams,
};
use russh::ChannelMsg;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

const EXEC_CHANNEL_OPEN_TIMEOUT: Duration = Duration::from_secs(10);

enum ExecCommand {
    Write(Vec<u8>),
    Resize(TerminalSize),
    Close,
}

struct ExecActive {
    cmd_tx: mpsc::UnboundedSender<ExecCommand>,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
}

/// [`SessionTransport`] executing a single command over a dedicated multiplexed channel on an
/// existing [`LiveSshSession`].
pub struct SshExecTransport {
    session_id: SessionId,
    target: SessionTarget,
    live_session: LiveSshSession,
    command: String,
    allocate_pty: bool,
    active: Mutex<Option<ExecActive>>,
    closed: Arc<AtomicBool>,
}

impl SshExecTransport {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        live_session: LiveSshSession,
        command: String,
        allocate_pty: bool,
    ) -> Self {
        Self {
            session_id,
            target,
            live_session,
            command,
            allocate_pty,
            active: Mutex::new(None),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn allocates_pty(&self) -> bool {
        self.allocate_pty
    }
}

#[async_trait]
impl SessionTransport for SshExecTransport {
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
        {
            let guard = self.active.lock();
            if let Some(ref active) = *guard
                && !*active.done_rx.borrow()
            {
                return Err(TransportError::Other(
                    "SSH exec transport already started".to_string(),
                ));
            }
        }

        if !self.live_session.is_connected() {
            return Err(TransportError::Closed);
        }

        let channel = tokio::time::timeout(EXEC_CHANNEL_OPEN_TIMEOUT, async {
            let ch = self.live_session.open_session_channel().await?;
            if self.allocate_pty {
                let profile = self.live_session.profile();
                for (name, value) in
                    resolve_process_pty_env_vars(&profile.set_env, &profile.send_env)
                {
                    let _ = ch.set_env(false, name, value).await;
                }
                let term = profile.effective_term(crate::types::DEFAULT_SSH_TERM);
                ch.request_pty(
                    true,
                    &term,
                    u32::from(initial_size.cols.max(1)),
                    u32::from(initial_size.rows.max(1)),
                    u32::from(initial_size.pixel_width()),
                    u32::from(initial_size.pixel_height()),
                    &[(russh::Pty::IUTF8, 1)],
                )
                .await
                .map_err(|err| {
                    TransportError::ConnectionFailed(format!(
                        "failed to allocate remote PTY for exec channel: {err}"
                    ))
                })?;
            }
            ch.exec(true, self.command.as_bytes().to_vec())
                .await
                .map_err(|err| {
                    TransportError::ConnectionFailed(format!("SSH exec request failed: {err}"))
                })?;
            Ok::<_, TransportError>(ch)
        })
        .await
        .map_err(|_| {
            TransportError::ConnectionFailed(format!(
                "timed out opening SSH exec channel after {}s",
                EXEC_CHANNEL_OPEN_TIMEOUT.as_secs()
            ))
        })??;

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<ExecCommand>();
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        let (done_tx, done_rx) = watch::channel(false);

        self.closed.store(false, Ordering::Release);
        *self.active.lock() = Some(ExecActive {
            cmd_tx,
            cancel_tx,
            done_rx,
        });

        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        if let Some(ssh_info) = self.live_session.connection_info() {
            let profile = self.live_session.profile();
            let ssh_endpoint = if profile.username.trim().is_empty() {
                format!("{}:{}", profile.host, profile.port)
            } else {
                format!("{}@{}:{}", profile.username, profile.host, profile.port)
            };
            let mut info =
                ssh_info.to_session_connection_info(&ssh_endpoint, profile.jump_host.as_deref());
            if self.target.transport_id != crate::SSH_TRANSPORT_ID {
                info.protocol = match self.target.transport_id.as_str() {
                    "docker" => "Docker (SSH)".to_string(),
                    "podman" => "Podman (SSH)".to_string(),
                    "k8s" => "Kubernetes (SSH)".to_string(),
                    other => format!("{other} (SSH)"),
                };
            }
            let _ = control_tx.send(SessionControlEvent::PluginEvent(
                info.into_plugin_event(self.target.transport_id.clone(), self.session_id),
            ));
        }

        let session_id = self.session_id;
        let allocate_pty = self.allocate_pty;
        let closed_flag = Arc::clone(&self.closed);

        tokio::spawn(async move {
            let (mut read_half, write_half) = channel.split();
            let mut exit_code: Option<i32> = None;
            let mut exit_reason: Option<String> = None;

            loop {
                tokio::select! {
                    msg = read_half.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                                let chunk = Bytes::copy_from_slice(&data);
                                if !send_output_or_cancel(&output_tx, chunk, &mut cancel_rx).await {
                                    let _ = write_half.eof().await;
                                    let _ = write_half.close().await;
                                    exit_reason = Some("closed by user".to_string());
                                    break;
                                }
                            }
                            Some(ChannelMsg::ExitStatus { exit_status }) => {
                                exit_code = Some(exit_status.cast_signed());
                                let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
                            }
                            Some(ChannelMsg::ExitSignal { signal_name, error_message, .. }) => {
                                let reason = if error_message.is_empty() {
                                    format!("terminated by signal {signal_name:?}")
                                } else {
                                    format!("terminated by signal {signal_name:?}: {error_message}")
                                };
                                exit_reason = Some(reason);
                                let _ = control_tx.send(SessionControlEvent::Exited { code: None });
                            }
                            Some(ChannelMsg::Eof) => {
                                tracing::debug!(%session_id, "SSH exec channel received EOF");
                            }
                            Some(ChannelMsg::Failure) => {
                                exit_reason = Some("remote server rejected SSH exec request".to_string());
                                break;
                            }
                            Some(ChannelMsg::Close) | None => {
                                if exit_reason.is_none()
                                    && let Some(code) = exit_code
                                    && code != 0
                                {
                                    exit_reason = Some(format!("exited with status {code}"));
                                }
                                break;
                            }
                            Some(_) => {}
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(ExecCommand::Write(bytes)) => {
                                if let Err(err) = write_half.data_bytes(bytes).await {
                                    tracing::debug!(%session_id, ?err, "SSH exec channel write failed");
                                    exit_reason = Some(format!("write failed: {err}"));
                                    break;
                                }
                            }
                            Some(ExecCommand::Resize(size)) => {
                                if allocate_pty
                                    && let Err(err) = write_half
                                        .window_change(
                                            u32::from(size.cols.max(1)),
                                            u32::from(size.rows.max(1)),
                                            u32::from(size.pixel_width()),
                                            u32::from(size.pixel_height()),
                                        )
                                        .await
                                {
                                    tracing::debug!(%session_id, ?err, "SSH exec window_change failed");
                                }
                            }
                            Some(ExecCommand::Close) | None => {
                                let _ = write_half.eof().await;
                                let _ = write_half.close().await;
                                exit_reason = Some("closed by user".to_string());
                                break;
                            }
                        }
                    }
                    () = wait_cancelled(&mut cancel_rx) => {
                        let _ = write_half.eof().await;
                        let _ = write_half.close().await;
                        exit_reason = Some("closed by user".to_string());
                        break;
                    }
                }
            }

            closed_flag.store(true, Ordering::Release);
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected {
                    reason: exit_reason,
                },
            ));
            let _ = done_tx.send(true);
        });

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
        let tx = self
            .active
            .lock()
            .as_ref()
            .map(|a| a.cmd_tx.clone())
            .ok_or(TransportError::Closed)?;
        tx.send(ExecCommand::Write(data.to_vec()))
            .map_err(|_| TransportError::Closed)
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let tx = self
            .active
            .lock()
            .as_ref()
            .map(|a| a.cmd_tx.clone())
            .ok_or(TransportError::Closed)?;
        tx.send(ExecCommand::Resize(size))
            .map_err(|_| TransportError::Closed)
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        let maybe_done_rx = {
            let guard = self.active.lock();
            if let Some(ref active) = *guard {
                let _ = active.cancel_tx.send(true);
                let _ = active.cmd_tx.send(ExecCommand::Close);
                Some(active.done_rx.clone())
            } else {
                None
            }
        };
        if let Some(mut done_rx) = maybe_done_rx
            && !*done_rx.borrow()
        {
            let _ = tokio::time::timeout(Duration::from_secs(2), done_rx.changed()).await;
        }
        Ok(())
    }
}

impl Drop for SshExecTransport {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        let active = self.active.lock().take();
        if let Some(active) = active {
            let _ = active.cancel_tx.send(true);
            let _ = active.cmd_tx.send(ExecCommand::Close);
        }
    }
}

async fn send_output_or_cancel(
    output_tx: &mpsc::Sender<Bytes>,
    chunk: Bytes,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        res = output_tx.send(chunk) => res.is_ok(),
        () = wait_cancelled(cancel_rx) => false,
    }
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
    std::future::pending::<()>().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::{
        CredentialKey, CredentialStore, InMemoryCredentialStore, SecretString,
    };
    use crate::known_hosts::KnownHostsStore;
    use crate::session::{SshClient, SshConnectOptions};
    use crate::types::{SshAuthMethod, SshProfile};
    use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
    use russh::{Channel, ChannelId, MethodKind, MethodSet};
    use ssh_key::{Algorithm, PrivateKey};
    use std::collections::HashMap;
    use std::fs;
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::net::TcpListener;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ssh-exec-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[derive(Clone, Default)]
    struct ExecMockServer {
        pty_calls: Arc<AtomicUsize>,
        pty_modes: Arc<Mutex<Vec<Vec<(russh::Pty, u32)>>>>,
        observed_env: Arc<Mutex<Vec<(String, String)>>>,
        exec_commands: Arc<Mutex<Vec<String>>>,
        resizes: Arc<Mutex<Vec<(u32, u32)>>>,
    }

    struct ExecMockConn {
        cfg: ExecMockServer,
        channels: HashMap<ChannelId, Channel<ServerMsg>>,
    }

    impl server::Server for ExecMockServer {
        type Handler = ExecMockConn;

        fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
            ExecMockConn {
                cfg: self.clone(),
                channels: HashMap::new(),
            }
        }
    }

    impl server::Handler for ExecMockConn {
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
            _channel: ChannelId,
            variable_name: &str,
            variable_value: &str,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.cfg
                .observed_env
                .lock()
                .push((variable_name.to_string(), variable_value.to_string()));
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
            modes: &[(russh::Pty, u32)],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.cfg.pty_calls.fetch_add(1, Ordering::SeqCst);
            self.cfg.pty_modes.lock().push(modes.to_vec());
            self.cfg.resizes.lock().push((col_width, row_height));
            session.channel_success(channel)?;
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
            self.cfg.resizes.lock().push((col_width, row_height));
            session.channel_success(channel)?;
            Ok(())
        }

        async fn exec_request(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let cmd = String::from_utf8_lossy(data).into_owned();
            self.cfg.exec_commands.lock().push(cmd.clone());
            session.channel_success(channel)?;
            session.data(channel, b"EXEC_OUT\n".as_slice())?;
            session.extended_data(channel, 1, b"EXEC_ERR\n".as_slice())?;
            if cmd == "non-pty" {
                session.exit_status_request(channel, 0)?;
                session.eof(channel)?;
                session.close(channel)?;
            }
            Ok(())
        }

        async fn data(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let mut echoed = b"STDIN:".to_vec();
            echoed.extend_from_slice(data);
            session.data(channel, echoed)?;
            if data.windows(4).any(|w| w == b"quit") {
                session.exit_status_request(channel, 0)?;
                session.eof(channel)?;
                session.close(channel)?;
            }
            Ok(())
        }
    }

    async fn connect_mock_live(
        mock: ExecMockServer,
    ) -> (LiveSshSession, PathBuf, tokio::task::JoinHandle<()>) {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::Password);
        let mut cfg = server::Config::default();
        cfg.keys = vec![server_key];
        cfg.methods = methods;
        cfg.auth_rejection_time = Duration::from_millis(10);
        let config = Arc::new(cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv = tokio::spawn(async move {
            let mut m = mock;
            let _ = m.run_on_socket(config, &listener).await;
        });

        let dir = unique_temp_dir("roundtrip");
        let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
        kh.trust_and_append("127.0.0.1", port, &server_pub).unwrap();

        let store = Arc::new(InMemoryCredentialStore::new());
        store
            .store(
                &CredentialKey::password("127.0.0.1", port, "tester"),
                &SecretString::from("pw"),
            )
            .await
            .unwrap();

        let mut profile = SshProfile::new("mock-exec", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: store,
                connect_timeout: Duration::from_secs(3),
                ..Default::default()
            },
        )
        .await
        .expect("connect mock SSH server");

        (live, dir, srv)
    }

    #[tokio::test]
    async fn pty_and_non_pty_exec_transport_roundtrip_and_detached_error() {
        // 1. Detached session fails cleanly with TransportError::Closed.
        let detached = LiveSshSession::new_detached(
            SessionId::new(),
            Arc::new(SshProfile::new("detached", "127.0.0.1", "tester")),
        );
        let mut bad = SshExecTransport::new(
            SessionId::new(),
            SessionTarget::local_default(),
            detached,
            "echo hi".to_string(),
            true,
        );
        assert!(matches!(
            bad.start(TerminalSize::new(80, 24)).await,
            Err(TransportError::Closed)
        ));

        // 2. PTY exec roundtrip: pty_request, stdout+stderr, write, resize, exit status & disconnect.
        let mock = ExecMockServer::default();
        let (live, dir, srv) = connect_mock_live(mock.clone()).await;

        let target = SessionTarget::custom("docker", "web-1", &serde_json::json!({})).unwrap();
        let mut pty_transport = SshExecTransport::new(
            SessionId::new(),
            target.clone(),
            live.clone(),
            "docker exec -it web-1 /bin/sh".to_string(),
            true,
        );
        let mut streams = pty_transport
            .start(TerminalSize::new(100, 30))
            .await
            .expect("start PTY exec");

        let mut connected = false;
        let mut exited_code = None;
        let mut disconnected = false;
        let mut output = Vec::new();

        pty_transport
            .resize(TerminalSize::new(132, 42))
            .await
            .unwrap();
        pty_transport.write(b"quit\n").await.unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !disconnected {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for PTY exec exit");
            tokio::select! {
                ev = tokio::time::timeout(remaining, streams.control_rx.recv()) => {
                    if let Ok(Some(ev)) = ev {
                        match ev {
                            SessionControlEvent::StateChanged(ConnectionState::Connected) => connected = true,
                            SessionControlEvent::Exited { code } => exited_code = code,
                            SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. }) => disconnected = true,
                            _ => {}
                        }
                    }
                }
                chunk = tokio::time::timeout(remaining, streams.output_rx.recv()) => {
                    if let Ok(Some(bytes)) = chunk {
                        output.extend_from_slice(&bytes);
                    }
                }
            }
        }
        // Drain any trailing output chunks buffered before disconnect.
        while let Ok(bytes) = streams.output_rx.try_recv() {
            output.extend_from_slice(&bytes);
        }

        let out_str = String::from_utf8_lossy(&output);
        assert!(connected);
        assert_eq!(exited_code, Some(0));
        assert!(out_str.contains("EXEC_OUT"), "got: {out_str}");
        assert!(out_str.contains("EXEC_ERR"), "got: {out_str}");
        assert!(out_str.contains("STDIN:quit"), "got: {out_str}");
        assert_eq!(mock.pty_calls.load(Ordering::SeqCst), 1);
        assert!(
            mock.pty_modes
                .lock()
                .iter()
                .any(|m| m.contains(&(russh::Pty::IUTF8, 1))),
            "expected IUTF8 PTY mode on SSH exec PTY request"
        );
        assert!(
            mock.observed_env
                .lock()
                .iter()
                .any(|(k, v)| k == "LANG" && pawsh_core::is_valid_utf8_locale(v)),
            "expected valid UTF-8 LANG env on SSH PTY exec channel, got: {:?}",
            *mock.observed_env.lock()
        );
        assert!(
            mock.observed_env
                .lock()
                .iter()
                .any(|(k, v)| k == "LESSCHARSET" && pawsh_core::is_utf8_lesscharset(v)),
            "expected UTF-8 LESSCHARSET env on SSH PTY exec channel, got: {:?}",
            *mock.observed_env.lock()
        );
        assert!(mock.resizes.lock().contains(&(100, 30)));
        assert!(mock.resizes.lock().contains(&(132, 42)));
        assert_eq!(
            mock.exec_commands.lock().first().map(String::as_str),
            Some("docker exec -it web-1 /bin/sh")
        );
        pty_transport.close().await.unwrap();

        // 3. Non-PTY exec must NOT call pty_request.
        let mut raw_transport = SshExecTransport::new(
            SessionId::new(),
            target,
            live.clone(),
            "non-pty".to_string(),
            false,
        );
        let mut raw_streams = raw_transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("start non-PTY exec");
        let mut raw_done = false;
        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(3), raw_streams.control_rx.recv()).await
        {
            if matches!(
                ev,
                SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. })
            ) {
                raw_done = true;
                break;
            }
        }
        assert!(raw_done);
        assert_eq!(mock.pty_calls.load(Ordering::SeqCst), 1);
        raw_transport.close().await.unwrap();

        live.disconnect().await;
        srv.abort();
        let _ = fs::remove_dir_all(&dir);
    }
}
