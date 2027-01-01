//! End-to-end loopback integration tests covering Wave 1B SSH Core Engine features:
//! - Multi-hop `ProxyJump` (2-hop `direct-tcpip` chain + alias resolution)
//! - HTTP CONNECT (Basic auth) and SOCKS5 (RFC 1928/1929) proxy routing
//! - YubiKey / FIDO2 (`sk-ssh-ed25519@openssh.com`) hardware key auth + touch events
//! - Seamless silent reconnect preserving `SessionId`/`TransportStreams` + epoch bump
//! - Port forwarding (`-L` Local, `-R` Remote, `-D` Dynamic SOCKS5) + atomic `TunnelCounters`
//! - Pipelined SFTP v3 (`from_live_session` + `ls`/`stat`/`mkdir`/`rename`/`upload`/`download`/cancel)
//! - SCP (`resolve_target_directory` + automatic SFTP fallback when remote lacks `scp`)
//! - Lightweight remote telemetry (`RemoteTelemetryHandle` + `collect_once` + `Unsupported` fallback)

use parking_lot::Mutex;
use pawsh_core::{
    CONTROL_CANCEL_RECONNECT, CONTROL_SYSTEM_WAKE, ConnectionState, SessionControlEvent, SessionId,
    SessionReconnectUpdate, SessionTransport, TerminalSize, TransportControl,
};
use pawsh_ssh::sftp::protocol::{
    EXT_POSIX_RENAME, FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_NO_SUCH_FILE,
    SSH_FX_OK, SSH_FXP_ATTRS, SSH_FXP_CLOSE, SSH_FXP_DATA, SSH_FXP_EXTENDED, SSH_FXP_HANDLE,
    SSH_FXP_INIT, SSH_FXP_LSTAT, SSH_FXP_MKDIR, SSH_FXP_NAME, SSH_FXP_OPEN, SSH_FXP_OPENDIR,
    SSH_FXP_READ, SSH_FXP_READDIR, SSH_FXP_REALPATH, SSH_FXP_REMOVE, SSH_FXP_RENAME, SSH_FXP_RMDIR,
    SSH_FXP_SETSTAT, SSH_FXP_STAT, SSH_FXP_STATUS, SSH_FXP_VERSION, SSH_FXP_WRITE, read_packet,
    write_packet,
};
use pawsh_ssh::{
    ConflictDecision, ConflictTargetInfo, CopyIdOutcome, CredentialKey, InMemoryCredentialStore,
    KeyAlgorithmSpec, KnownHostsStore, MockFido2Provider, ProfileJumpHostResolver, ProxyConfig,
    ProxyKind, ReconnectNoticeState, ReconnectPolicy, RemoteDirListOptions,
    RemoteEditUploadOutcome, RemoteFileEditSession, RemoteHistoryOptions, RemoteSearchOptions,
    RemoteSearchPattern, RemoteShellKind, RemoteTelemetryHandle, RemoteTelemetryStatus, ScpClient,
    SecurityKeyHandle, SftpBinding, SftpClient, SftpError, SshAuthMethod, SshClient,
    SshConnectOptions, SshKeyManager, SshPluginEvent, SshProfile, SshSessionRegistry, SshTransport,
    SystemLifecycleMonitor, TransferCancelToken, TransferConflictPolicy, TunnelConfig,
    TunnelManager, TunnelSpec, certificate_path_for, collect_once, list_remote_dir_entries,
    load_remote_shell_history, resolve_remote_conflict,
};
use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use ssh_key::{Algorithm, PrivateKey, PublicKey};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after UNIX_EPOCH")
        .as_nanos();
    let d = std::env::temp_dir().join(format!(
        "pawsh-ssh-int-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&d).expect("create temp test dir");
    d
}

/// Full-featured in-process mock `russh` SSH server supporting:
/// - Password & public-key (including `sk-ssh-ed25519@openssh.com`) auth
/// - Interactive PTY + echo shell (with optional forced drop on connection #1 for reconnect tests)
/// - `direct-tcpip` forwarding (for multi-hop `ProxyJump`, `-L`, and `-D`)
/// - `tcpip_forward` + `channel_open_forwarded_tcpip` (for `-R` remote port forwarding)
/// - `sftp` subsystem backed by a real local root directory
/// - `exec` commands (`pwd`, `PAWSH_TELEM_V1` telemetry, simulated missing `scp`)
#[derive(Clone)]
struct FullMockServer {
    password: Option<String>,
    allowed_pubkey: Option<PublicKey>,
    allowed_user_ca: Option<PublicKey>,
    sftp_root: Option<PathBuf>,
    allow_telemetry: bool,
    scp_missing: bool,
    mock_shell_cwd: Arc<Mutex<Option<String>>>,
    drop_first_shell_after_ms: Option<u64>,
    shell_count: Arc<AtomicU32>,
    connection_count: Arc<AtomicU32>,
    observed_env: Arc<Mutex<Vec<(String, String)>>>,
    observed_x11: Arc<Mutex<Vec<(String, String, u32)>>>,
}

impl FullMockServer {
    fn password(pw: &str) -> Self {
        Self {
            password: Some(pw.to_string()),
            allowed_pubkey: None,
            allowed_user_ca: None,
            sftp_root: None,
            allow_telemetry: true,
            scp_missing: false,
            mock_shell_cwd: Arc::new(Mutex::new(None)),
            drop_first_shell_after_ms: None,
            shell_count: Arc::new(AtomicU32::new(0)),
            connection_count: Arc::new(AtomicU32::new(0)),
            observed_env: Arc::new(Mutex::new(Vec::new())),
            observed_x11: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

struct FullMockConn {
    cfg: FullMockServer,
    channels: HashMap<ChannelId, Channel<ServerMsg>>,
    shell_channels: HashSet<ChannelId>,
    remote_forward_tasks: HashMap<(String, u32), tokio::task::JoinHandle<()>>,
}

impl server::Server for FullMockServer {
    type Handler = FullMockConn;

    fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
        self.connection_count.fetch_add(1, Ordering::Relaxed);
        FullMockConn {
            cfg: self.clone(),
            channels: HashMap::new(),
            shell_channels: HashSet::new(),
            remote_forward_tasks: HashMap::new(),
        }
    }
}

impl Drop for FullMockConn {
    fn drop(&mut self) {
        for (_, task) in self.remote_forward_tasks.drain() {
            task.abort();
        }
    }
}

impl server::Handler for FullMockConn {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == "tester" && self.cfg.password.as_deref() == Some(password) {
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

    async fn auth_openssh_certificate(
        &mut self,
        user: &str,
        certificate: &ssh_key::Certificate,
    ) -> Result<Auth, Self::Error> {
        if user == "tester"
            && let Some(ref ca) = self.cfg.allowed_user_ca
            && certificate.signature_key() == ca.key_data()
            && certificate.valid_principals().iter().any(|p| p == user)
        {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::Reject {
                proceed_with_methods: None,
                partial_success: false,
            })
        }
    }

    async fn env_request(
        &mut self,
        channel: ChannelId,
        variable_name: &str,
        variable_value: &str,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.cfg
            .observed_env
            .lock()
            .push((variable_name.to_string(), variable_value.to_string()));
        session.channel_success(channel)?;
        Ok(())
    }

    async fn x11_request(
        &mut self,
        channel: ChannelId,
        _single_connection: bool,
        x11_auth_protocol: &str,
        x11_auth_cookie: &str,
        x11_screen_number: u32,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.cfg.observed_x11.lock().push((
            x11_auth_protocol.to_string(),
            x11_auth_cookie.to_string(),
            x11_screen_number,
        ));
        session.channel_success(channel)?;
        Ok(())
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

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<ServerMsg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        let addr = format!("{host_to_connect}:{port_to_connect}");
        match TcpStream::connect(&addr).await {
            Ok(mut upstream) => {
                reply.accept().await;
                let mut ssh_stream = channel.into_stream();
                tokio::spawn(async move {
                    let _ = tokio::io::copy_bidirectional(&mut ssh_stream, &mut upstream).await;
                });
            }
            Err(_) => {
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        session: &mut ServerSession,
    ) -> Result<bool, Self::Error> {
        let bind_host = if address.is_empty() || address == "*" {
            "127.0.0.1"
        } else {
            address
        };
        let Ok(bind_port) = u16::try_from(*port) else {
            return Ok(false);
        };
        let Ok(listener) = TcpListener::bind((bind_host, bind_port)).await else {
            return Ok(false);
        };
        let actual_port = listener
            .local_addr()
            .expect("bound listener has local_addr")
            .port();
        *port = u32::from(actual_port);

        let handle = session.handle();
        let connected_addr = address.to_string();
        let task = tokio::spawn(async move {
            while let Ok((mut inbound, peer)) = listener.accept().await {
                let handle = handle.clone();
                let addr = connected_addr.clone();
                tokio::spawn(async move {
                    if let Ok(ch) = handle
                        .channel_open_forwarded_tcpip(
                            addr,
                            u32::from(actual_port),
                            peer.ip().to_string(),
                            u32::from(peer.port()),
                        )
                        .await
                    {
                        let mut ssh_stream = ch.into_stream();
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut ssh_stream).await;
                    }
                });
            }
        });

        self.remote_forward_tasks
            .insert((address.to_string(), *port), task);
        Ok(true)
    }

    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _session: &mut ServerSession,
    ) -> Result<bool, Self::Error> {
        if let Some(task) = self
            .remote_forward_tasks
            .remove(&(address.to_string(), port))
        {
            task.abort();
        }
        Ok(true)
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
        self.shell_channels.insert(channel);
        session.channel_success(channel)?;
        let n = self.cfg.shell_count.fetch_add(1, Ordering::Relaxed) + 1;
        session.data(channel, format!("SHELL#{n}\r\n").into_bytes())?;

        if n == 1
            && let Some(delay_ms) = self.cfg.drop_first_shell_after_ms
        {
            let handle = session.handle();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                // Simulate abrupt connection drop (close channel WITHOUT ExitStatus).
                let _ = handle.close(channel).await;
            });
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if self.shell_channels.contains(&channel) {
            let mut resp = b"ECHO:".to_vec();
            resp.extend_from_slice(data);
            session.data(channel, resp)?;
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        if name == "sftp"
            && let Some(root) = self.cfg.sftp_root.clone()
            && let Some(ch) = self.channels.remove(&channel)
        {
            session.channel_success(channel)?;
            let stream = ch.into_stream();
            tokio::spawn(async move {
                run_mock_sftp_server(stream, root).await;
            });
            return Ok(());
        }
        session.channel_failure(channel)?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        let cmd = String::from_utf8_lossy(data).into_owned();
        if cmd.contains(pawsh_ssh::REMOTE_SHELL_CWD_MARKER) {
            session.channel_success(channel)?;
            let mock_cwd = self.cfg.mock_shell_cwd.lock().clone();
            if let Some(cwd) = mock_cwd {
                let payload = format!(
                    "login banner\n{}{cwd}\n",
                    pawsh_ssh::REMOTE_SHELL_CWD_MARKER
                );
                session.data(channel, payload.into_bytes())?;
            }
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }

        if cmd == "pwd" {
            session.channel_success(channel)?;
            session.data(channel, b"/srv/app\n".as_slice())?;
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }

        if cmd.starts_with("echo ") {
            let body = cmd.trim_start_matches("echo ").to_string();
            session.channel_success(channel)?;
            session.data(channel, format!("{body}\n").into_bytes())?;
            session.exit_status_request(channel, 0)?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }

        if cmd.starts_with("scp ") && self.cfg.scp_missing {
            session.channel_success(channel)?;
            session.data(channel, b"\x01sh: scp: command not found\n".as_slice())?;
            session.exit_status_request(channel, 127)?;
            session.eof(channel)?;
            session.close(channel)?;
            return Ok(());
        }

        if cmd.contains("PAWSH_TELEM_V1") {
            if !self.cfg.allow_telemetry {
                session.channel_failure(channel)?;
                return Ok(());
            }
            session.channel_success(channel)?;
            let oneshot = cmd.contains("exit 0");
            let handle = session.handle();
            tokio::spawn(async move {
                let info = b"PAWSH_TELEM_V1|INFO|Linux|mock-prod|6.8.0|x86_64|4\n";
                let s1 = b"PAWSH_TELEM_V1|STAT|1700000000000|1000|4000|-|2097152|8388608|0|0|0.25|0.20|0.15|7200|1000000|5000000|10000|5000\n";
                let s2 = b"PAWSH_TELEM_V1|STAT|1700000001000|1250|5000|-|2097152|8388608|0|0|0.30|0.22|0.16|7201|1000000|5000000|110000|55000\n";
                let _ = handle.data(channel, info.as_slice()).await;
                let _ = handle.data(channel, s1.as_slice()).await;
                if oneshot {
                    let _ = handle.exit_status_request(channel, 0).await;
                    let _ = handle.eof(channel).await;
                    let _ = handle.close(channel).await;
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
                let _ = handle.data(channel, s2.as_slice()).await;
                // Keep streaming until client closes channel.
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
            return Ok(());
        }

        session.channel_failure(channel)?;
        Ok(())
    }
}

async fn spawn_server(
    server_key: PrivateKey,
    mock: FullMockServer,
) -> (u16, tokio::task::JoinHandle<()>) {
    spawn_server_with_certs(server_key, Vec::new(), mock).await
}

async fn spawn_server_with_certs(
    server_key: PrivateKey,
    certificates: Vec<ssh_key::Certificate>,
    mock: FullMockServer,
) -> (u16, tokio::task::JoinHandle<()>) {
    let mut methods = MethodSet::empty();
    if mock.password.is_some() {
        methods.push(MethodKind::Password);
    }
    if mock.allowed_pubkey.is_some() || mock.allowed_user_ca.is_some() {
        methods.push(MethodKind::PublicKey);
    }
    let mut cfg = server::Config::default();
    cfg.keys = vec![server_key];
    cfg.certificates = certificates;
    cfg.methods = methods;
    cfg.auth_rejection_time = Duration::from_millis(5);
    let config = Arc::new(cfg);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock SSH TcpListener");
    let port = listener
        .local_addr()
        .expect("mock SSH listener has local_addr")
        .port();
    let handle = tokio::spawn(async move {
        let mut srv = mock;
        let _ = srv.run_on_socket(config, &listener).await;
    });
    (port, handle)
}

/// Minimal in-process SFTP v3 server backed by `root` for end-to-end SFTP client tests.
async fn run_mock_sftp_server<S>(mut stream: S, root: PathBuf)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    enum HandleKind {
        File(PathBuf),
        Dir {
            entries: Vec<(String, PathBuf)>,
            sent: bool,
        },
    }
    let init = match read_packet(&mut stream).await {
        Ok(p) if p.packet_type == SSH_FXP_INIT => p,
        _ => return,
    };
    let _ = init;

    let mut ver = PacketWriter::new(SSH_FXP_VERSION);
    ver.write_u32(3);
    ver.write_str(EXT_POSIX_RENAME);
    ver.write_str("1");
    if write_packet(&mut stream, &ver.finish()).await.is_err() {
        return;
    }

    let mut handles: HashMap<Vec<u8>, HandleKind> = HashMap::new();
    let mut next_h = 1u32;

    let resolve = |p: &str| -> PathBuf {
        let trimmed = p.trim_start_matches('/');
        if trimmed.is_empty() || trimmed == "." {
            root.clone()
        } else {
            root.join(trimmed)
        }
    };

    let make_attrs = |meta: &fs::Metadata| -> FileAttributes {
        let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
        FileAttributes {
            size: Some(meta.len()),
            uid: Some(1000),
            gid: Some(1000),
            permissions: Some(mode),
            atime: Some(1_700_000_000),
            mtime: Some(1_700_000_000),
        }
    };

    while let Ok(pkt) = read_packet(&mut stream).await {
        let mut r = PacketReader::new(&pkt.payload);
        let Ok(req_id) = r.read_u32() else { break };

        let reply = match pkt.packet_type {
            SSH_FXP_REALPATH => {
                let p = r.read_str().unwrap_or_default();
                let norm = if p == "." || p.is_empty() {
                    "/".to_string()
                } else if p.starts_with('/') {
                    p
                } else {
                    format!("/{p}")
                };
                let mut w = PacketWriter::new(SSH_FXP_NAME);
                w.write_u32(req_id);
                w.write_u32(1);
                w.write_str(&norm);
                w.write_str(&norm);
                w.write_attrs(&FileAttributes::default());
                w.finish()
            }
            SSH_FXP_STAT | SSH_FXP_LSTAT => {
                let p = r.read_str().unwrap_or_default();
                let path = resolve(&p);
                match fs::metadata(&path) {
                    Ok(meta) => {
                        let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                        w.write_u32(req_id);
                        w.write_attrs(&make_attrs(&meta));
                        w.finish()
                    }
                    Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                }
            }
            SSH_FXP_MKDIR => {
                let p = r.read_str().unwrap_or_default();
                let _ = r.read_attrs();
                match fs::create_dir_all(resolve(&p)) {
                    Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                }
            }
            SSH_FXP_OPENDIR => {
                let p = r.read_str().unwrap_or_default();
                let dir_path = resolve(&p);
                match fs::read_dir(&dir_path) {
                    Ok(rd) => {
                        let entries: Vec<_> = rd
                            .filter_map(Result::ok)
                            .map(|de| (de.file_name().to_string_lossy().into_owned(), de.path()))
                            .collect();
                        let h = next_h.to_be_bytes().to_vec();
                        next_h += 1;
                        handles.insert(
                            h.clone(),
                            HandleKind::Dir {
                                entries,
                                sent: false,
                            },
                        );
                        let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                        w.write_u32(req_id);
                        w.write_bytes(&h);
                        w.finish()
                    }
                    Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                }
            }
            SSH_FXP_READDIR => {
                let h = r.read_bytes().unwrap_or_default();
                match handles.get_mut(&h) {
                    Some(HandleKind::Dir { entries, sent }) if !*sent => {
                        *sent = true;
                        let mut w = PacketWriter::new(SSH_FXP_NAME);
                        w.write_u32(req_id);
                        w.write_u32(u32::try_from(entries.len()).unwrap_or(u32::MAX));
                        for (name, path) in entries.iter() {
                            let meta = fs::metadata(path).ok();
                            let attrs = meta.as_ref().map_or_default(&make_attrs);
                            w.write_str(name);
                            w.write_str(name);
                            w.write_attrs(&attrs);
                        }
                        w.finish()
                    }
                    Some(HandleKind::Dir { .. }) => status_pkt(req_id, SSH_FX_EOF, "eof"),
                    _ => status_pkt(req_id, 4, "bad handle"),
                }
            }
            SSH_FXP_OPEN => {
                let p = r.read_str().unwrap_or_default();
                let pflags = r.read_u32().unwrap_or(0);
                let _ = r.read_attrs();
                let path = resolve(&p);
                let ok = if (pflags & 0x08) != 0 {
                    if let Some(parent) = path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    fs::OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate((pflags & 0x10) != 0)
                        .open(&path)
                        .is_ok()
                } else {
                    path.exists()
                };
                if ok {
                    let h = next_h.to_be_bytes().to_vec();
                    next_h += 1;
                    handles.insert(h.clone(), HandleKind::File(path));
                    let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                    w.write_u32(req_id);
                    w.write_bytes(&h);
                    w.finish()
                } else {
                    status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such file")
                }
            }
            SSH_FXP_WRITE => {
                let h = r.read_bytes().unwrap_or_default();
                let offset = r.read_u64().unwrap_or(0);
                let data = r.read_bytes().unwrap_or_default();
                if let Some(HandleKind::File(path)) = handles.get(&h) {
                    use std::io::{Seek, SeekFrom, Write};
                    let res = fs::OpenOptions::new()
                        .write(true)
                        .open(path)
                        .and_then(|mut f| {
                            f.seek(SeekFrom::Start(offset))?;
                            f.write_all(&data)
                        });
                    match res {
                        Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                    }
                } else {
                    status_pkt(req_id, 4, "bad handle")
                }
            }
            SSH_FXP_READ => {
                let h = r.read_bytes().unwrap_or_default();
                let offset = r.read_u64().unwrap_or(0);
                let len = r.read_u32().unwrap_or(0) as usize;
                if let Some(HandleKind::File(path)) = handles.get(&h) {
                    use std::io::{Read, Seek, SeekFrom};
                    match fs::File::open(path).and_then(|mut f| {
                        f.seek(SeekFrom::Start(offset))?;
                        let mut buf = vec![0u8; len];
                        let n = f.read(&mut buf)?;
                        buf.truncate(n);
                        Ok(buf)
                    }) {
                        Ok(buf) if buf.is_empty() => status_pkt(req_id, SSH_FX_EOF, "eof"),
                        Ok(buf) => {
                            let mut w = PacketWriter::with_capacity(SSH_FXP_DATA, buf.len() + 8);
                            w.write_u32(req_id);
                            w.write_bytes(&buf);
                            w.finish()
                        }
                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                    }
                } else {
                    status_pkt(req_id, 4, "bad handle")
                }
            }
            SSH_FXP_CLOSE => {
                let h = r.read_bytes().unwrap_or_default();
                handles.remove(&h);
                status_pkt(req_id, SSH_FX_OK, "ok")
            }
            SSH_FXP_RENAME => {
                let old = r.read_str().unwrap_or_default();
                let new = r.read_str().unwrap_or_default();
                match fs::rename(resolve(&old), resolve(&new)) {
                    Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                }
            }
            SSH_FXP_EXTENDED => {
                let ext = r.read_str().unwrap_or_default();
                if ext == EXT_POSIX_RENAME {
                    let old = r.read_str().unwrap_or_default();
                    let new = r.read_str().unwrap_or_default();
                    let old_p = resolve(&old);
                    let new_p = resolve(&new);
                    #[cfg(windows)]
                    if new_p.exists() {
                        let _ = fs::remove_file(&new_p);
                    }
                    match fs::rename(&old_p, &new_p) {
                        Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                    }
                } else {
                    status_pkt(req_id, 8, "unsupported")
                }
            }
            SSH_FXP_REMOVE => {
                let p = r.read_str().unwrap_or_default();
                match fs::remove_file(resolve(&p)) {
                    Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                    Err(e) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                }
            }
            SSH_FXP_RMDIR => {
                let p = r.read_str().unwrap_or_default();
                match fs::remove_dir(resolve(&p)) {
                    Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                }
            }
            SSH_FXP_SETSTAT => {
                let _p = r.read_str().unwrap_or_default();
                let _ = r.read_attrs();
                status_pkt(req_id, SSH_FX_OK, "ok")
            }
            _ => status_pkt(req_id, 8, "unsupported"),
        };

        if write_packet(&mut stream, &reply).await.is_err() {
            break;
        }
    }
}

fn status_pkt(req_id: u32, code: u32, msg: &str) -> Vec<u8> {
    let mut w = PacketWriter::new(SSH_FXP_STATUS);
    w.write_u32(req_id);
    w.write_u32(code);
    w.write_str(msg);
    w.write_str("en");
    w.finish()
}

fn build_trusted_store(dir: &Path, entries: &[(u16, &PublicKey)]) -> KnownHostsStore {
    let kh = KnownHostsStore::at_path(dir.join("known_hosts"));
    for (port, pubkey) in entries {
        kh.trust_and_append("127.0.0.1", *port, pubkey)
            .expect("trust mock SSH host key");
    }
    kh
}

fn store_with_passwords(entries: &[(u16, &str, &str)]) -> Arc<InMemoryCredentialStore> {
    let store = Arc::new(InMemoryCredentialStore::new());
    for (port, user, pw) in entries {
        let key = CredentialKey::password("127.0.0.1", *port, user);
        store.insert_sync(&key, *pw);
    }
    store
}

#[cfg(test)]
mod tests {
    use super::*;

    // ============================================================================
    // 1. Multi-hop ProxyJump (2 hops -> target)
    // ============================================================================

    #[tokio::test]
    async fn multi_hop_proxy_jump_connects_executes_and_disconnects_lifo() {
        let dir = temp_dir("proxyjump");
        let k1 = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let k2 = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let k3 = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let m1 = FullMockServer::password("pw1");
        let m2 = FullMockServer::password("pw2");
        let m3 = FullMockServer::password("pw3");
        let c1 = Arc::clone(&m1.connection_count);
        let c2 = Arc::clone(&m2.connection_count);
        let c3 = Arc::clone(&m3.connection_count);

        let (p1, h1) = spawn_server(k1.clone(), m1).await;
        let (p2, h2) = spawn_server(k2.clone(), m2).await;
        let (p3, h3) = spawn_server(k3.clone(), m3).await;

        let kh = build_trusted_store(
            &dir,
            &[
                (p1, k1.public_key()),
                (p2, k2.public_key()),
                (p3, k3.public_key()),
            ],
        );
        let cred_store = store_with_passwords(&[
            (p1, "tester", "pw1"),
            (p2, "tester", "pw2"),
            (p3, "tester", "pw3"),
        ]);

        let mut hop1 = SshProfile::new("bastion1", "127.0.0.1", "tester");
        hop1.port = p1;
        hop1.auth = SshAuthMethod::Password;
        let mut hop2 = SshProfile::new("bastion2", "127.0.0.1", "tester");
        hop2.port = p2;
        hop2.auth = SshAuthMethod::Password;

        let mut target = SshProfile::new("target", "127.0.0.1", "tester");
        target.port = p3;
        target.auth = SshAuthMethod::Password;
        target.jump_host = Some("bastion1,bastion2".to_string());

        let opts = SshConnectOptions {
            known_hosts: kh,
            credential_store: cred_store,
            jump_resolver: Arc::new(ProfileJumpHostResolver::new(vec![hop1, hop2])),
            ..Default::default()
        };

        let live = SshClient::connect(target, opts).await.unwrap();
        assert!(live.is_connected());
        assert_eq!(c1.load(Ordering::Relaxed), 1, "hop1 must be traversed");
        assert_eq!(c2.load(Ordering::Relaxed), 1, "hop2 must be traversed");
        assert_eq!(c3.load(Ordering::Relaxed), 1, "target must be reached");

        let out = live
            .exec_oneshot("echo multihop-ok", Duration::from_secs(3))
            .await
            .unwrap();
        assert_eq!(out.stdout_lossy().trim(), "multihop-ok");

        live.disconnect().await;
        h1.abort();
        h2.abort();
        h3.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // 2. HTTP CONNECT + SOCKS5 Proxy Routing (with credential vault password)
    // ============================================================================

    #[tokio::test]
    async fn http_connect_and_socks5_proxy_route_real_ssh_sessions() {
        let dir = temp_dir("proxies");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let (ssh_port, ssh_handle) =
            spawn_server(srv_key.clone(), FullMockServer::password("ssh-pw")).await;

        // A) Minimal loopback HTTP CONNECT proxy checking Basic auth `proxyuser:proxypass`.
        let http_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_port = http_listener.local_addr().unwrap().port();
        let http_saw_auth = Arc::new(AtomicBool::new(false));
        let http_saw_auth_srv = Arc::clone(&http_saw_auth);
        let http_task = tokio::spawn(async move {
            let (mut client, _) = http_listener.accept().await.unwrap();
            let mut req_buf = vec![0u8; 4096];
            let mut filled = 0usize;
            loop {
                let n = client.read(&mut req_buf[filled..]).await.unwrap();
                if n == 0 {
                    return;
                }
                filled += n;
                if req_buf[..filled].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&req_buf[..filled]);
            // Basic base64("proxyuser:proxypass") == "cHJveHl1c2VyOnByb3h5cGFzcw=="
            if text.contains("Proxy-Authorization: Basic cHJveHl1c2VyOnByb3h5cGFzcw==") {
                http_saw_auth_srv.store(true, Ordering::Release);
            }
            let target_addr = text
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let mut upstream = TcpStream::connect(target_addr).await.unwrap();
            client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        });

        // B) Minimal loopback SOCKS5 proxy checking RFC 1929 user/pass `s5user:s5pass`.
        let s5_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s5_port = s5_listener.local_addr().unwrap().port();
        let s5_task = tokio::spawn(async move {
            let (mut client, _) = s5_listener.accept().await.unwrap();
            let mut h = [0u8; 2];
            client.read_exact(&mut h).await.unwrap();
            let mut methods = vec![0u8; h[1] as usize];
            client.read_exact(&mut methods).await.unwrap();
            assert!(methods.contains(&0x02));
            client.write_all(&[0x05, 0x02]).await.unwrap();

            let mut auth_v = [0u8; 2];
            client.read_exact(&mut auth_v).await.unwrap();
            let mut u = vec![0u8; auth_v[1] as usize];
            client.read_exact(&mut u).await.unwrap();
            let mut plen = [0u8; 1];
            client.read_exact(&mut plen).await.unwrap();
            let mut p = vec![0u8; plen[0] as usize];
            client.read_exact(&mut p).await.unwrap();
            assert_eq!(u, b"s5user");
            assert_eq!(p, b"s5pass");
            client.write_all(&[0x01, 0x00]).await.unwrap();

            let mut req = [0u8; 4];
            client.read_exact(&mut req).await.unwrap();
            assert_eq!(req[1], 0x01); // CONNECT
            let host = match req[3] {
                0x01 => {
                    let mut ip = [0u8; 4];
                    client.read_exact(&mut ip).await.unwrap();
                    std::net::Ipv4Addr::from(ip).to_string()
                }
                0x03 => {
                    let mut dlen = [0u8; 1];
                    client.read_exact(&mut dlen).await.unwrap();
                    let mut dom = vec![0u8; dlen[0] as usize];
                    client.read_exact(&mut dom).await.unwrap();
                    String::from_utf8(dom).unwrap()
                }
                other => panic!("unexpected atyp {other}"),
            };
            let mut port_b = [0u8; 2];
            client.read_exact(&mut port_b).await.unwrap();
            let port = u16::from_be_bytes(port_b);

            let mut upstream = TcpStream::connect((host.as_str(), port)).await.unwrap();
            client
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        });

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "ssh-pw")]);
        cred_store.insert_sync(
            &CredentialKey::proxy_password("127.0.0.1", http_port, "proxyuser"),
            "proxypass",
        );
        cred_store.insert_sync(
            &CredentialKey::proxy_password("127.0.0.1", s5_port, "s5user"),
            "s5pass",
        );

        // Connect through HTTP CONNECT proxy.
        let mut p_http = SshProfile::new("via-http", "127.0.0.1", "tester");
        p_http.port = ssh_port;
        p_http.auth = SshAuthMethod::Password;
        p_http.proxy = Some(ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: http_port,
            username: Some("proxyuser".into()),
            auth_required: true,
        });
        let live_http = SshClient::connect(
            p_http,
            SshConnectOptions {
                known_hosts: kh.clone(),
                credential_store: Arc::clone(&cred_store) as Arc<dyn pawsh_ssh::CredentialStore>,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(http_saw_auth.load(Ordering::Acquire));
        assert_eq!(
            live_http
                .exec_oneshot("echo http-ok", Duration::from_secs(3))
                .await
                .unwrap()
                .stdout_lossy()
                .trim(),
            "http-ok"
        );
        live_http.disconnect().await;

        // Connect through SOCKS5 proxy.
        let mut p_s5 = SshProfile::new("via-s5", "127.0.0.1", "tester");
        p_s5.port = ssh_port;
        p_s5.auth = SshAuthMethod::Password;
        p_s5.proxy = Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: s5_port,
            username: Some("s5user".into()),
            auth_required: true,
        });
        let live_s5 = SshClient::connect(
            p_s5,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            live_s5
                .exec_oneshot("echo socks5-ok", Duration::from_secs(3))
                .await
                .unwrap()
                .stdout_lossy()
                .trim(),
            "socks5-ok"
        );
        live_s5.disconnect().await;

        http_task.abort();
        s5_task.abort();
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // 3. YubiKey / FIDO2 HardwareKey Authentication + Touch Events
    // ============================================================================

    #[tokio::test]
    async fn fido2_hardware_key_authenticates_end_to_end_and_emits_touch_events() {
        let dir = temp_dir("fido2");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        // Create a mock FIDO2 ed25519_sk key handle and OpenSSH sk key file.
        let (mock_provider, sk_handle, key_file_pem) =
            MockFido2Provider::with_generated_ed25519("ssh:");
        let sk_key_path = dir.join("id_ed25519_sk");
        fs::write(&sk_key_path, key_file_pem).unwrap();

        // Verify we can also parse our saved OpenSSH sk key file cleanly.
        let loaded = SecurityKeyHandle::load_from_file(&sk_key_path, None).unwrap();
        assert_eq!(
            loaded.public_key.key_data(),
            sk_handle.public_key.key_data()
        );

        let mut mock_srv = FullMockServer::password("unused");
        mock_srv.password = None;
        mock_srv.allowed_pubkey = Some(sk_handle.public_key.clone());
        let (port, srv_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(port, srv_key.public_key())]);
        let mut profile = SshProfile::new("yubikey-host", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::HardwareKey {
            key_path: Some(sk_key_path),
            resident: false,
        };

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()))
            .with_fido2_provider(Arc::new(mock_provider))
            .with_reconnect_policy(ReconnectPolicy::disabled());

        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let mut saw_touch_required = false;
        let mut saw_touch_cleared = false;
        let mut saw_connected = false;

        while let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), streams.control_rx.recv()).await
        {
            match ev {
                SessionControlEvent::PluginEvent(pe) => {
                    match SshPluginEvent::from_plugin_event(&pe) {
                        Some(SshPluginEvent::HardwareKeyTouchRequired { key_type, .. }) => {
                            assert_eq!(key_type, "sk-ssh-ed25519@openssh.com");
                            saw_touch_required = true;
                        }
                        Some(SshPluginEvent::HardwareKeyTouchCleared { .. }) => {
                            saw_touch_cleared = true;
                        }
                        _ => {}
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                    saw_connected = true;
                    break;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("FIDO2 auth failed: {error}");
                }
                _ => {}
            }
        }

        assert!(saw_touch_required, "must emit HardwareKeyTouchRequired");
        assert!(saw_touch_cleared, "must emit HardwareKeyTouchCleared");
        assert!(
            saw_connected,
            "FIDO2 hardware key must authenticate cleanly"
        );

        transport.close().await.unwrap();
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // 4. Seamless Silent Reconnect preserving SessionId, TransportStreams & epoch bump
    // ============================================================================

    #[tokio::test]
    async fn seamless_reconnect_recovers_in_place_silently_and_bumps_session_epoch() {
        let dir = temp_dir("reconnect");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let mut mock_srv = FullMockServer::password("reconn-pw");
        mock_srv.drop_first_shell_after_ms = Some(150);
        let (port, srv_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(port, "tester", "reconn-pw")]);
        let registry = Arc::new(SshSessionRegistry::new());
        let monitor = SystemLifecycleMonitor::new_for_test();
        let sid = SessionId::new();

        let mut profile = SshProfile::new("reconn-host", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let mut transport = SshTransport::with_known_hosts(sid, profile, kh)
            .with_credential_store(cred_store)
            .with_session_registry(Arc::clone(&registry))
            .with_lifecycle_monitor(monitor)
            .with_reconnect_policy(ReconnectPolicy {
                enabled: true,
                max_attempts: 5,
                initial_backoff_ms: 50,
                max_backoff_ms: 200,
                probe_timeout_ms: 1_000,
                reconnect_on_wake: true,
                reconnect_on_network_change: true,
            });

        let mut streams = transport.start(TerminalSize::new(90, 28)).await.unwrap();

        let mut saw_first_connected = false;
        let mut saw_reconnecting = false;
        let mut saw_reconnecting_update = false;
        let mut saw_reconnected_update = false;
        let mut saw_reconnected_notice = false;
        let mut saw_core_notice = false;
        let mut saw_second_connected = false;
        let mut output_all = Vec::new();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while !(saw_second_connected && output_all.windows(7).any(|w| w == b"SHELL#2")) {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for silent reconnect (first={saw_first_connected}, reconn={saw_reconnecting}, notice={saw_reconnected_notice}, second={saw_second_connected})"
            );
            tokio::select! {
                ctrl = tokio::time::timeout(rem, streams.control_rx.recv()) => {
                    let Some(ev) = ctrl.expect("ctrl timeout") else { break };
                    match ev {
                        SessionControlEvent::StateChanged(ConnectionState::Connected) => {
                            if saw_first_connected {
                                saw_second_connected = true;
                            } else {
                                saw_first_connected = true;
                                assert_eq!(registry.get(sid).unwrap().epoch(), 1);
                            }
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Reconnecting { attempt }) => {
                            assert!(attempt >= 1);
                            saw_reconnecting = true;
                        }
                        SessionControlEvent::Notice(_) => {
                            saw_core_notice = true;
                        }
                        SessionControlEvent::PluginEvent(pe) => {
                            if let Some(upd) = SessionReconnectUpdate::from_plugin_event(&pe) {
                                match upd {
                                    SessionReconnectUpdate::Reconnecting {
                                        attempt,
                                        max_attempts,
                                        can_cancel,
                                        ..
                                    } => {
                                        assert!(attempt >= 1);
                                        assert_eq!(max_attempts, Some(5));
                                        assert!(can_cancel);
                                        saw_reconnecting_update = true;
                                    }
                                    SessionReconnectUpdate::Reconnected { attempts, .. } => {
                                        assert!(attempts >= 1);
                                        saw_reconnected_update = true;
                                    }
                                    _ => {}
                                }
                            }
                            if let Some(SshPluginEvent::ReconnectNotice(n)) = SshPluginEvent::from_plugin_event(&pe)
                                && matches!(n.state, ReconnectNoticeState::Reconnected { .. })
                            {
                                saw_reconnected_notice = true;
                            }
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                            panic!("unexpected failure: {error}");
                        }
                        _ => {}
                    }
                }
                out = streams.output_rx.recv() => {
                    if let Some(bytes) = out {
                        output_all.extend_from_slice(&bytes);
                    }
                }
            }
        }

        assert!(
            saw_first_connected
                && saw_reconnecting
                && saw_reconnecting_update
                && saw_reconnected_update
                && saw_reconnected_notice
                && saw_core_notice
        );
        assert_eq!(transport.live_session().unwrap().epoch(), 2);
        assert_eq!(registry.get(sid).unwrap().epoch(), 2);

        // Trigger CONTROL_SYSTEM_WAKE on a healthy connection — liveness ping succeeds without drop.
        transport
            .send_control(TransportControl::new(CONTROL_SYSTEM_WAKE, ()))
            .unwrap();

        // Write on the SAME TransportStreams after silent reconnect.
        transport.write(b"after-reconn").await.unwrap();
        let mut saw_echo = false;
        while let Ok(Some(chunk)) =
            tokio::time::timeout(Duration::from_secs(3), streams.output_rx.recv()).await
        {
            output_all.extend_from_slice(&chunk);
            if output_all.windows(17).any(|w| w == b"ECHO:after-reconn") {
                saw_echo = true;
                break;
            }
        }
        assert!(saw_echo);

        transport.close().await.unwrap();
        assert!(
            registry.get(sid).is_none(),
            "registry must unregister on close"
        );
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn reconnect_cancel_control_aborts_backoff_and_emits_cancelled_disconnected() {
        let dir = temp_dir("reconnect-cancel");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let mut mock_srv = FullMockServer::password("reconn-pw");
        mock_srv.drop_first_shell_after_ms = Some(120);
        let (port, srv_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(port, "tester", "reconn-pw")]);
        let sid = SessionId::new();

        let mut profile = SshProfile::new("cancel-host", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let mut transport = SshTransport::with_known_hosts(sid, profile, kh)
            .with_credential_store(cred_store)
            .with_reconnect_policy(ReconnectPolicy {
                enabled: true,
                max_attempts: 5,
                initial_backoff_ms: 10_000,
                max_backoff_ms: 10_000,
                probe_timeout_ms: 500,
                reconnect_on_wake: false,
                reconnect_on_network_change: false,
            });

        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        // Wait for initial Connected, then stop the server so reconnect attempt 1 fails and
        // attempt 2 enters the 10s backoff window.
        let mut connected = false;
        let mut sent_cancel = false;
        let mut saw_cancelled_update = false;
        let mut saw_disconnected = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while !saw_disconnected {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for cancel reconnect (connected={connected}, sent_cancel={sent_cancel}, cancelled_upd={saw_cancelled_update})"
            );
            let Some(ev) = tokio::time::timeout(rem, streams.control_rx.recv())
                .await
                .expect("ctrl timeout")
            else {
                break;
            };
            match ev {
                SessionControlEvent::StateChanged(ConnectionState::Connected) if !connected => {
                    connected = true;
                    srv_handle.abort();
                }
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(upd) = SessionReconnectUpdate::from_plugin_event(&pe) {
                        match upd {
                            SessionReconnectUpdate::Reconnecting {
                                attempt,
                                next_retry_ms,
                                can_cancel,
                                ..
                            } if attempt >= 2 && next_retry_ms > 0 && !sent_cancel => {
                                assert!(can_cancel);
                                transport
                                    .send_control(TransportControl::new(
                                        CONTROL_CANCEL_RECONNECT,
                                        (),
                                    ))
                                    .unwrap();
                                sent_cancel = true;
                            }
                            SessionReconnectUpdate::Cancelled => {
                                saw_cancelled_update = true;
                            }
                            _ => {}
                        }
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Disconnected { .. }) => {
                    saw_disconnected = true;
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    panic!("cancelled reconnect must emit Disconnected, not Failed({error})");
                }
                _ => {}
            }
        }

        assert!(connected && sent_cancel && saw_cancelled_update && saw_disconnected);
        transport.close().await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn reconnect_exhausted_emits_failed_update_and_failed_state() {
        let dir = temp_dir("reconnect-exhausted");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let mut mock_srv = FullMockServer::password("reconn-pw");
        mock_srv.drop_first_shell_after_ms = Some(120);
        let (port, srv_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(port, "tester", "reconn-pw")]);
        let sid = SessionId::new();

        let mut profile = SshProfile::new("exhaust-host", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let mut transport = SshTransport::with_known_hosts(sid, profile, kh)
            .with_credential_store(cred_store)
            .with_reconnect_policy(ReconnectPolicy {
                enabled: true,
                max_attempts: 2,
                initial_backoff_ms: 25,
                max_backoff_ms: 50,
                probe_timeout_ms: 500,
                reconnect_on_wake: false,
                reconnect_on_network_change: false,
            });

        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut connected = false;
        let mut saw_failed_update = false;
        let mut saw_failed_state = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while !saw_failed_state {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for reconnect exhaustion (connected={connected}, failed_upd={saw_failed_update})"
            );
            let Some(ev) = tokio::time::timeout(rem, streams.control_rx.recv())
                .await
                .expect("ctrl timeout")
            else {
                break;
            };
            match ev {
                SessionControlEvent::StateChanged(ConnectionState::Connected) if !connected => {
                    connected = true;
                    srv_handle.abort();
                }
                SessionControlEvent::PluginEvent(pe) => {
                    if let Some(SessionReconnectUpdate::Failed {
                        attempts,
                        max_attempts,
                        error,
                    }) = SessionReconnectUpdate::from_plugin_event(&pe)
                    {
                        assert_eq!(attempts, 2);
                        assert_eq!(max_attempts, Some(2));
                        assert_ne!(error, "");
                        saw_failed_update = true;
                    }
                }
                SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                    assert_ne!(error, "");
                    saw_failed_state = true;
                }
                _ => {}
            }
        }

        assert!(connected && saw_failed_update && saw_failed_state);
        transport.close().await.unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // 5. Port Forwarding Engine (-L Local, -R Remote, -D Dynamic SOCKS5) + Counters
    // ============================================================================

    #[tokio::test]
    async fn port_forwarding_local_remote_and_dynamic_socks5_transfer_bytes_and_track_counters() {
        let dir = temp_dir("tunnels");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let (ssh_port, ssh_handle) =
            spawn_server(srv_key.clone(), FullMockServer::password("tun-pw")).await;

        // Local TCP echo service acting as upstream target for -L, -D, and -R.
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        let echo_task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = echo_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = sock.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        if sock.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "tun-pw")]);
        let mut profile = SshProfile::new("tun-host", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::Password;
        let live = SshClient::connect(
            profile.clone(),
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let manager = TunnelManager::new();

        // A) Local forward (-L)
        let local_cfg = TunnelConfig::new(
            "local-echo",
            profile.id.clone(),
            TunnelSpec::Local {
                bind_host: "127.0.0.1".into(),
                local_port: 0,
                remote_host: "127.0.0.1".into(),
                remote_port: echo_port,
            },
        );
        let local_bound = manager
            .start_tunnel(local_cfg.clone(), live.clone())
            .await
            .unwrap();
        {
            let mut s = TcpStream::connect(("127.0.0.1", local_bound))
                .await
                .unwrap();
            let payload = b"hello-local-tunnel-12345";
            s.write_all(payload).await.unwrap();
            let mut reply = vec![0u8; payload.len()];
            s.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, payload);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let l_stats = manager.snapshot_stats(&local_cfg.id).unwrap();
        assert_eq!(l_stats.bytes_tx, 24);
        assert_eq!(l_stats.bytes_rx, 24);
        assert_eq!(l_stats.total_connections, 1);

        // B) Dynamic SOCKS5 forward (-D)
        let dyn_cfg = TunnelConfig::new(
            "dyn-socks5",
            profile.id.clone(),
            TunnelSpec::Dynamic {
                bind_host: "127.0.0.1".into(),
                local_port: 0,
            },
        );
        let dyn_bound = manager
            .start_tunnel(dyn_cfg.clone(), live.clone())
            .await
            .unwrap();
        {
            let mut s = TcpStream::connect(("127.0.0.1", dyn_bound)).await.unwrap();
            // RFC 1928 greeting + CONNECT 127.0.0.1:echo_port
            s.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
            let mut sel = [0u8; 2];
            s.read_exact(&mut sel).await.unwrap();
            assert_eq!(sel, [0x05, 0x00]);
            let mut req = vec![0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1];
            req.extend_from_slice(&echo_port.to_be_bytes());
            s.write_all(&req).await.unwrap();
            let mut rep = [0u8; 10];
            s.read_exact(&mut rep).await.unwrap();
            assert_eq!(rep[1], 0x00);

            let payload = b"hello-socks5-dynamic!";
            s.write_all(payload).await.unwrap();
            let mut reply = vec![0u8; payload.len()];
            s.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, payload);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let d_stats = manager.snapshot_stats(&dyn_cfg.id).unwrap();
        assert_eq!(d_stats.bytes_tx, 21);
        assert_eq!(d_stats.bytes_rx, 21);

        // C) Remote forward (-R)
        let rem_cfg = TunnelConfig::new(
            "remote-echo",
            profile.id.clone(),
            TunnelSpec::Remote {
                remote_bind_host: "127.0.0.1".into(),
                remote_port: 0,
                local_host: "127.0.0.1".into(),
                local_port: echo_port,
            },
        );
        let remote_bound = manager
            .start_tunnel(rem_cfg.clone(), live.clone())
            .await
            .unwrap();
        assert!(remote_bound > 0);
        {
            let mut s = TcpStream::connect(("127.0.0.1", remote_bound))
                .await
                .unwrap();
            let payload = b"hello-remote-reverse-tunnel";
            s.write_all(payload).await.unwrap();
            let mut reply = vec![0u8; payload.len()];
            s.read_exact(&mut reply).await.unwrap();
            assert_eq!(&reply, payload);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let r_stats = manager.snapshot_stats(&rem_cfg.id).unwrap();
        assert_eq!(r_stats.bytes_tx, 27);
        assert_eq!(r_stats.bytes_rx, 27);

        // One-click toggle off.
        let now_running = manager
            .toggle_tunnel(local_cfg.clone(), live.clone())
            .await
            .unwrap();
        assert!(!now_running);
        manager.stop_all().await;

        live.disconnect().await;
        echo_task.abort();
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // 6. Pipelined SFTP v3 + SCP Fallback + Remote Telemetry over Live SSH Session
    // ============================================================================

    #[tokio::test]
    async fn sftp_v3_scp_fallback_and_remote_telemetry_share_live_ssh_session() {
        let dir = temp_dir("sftp-scp-telem");
        let sftp_root = dir.join("remote_root");
        fs::create_dir_all(&sftp_root).unwrap();

        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mut mock_srv = FullMockServer::password("all-pw");
        mock_srv.sftp_root = Some(sftp_root.clone());
        mock_srv.scp_missing = true;
        mock_srv.allow_telemetry = true;
        let (ssh_port, ssh_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "all-pw")]);
        let mut profile = SshProfile::new("multi-host", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // --- Part A: Pipelined SFTP v3 bound to LiveSshSession ---
        let sftp = SftpClient::from_live_session(live.clone()).await.unwrap();
        assert_eq!(
            sftp.binding(),
            SftpBinding::BoundToSession(live.session_id())
        );
        assert_eq!(sftp.server_version(), 3);
        assert_eq!(sftp.realpath(".").await.unwrap(), "/");

        sftp.mkdir("/work", Some(0o755)).await.unwrap();

        // Generate 220 KiB payload (exercises multi-chunk 16-deep pipelining!).
        let local_src = dir.join("upload_220k.bin");
        let payload: Vec<u8> = (0usize..(220 * 1024))
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        fs::write(&local_src, &payload).unwrap();

        let cancel = TransferCancelToken::new();
        let progress_points = Arc::new(Mutex::new(Vec::new()));
        let pp_up = Arc::clone(&progress_points);
        let uploaded = sftp
            .upload_file(&local_src, "/work/blob.bin", &cancel, move |p| {
                pp_up.lock().push(p.bytes_transferred);
            })
            .await
            .unwrap();
        assert_eq!(uploaded, payload.len() as u64);
        assert!(progress_points.lock().len() >= 3);

        // Rename using `posix-rename@openssh.com` extension, stat, ls, and download back.
        sftp.rename("/work/blob.bin", "/work/blob_renamed.bin")
            .await
            .unwrap();
        let meta = sftp.stat("/work/blob_renamed.bin").await.unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.size, payload.len() as u64);

        let listing = sftp.ls("/work").await.unwrap();
        assert_eq!(listing.len(), 1);
        assert_eq!(listing[0].name, "blob_renamed.bin");

        let local_dl = dir.join("downloaded_220k.bin");
        let downloaded = sftp
            .download_file("/work/blob_renamed.bin", &local_dl, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!(downloaded, payload.len() as u64);
        assert_eq!(fs::read(&local_dl).unwrap(), payload);

        // Cancellation stops immediately.
        let pre_cancel = TransferCancelToken::new();
        pre_cancel.cancel();
        sftp.download_file(
            "/work/blob_renamed.bin",
            &dir.join("never.bin"),
            &pre_cancel,
            |_| {},
        )
        .await
        .unwrap_err();

        sftp.remove_dir_all("/work").await.unwrap();
        assert!(sftp.stat("/work").await.unwrap_err().is_not_found());
        sftp.close().await.unwrap();

        // --- Part B: SCP CWD resolution + automatic SFTP fallback when `scp` missing ---
        let scp = ScpClient::from_live_session(live.clone());
        assert_eq!(
            scp.resolve_target_directory(Some("/var/log")).await,
            "/var/log"
        );
        assert_eq!(scp.resolve_target_directory(None).await, "/srv/app");

        let drop_dir = dir.join("drop_folder");
        fs::create_dir_all(&drop_dir).unwrap();
        fs::write(drop_dir.join("note.txt"), b"fallback-via-sftp!").unwrap();

        let summary = scp
            .upload_paths_with_fallback(&[drop_dir], "/uploads", &cancel, |_| {})
            .await
            .unwrap();
        assert!(summary.used_sftp_fallback);
        assert_eq!(summary.files_transferred, 1);
        assert_eq!(
            fs::read(
                sftp_root
                    .join("uploads")
                    .join("drop_folder")
                    .join("note.txt")
            )
            .unwrap(),
            b"fallback-via-sftp!"
        );

        // --- Part C: Remote Telemetry streaming + pause/resume + collect_once ---
        let (once_info, once_sample) = collect_once(&live, Duration::from_secs(3)).await.unwrap();
        assert_eq!(once_info.hostname, "mock-prod");
        assert_eq!(once_info.cpu_cores, 4);
        assert!(once_sample.is_some());

        let telem = RemoteTelemetryHandle::start(live.clone(), Duration::from_secs(1));
        let mut rx = telem.subscribe();
        let mut got_cpu_delta = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while tokio::time::Instant::now() < deadline {
            if let RemoteTelemetryStatus::Active {
                info,
                latest: Some(sample),
            } = rx.borrow().clone()
                && info.hostname == "mock-prod"
                && let Some(cpu) = sample.cpu_percent
            {
                // (1250 - 1000) / (5000 - 4000) = 25.0%
                assert!(
                    (cpu - 25.0).abs() < 0.1,
                    "expected 25% cpu delta, got {cpu}"
                );
                assert_eq!(sample.net_rx_bytes_per_sec, 100_000);
                assert_eq!(sample.net_tx_bytes_per_sec, 50_000);
                got_cpu_delta = true;
                break;
            }
            if tokio::time::timeout(Duration::from_secs(2), rx.changed())
                .await
                .is_err()
            {
                break;
            }
        }
        assert!(got_cpu_delta, "must receive delta CPU & network sample");

        telem.set_paused(true);
        let mut saw_paused = false;
        for _ in 0..5 {
            if matches!(telem.current_status(), RemoteTelemetryStatus::Paused) {
                saw_paused = true;
                break;
            }
            let _ = tokio::time::timeout(Duration::from_millis(500), rx.changed()).await;
        }
        assert!(saw_paused);
        telem.stop();

        live.disconnect().await;
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_telemetry_reports_unsupported_gracefully_when_exec_rejected() {
        let dir = temp_dir("telem-unsup");
        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mut mock_srv = FullMockServer::password("no-telem");
        mock_srv.allow_telemetry = false;
        let (ssh_port, ssh_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "no-telem")]);
        let mut profile = SshProfile::new("restricted", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let telem = RemoteTelemetryHandle::start(live.clone(), Duration::from_secs(1));
        let mut rx = telem.subscribe();
        let mut saw_unsupported = false;
        for _ in 0..8 {
            if matches!(
                telem.current_status(),
                RemoteTelemetryStatus::Unsupported { .. }
            ) {
                saw_unsupported = true;
                break;
            }
            if tokio::time::timeout(Duration::from_secs(2), rx.changed())
                .await
                .is_err()
            {
                break;
            }
        }
        assert!(saw_unsupported, "restricted host must report Unsupported");
        telem.stop();

        live.disconnect().await;
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sftp_drag_upload_paths_and_target_dir_resolution_work_without_exec() {
        let dir = temp_dir("sftp-drag-upload");
        let sftp_root = dir.join("remote_root");
        let local_src = dir.join("local_drop");
        let nested_dir = local_src.join("bundle").join("deep");
        let empty_dir = local_src.join("bundle").join("empty");
        fs::create_dir_all(&sftp_root).unwrap();
        fs::create_dir_all(&nested_dir).unwrap();
        fs::create_dir_all(&empty_dir).unwrap();

        let payload_big: Vec<u8> = (0usize..(96 * 1024))
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        fs::write(local_src.join("readme.txt"), b"drag-and-drop-sftp").unwrap();
        fs::write(local_src.join("empty.txt"), b"").unwrap();
        fs::write(nested_dir.join("data.bin"), &payload_big).unwrap();

        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mut mock_srv = FullMockServer::password("drag-pw");
        mock_srv.sftp_root = Some(sftp_root.clone());
        mock_srv.allow_telemetry = false;
        let (ssh_port, ssh_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "drag-pw")]);
        let mut profile = SshProfile::new("sftp-drag-host", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let sftp = SftpClient::from_live_session(live.clone()).await.unwrap();

        // Target directory resolution uses SFTP `realpath(".")`, never exec("pwd") (which returns /srv/app).
        assert_eq!(
            sftp.resolve_target_directory(Some("/var/log"), "/fallback")
                .await,
            "/var/log"
        );
        assert_eq!(
            sftp.resolve_target_directory(Some("~/inbox"), "/fallback")
                .await,
            "/inbox"
        );
        assert_eq!(sftp.resolve_target_directory(None, "~").await, "/");
        assert_eq!(
            sftp.resolve_target_directory(None, "/custom/dir").await,
            "/custom/dir"
        );
        assert_eq!(
            sftp.resolve_target_directory(None, "~/drops").await,
            "/drops"
        );
        assert_eq!(
            sftp.resolve_target_directory(None, "rel/target").await,
            "/rel/target"
        );

        // Multi-file + nested directory + empty directory + zero-byte file upload into missing nested dir.
        let cancel = TransferCancelToken::new();
        let mut progress_bytes = Vec::new();
        let summary = sftp
            .upload_paths(
                &[
                    local_src.join("readme.txt"),
                    local_src.join("empty.txt"),
                    local_src.join("bundle"),
                ],
                "/custom/nested/target",
                &cancel,
                |p| progress_bytes.push(p.bytes_transferred),
            )
            .await
            .unwrap();

        assert_eq!(summary.files_transferred, 3);
        assert_eq!(summary.directories_created, 3);
        assert_eq!(summary.bytes_transferred, 18 + payload_big.len() as u64);
        assert!(progress_bytes.len() >= 4);
        assert!(progress_bytes.windows(2).all(|w| w[0] <= w[1]));

        let dest = sftp_root.join("custom").join("nested").join("target");
        assert_eq!(
            fs::read(dest.join("readme.txt")).unwrap(),
            b"drag-and-drop-sftp"
        );
        assert_eq!(fs::read(dest.join("empty.txt")).unwrap(), b"");
        assert_eq!(
            fs::read(dest.join("bundle").join("deep").join("data.bin")).unwrap(),
            payload_big
        );
        assert!(dest.join("bundle").join("empty").is_dir());

        // Pre-cancelled token aborts immediately with SftpError::Cancelled.
        let pre_cancel = TransferCancelToken::new();
        pre_cancel.cancel();
        let err = sftp
            .upload_paths(
                &[local_src.join("readme.txt")],
                "/should_not_exist",
                &pre_cancel,
                |_| {},
            )
            .await
            .unwrap_err();
        assert!(matches!(err, SftpError::Cancelled));

        sftp.close().await.unwrap();
        live.disconnect().await;
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    // ============================================================================
    // Wave 1 Upgrades: Resumable SFTP, Conflict Policy, Remote Edit, Search,
    // ssh-copy-id, Remote IntelliSense, OpenSSH Certs, SetEnv/SendEnv & X11
    // ============================================================================

    #[tokio::test]
    async fn sftp_resumable_transfers_conflict_policy_remote_edit_search_copy_id_and_intellisense()
    {
        let dir = temp_dir("wave1-sftp");
        let sftp_root = dir.join("remote");
        let local_dir = dir.join("local");
        fs::create_dir_all(sftp_root.join("project").join("src")).unwrap();
        fs::create_dir_all(sftp_root.join("project").join("deep").join("l2")).unwrap();
        fs::create_dir_all(sftp_root.join(".local").join("share").join("fish")).unwrap();
        fs::create_dir_all(&local_dir).unwrap();

        // Seed remote files for search, remote edit, and IntelliSense history.
        fs::write(
            sftp_root.join("project").join("src").join("main.rs"),
            b"fn main() {\n    println!(\"ERROR [503]: upstream timeout\");\n}\n",
        )
        .unwrap();
        fs::write(
            sftp_root.join("project").join("src").join("binary.dat"),
            b"\x00\x01\x02ERROR [503]: binary\x00",
        )
        .unwrap();
        fs::write(
            sftp_root
                .join("project")
                .join("deep")
                .join("l2")
                .join("nested.rs"),
            b"ERROR [503]: too deep\n",
        )
        .unwrap();
        fs::write(
            sftp_root.join("project").join(".hidden.rs"),
            b"ERROR [503]: hidden\n",
        )
        .unwrap();
        fs::write(
            sftp_root.join(".zsh_history"),
            b": 1700000100:0;cargo test\n: 1700000200:0;git status\n",
        )
        .unwrap();
        fs::write(
            sftp_root.join(".bash_history"),
            b"#1700000150\nkubectl get pods\n",
        )
        .unwrap();
        fs::write(
            sftp_root
                .join(".local")
                .join("share")
                .join("fish")
                .join("fish_history"),
            b"- cmd: systemctl status nginx\n  when: 1700000250\n",
        )
        .unwrap();

        let srv_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let mut mock_srv = FullMockServer::password("wave1-pw");
        mock_srv.sftp_root = Some(sftp_root.clone());
        let (ssh_port, ssh_handle) = spawn_server(srv_key.clone(), mock_srv).await;

        let kh = build_trusted_store(&dir, &[(ssh_port, srv_key.public_key())]);
        let cred_store = store_with_passwords(&[(ssh_port, "tester", "wave1-pw")]);
        let mut profile = SshProfile::new("wave1-host", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: cred_store,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let sftp = SftpClient::from_live_session(live.clone()).await.unwrap();
        let cancel = TransferCancelToken::new();

        // 1. Resumable upload with partial-size verification
        let full_payload: Vec<u8> = (0usize..(100 * 1024))
            .map(|i| u8::try_from((i * 31) % 251).unwrap())
            .collect();
        let local_src = local_dir.join("upload.bin");
        fs::write(&local_src, &full_payload).unwrap();
        let partial_len = 40 * 1024usize;
        fs::write(sftp_root.join("upload.bin"), &full_payload[..partial_len]).unwrap();

        // Explicit offset exceeding remote partial size fails partial-size verification.
        let bad_off = sftp
            .upload_file_resumable(
                &local_src,
                "/upload.bin",
                Some((partial_len + 1024) as u64),
                &cancel,
                |_| {},
            )
            .await
            .unwrap_err();
        assert!(matches!(bad_off, SftpError::Protocol(_)));

        // Auto-resume uploads only the remaining tail bytes.
        let up_res = sftp
            .upload_file_resumable(&local_src, "/upload.bin", None, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!(up_res.resumed_from_offset, partial_len as u64);
        assert_eq!(
            up_res.bytes_transferred,
            (full_payload.len() - partial_len) as u64
        );
        assert!(!up_res.skipped);
        assert_eq!(
            fs::read(sftp_root.join("upload.bin")).unwrap(),
            full_payload
        );

        // Re-running resumable upload when already complete skips cleanly.
        let up_skip = sftp
            .upload_file_resumable(&local_src, "/upload.bin", None, &cancel, |_| {})
            .await
            .unwrap();
        assert!(up_skip.skipped);
        assert_eq!(up_skip.bytes_transferred, 0);

        // 2. Resumable download with partial-size verification
        let local_dst = local_dir.join("download.bin");
        let dl_partial = 36 * 1024usize;
        fs::write(&local_dst, &full_payload[..dl_partial]).unwrap();
        let dl_res = sftp
            .download_file_resumable("/upload.bin", &local_dst, None, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!(dl_res.resumed_from_offset, dl_partial as u64);
        assert_eq!(
            dl_res.bytes_transferred,
            (full_payload.len() - dl_partial) as u64
        );
        assert!(!dl_res.skipped);
        assert_eq!(fs::read(&local_dst).unwrap(), full_payload);

        // 3. Remote conflict resolution policy over live SFTP
        let conflict_rename = resolve_remote_conflict(
            &sftp,
            TransferConflictPolicy::Rename,
            ConflictTargetInfo::new(100, Some(1_800_000_000)),
            "/upload.bin",
        )
        .await
        .unwrap();
        assert_eq!(
            conflict_rename,
            ConflictDecision::RenameTo("/upload (1).bin".to_string())
        );

        // 4. Remote File Edit Helper (fetch, hash check, atomic upload)
        let mut edit = RemoteFileEditSession::fetch(
            &sftp,
            "/project/src/main.rs",
            Some(&dir),
            1024 * 1024,
            &cancel,
        )
        .await
        .unwrap();
        assert!(!edit.has_local_changes().unwrap());
        assert_eq!(
            edit.upload_if_modified(&sftp, false, &cancel)
                .await
                .unwrap(),
            RemoteEditUploadOutcome::Unchanged
        );

        fs::write(edit.local_path(), b"fn main() { println!(\"updated\"); }\n").unwrap();
        assert!(edit.has_local_changes().unwrap());
        let uploaded = edit.upload_if_modified(&sftp, true, &cancel).await.unwrap();
        assert!(matches!(
            uploaded,
            RemoteEditUploadOutcome::Uploaded {
                bytes_written: 35,
                ..
            }
        ));
        assert!(!edit.has_local_changes().unwrap());
        assert_eq!(
            fs::read_to_string(sftp_root.join("project").join("src").join("main.rs")).unwrap(),
            "fn main() { println!(\"updated\"); }\n"
        );
        let temp_edit_path = edit.local_path().to_path_buf();
        edit.cleanup().unwrap();
        assert!(!temp_edit_path.exists());

        // 5. Bounded Recursive Remote Search (glob + regex + max_depth + binary skip)
        fs::write(
            sftp_root.join("project").join("src").join("main.rs"),
            b"fn main() {\n    println!(\"ERROR [503]: upstream timeout\");\n}\n",
        )
        .unwrap();
        let search_opts = RemoteSearchOptions::new("/project")
            .with_filename_pattern(RemoteSearchPattern::Glob {
                pattern: "*.rs".into(),
                case_sensitive: false,
            })
            .with_content_pattern(RemoteSearchPattern::Regex {
                pattern: r"ERROR\s+\[\d{3}\]:\s+upstream".into(),
                case_sensitive: true,
            })
            .with_max_depth(1)
            .with_max_results(50);
        let report = sftp.search(&search_opts, &cancel).await.unwrap();
        assert!(!report.cancelled);
        assert_eq!(report.matches.len(), 1);
        assert_eq!(report.matches[0].path, "/project/src/main.rs");
        assert_eq!(report.matches[0].line_matches.len(), 1);
        assert_eq!(report.matches[0].line_matches[0].line_number, 2);

        // 6. One-click idempotent ssh-copy-id via SFTP
        let generated =
            SshKeyManager::generate(KeyAlgorithmSpec::Ed25519, "ci@pawsh", None).unwrap();
        let pubkey = PublicKey::from_openssh(&generated.public_key_openssh).unwrap();
        assert_eq!(
            SshKeyManager::copy_id(&live, &pubkey).await.unwrap(),
            CopyIdOutcome::Added
        );
        assert_eq!(
            SshKeyManager::copy_id(&live, &pubkey).await.unwrap(),
            CopyIdOutcome::AlreadyPresent
        );
        let auth_keys = fs::read_to_string(sftp_root.join(".ssh").join("authorized_keys")).unwrap();
        assert_eq!(auth_keys.lines().count(), 1);
        assert!(auth_keys.contains("ci@pawsh"));

        // 7. Remote SSH IntelliSense helpers (bounded dir listing + multi-shell history loader)
        let dir_list = list_remote_dir_entries(
            &sftp,
            "/project/src",
            &RemoteDirListOptions {
                max_entries: 1,
                include_hidden: false,
                prefix_filter: None,
            },
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(dir_list.entries.len(), 1);
        assert!(dir_list.truncated);

        let history = load_remote_shell_history(
            &sftp,
            &RemoteHistoryOptions {
                shell: RemoteShellKind::Auto,
                max_bytes_per_file: 64 * 1024,
                max_entries: 10,
                deduplicate: true,
            },
            &cancel,
        )
        .await
        .unwrap();
        assert_eq!(history.len(), 4);
        // Ordered newest timestamp first across Fish (250), Zsh (200), Bash (150), Zsh (100).
        assert_eq!(history[0].command, "systemctl status nginx");
        assert_eq!(history[1].command, "git status");
        assert_eq!(history[2].command, "kubectl get pods");
        assert_eq!(history[3].command, "cargo test");

        sftp.close().await.unwrap();
        live.disconnect().await;
        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn openssh_user_and_host_certificates_setenv_x11_and_revoked_host_rejection() {
        use ssh_key::certificate::{self, CertType};

        let dir = temp_dir("wave1-certs-x11");
        let mut rng = russh::keys::key::safe_rng();

        // Generate Host CA + Host Key + Host Cert, and User CA + User Key + User Cert.
        let host_ca = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let server_key = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let user_ca = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let user_key = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut host_cert_builder = certificate::Builder::new_with_random_nonce(
            &mut rng,
            server_key.public_key(),
            now.saturating_sub(60),
            now + 3600,
        )
        .unwrap();
        host_cert_builder.cert_type(CertType::Host).unwrap();
        host_cert_builder.valid_principal("127.0.0.1").unwrap();
        let host_cert = host_cert_builder.sign(&host_ca).unwrap();

        let mut user_cert_builder = certificate::Builder::new_with_random_nonce(
            &mut rng,
            user_key.public_key(),
            now.saturating_sub(60),
            now + 3600,
        )
        .unwrap();
        user_cert_builder.cert_type(CertType::User).unwrap();
        user_cert_builder.valid_principal("tester").unwrap();
        let user_cert = user_cert_builder.sign(&user_ca).unwrap();

        // Write private key + companion `-cert.pub` file on disk.
        let user_key_path = dir.join("id_ed25519_certuser");
        let user_cert_path = certificate_path_for(&user_key_path);
        fs::write(
            &user_key_path,
            user_key.to_openssh(ssh_key::LineEnding::LF).unwrap(),
        )
        .unwrap();
        fs::write(&user_cert_path, user_cert.to_openssh().unwrap()).unwrap();

        // Server accepts ONLY user certificates signed by `user_ca` (no password / bare key).
        let mut mock = FullMockServer::password("unused");
        mock.password = None;
        mock.allowed_user_ca = Some(user_ca.public_key().clone());
        let observed_env = Arc::clone(&mock.observed_env);
        let observed_x11 = Arc::clone(&mock.observed_x11);
        let (ssh_port, ssh_handle) =
            spawn_server_with_certs(server_key.clone(), vec![host_cert], mock).await;

        // Trust Host CA via `@cert-authority` in known_hosts (no host key prompt needed!).
        let kh_path = dir.join("known_hosts");
        fs::write(
            &kh_path,
            format!(
                "@cert-authority [127.0.0.1]:{ssh_port} {}\n",
                host_ca.public_key().to_openssh().unwrap()
            ),
        )
        .unwrap();
        let kh = KnownHostsStore::at_path(&kh_path);

        let mut profile = SshProfile::new("cert-box", "127.0.0.1", "tester");
        profile.port = ssh_port;
        profile.auth = SshAuthMethod::PrivateKey {
            path: user_key_path.clone(),
            passphrase_protected: false,
        };
        profile.forward_x11 = true;
        profile.forward_x11_trusted = true;
        profile.set_env = vec![("PAWSH_ROLE".into(), "ops".into())];

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile.clone(), kh)
            .with_credential_store(Arc::new(InMemoryCredentialStore::new()));
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();

        let mut connected = false;
        let mut output_buf = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(connected && output_buf.windows(7).any(|w| w == b"SHELL#1")) {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for cert auth session shell"
            );
            tokio::select! {
                ctrl = tokio::time::timeout(rem, streams.control_rx.recv()) => {
                    if let Some(ev) = ctrl.unwrap() {
                        match ev {
                            SessionControlEvent::StateChanged(ConnectionState::Connected) => connected = true,
                            SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                                panic!("cert auth failed unexpectedly: {error}");
                            }
                            SessionControlEvent::PluginEvent(pe) => {
                                if !matches!(
                                    pe.kind,
                                    pawsh_core::SESSION_EVENT_CONNECTION_INFO
                                        | pawsh_ssh::SSH_EVENT_CONNECTION_INFO_UPDATED
                                ) {
                                    panic!("unexpected interactive prompt during cert auth: {}", pe.kind);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                data = tokio::time::timeout(rem, streams.output_rx.recv()) => {
                    if let Some(chunk) = data.unwrap() {
                        output_buf.extend_from_slice(&chunk);
                    }
                }
            }
        }

        // Verify SetEnv, UTF-8 defaults, and X11 forwarding request reached the server.
        assert!(
            observed_env
                .lock()
                .iter()
                .any(|(k, v)| k == "PAWSH_ROLE" && v == "ops"),
            "expected PAWSH_ROLE SetEnv on server"
        );
        assert!(
            observed_env
                .lock()
                .iter()
                .any(|(k, v)| k == "LANG" && pawsh_core::is_valid_utf8_locale(v)),
            "expected UTF-8 LANG env on server, got: {:?}",
            *observed_env.lock()
        );
        assert!(
            observed_env
                .lock()
                .iter()
                .any(|(k, v)| k == "LESSCHARSET" && pawsh_core::is_utf8_lesscharset(v)),
            "expected UTF-8 LESSCHARSET env on server, got: {:?}",
            *observed_env.lock()
        );
        assert!(
            !observed_x11.lock().is_empty(),
            "expected X11 forwarding request on server"
        );
        assert_eq!(observed_x11.lock()[0].0, "MIT-MAGIC-COOKIE-1");

        transport.close().await.unwrap();

        // Now mark the host key as `@revoked` and verify connection is unconditionally rejected.
        let revoked_kh_path = dir.join("known_hosts_revoked");
        fs::write(
            &revoked_kh_path,
            format!(
                "@cert-authority [127.0.0.1]:{ssh_port} {}\n@revoked [127.0.0.1]:{ssh_port} {}\n",
                host_ca.public_key().to_openssh().unwrap(),
                server_key.public_key().to_openssh().unwrap()
            ),
        )
        .unwrap();
        let revoked_err = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: KnownHostsStore::at_path(&revoked_kh_path),
                credential_store: Arc::new(InMemoryCredentialStore::new()),
                ..Default::default()
            },
        )
        .await
        .err()
        .expect("revoked server host key must be rejected");
        assert!(
            revoked_err.to_string().contains("@revoked"),
            "expected @revoked error, got: {revoked_err}"
        );

        ssh_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_ssh_session_probe_shell_cwd_tracks_remote_directory_changes() {
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mock = FullMockServer::password("cwd-secret");
        let mock_cwd = Arc::clone(&mock.mock_shell_cwd);
        *mock_cwd.lock() = Some("/srv/app".to_string());

        let (port, srv_handle) = spawn_server(server_key, mock).await;
        let dir = temp_dir("probe-cwd");
        let kh = build_trusted_store(&dir, &[(port, &server_pub)]);
        let cred_store = store_with_passwords(&[(port, "tester", "cwd-secret")]);

        let mut profile = SshProfile::new("cwd-box", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;

        let live = SshClient::connect(
            profile,
            SshConnectOptions {
                known_hosts: kh,
                credential_store: Arc::clone(&cred_store) as Arc<dyn pawsh_ssh::CredentialStore>,
                ..Default::default()
            },
        )
        .await
        .expect("connect mock ssh");

        assert_eq!(
            live.probe_shell_cwd(Duration::from_secs(3))
                .await
                .unwrap()
                .as_deref(),
            Some("/srv/app")
        );

        // Simulate `cd "/var/log/my service"` on the remote interactive shell.
        *mock_cwd.lock() = Some("/var/log/my service".to_string());
        assert_eq!(
            live.probe_shell_cwd(Duration::from_secs(3))
                .await
                .unwrap()
                .as_deref(),
            Some("/var/log/my service")
        );

        // When no sibling PTY shell is present, probe returns Ok(None) cleanly.
        *mock_cwd.lock() = None;
        assert_eq!(
            live.probe_shell_cwd(Duration::from_secs(3)).await.unwrap(),
            None
        );

        live.disconnect().await;
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ssh_channel_request_denials_emit_bilingual_warnings_and_notices() {
        #[derive(Clone)]
        struct DenyingMockServer;

        struct DenyingMockConn {
            channels: HashMap<ChannelId, Channel<ServerMsg>>,
        }

        impl server::Server for DenyingMockServer {
            type Handler = DenyingMockConn;

            fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
                DenyingMockConn {
                    channels: HashMap::new(),
                }
            }
        }

        impl server::Handler for DenyingMockConn {
            type Error = russh::Error;

            async fn auth_password(
                &mut self,
                user: &str,
                password: &str,
            ) -> Result<Auth, Self::Error> {
                if user == "tester" && password == "deny-pw" {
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

            async fn agent_request(
                &mut self,
                _channel: ChannelId,
                _session: &mut ServerSession,
            ) -> Result<bool, Self::Error> {
                Ok(false)
            }

            async fn x11_request(
                &mut self,
                channel: ChannelId,
                _single_connection: bool,
                _x11_auth_protocol: &str,
                _x11_auth_cookie: &str,
                _x11_screen_number: u32,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_failure(channel)?;
                Ok(())
            }

            async fn env_request(
                &mut self,
                channel: ChannelId,
                variable_name: &str,
                _variable_value: &str,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                if matches!(variable_name, "DENIED_VAR" | "LESSCHARSET" | "COLORTERM") {
                    session.channel_failure(channel)?;
                } else {
                    session.channel_success(channel)?;
                }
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
                session.channel_failure(channel)?;
                Ok(())
            }

            async fn shell_request(
                &mut self,
                channel: ChannelId,
                session: &mut ServerSession,
            ) -> Result<(), Self::Error> {
                session.channel_success(channel)?;
                session.data(channel, b"DENY_SHELL_READY\r\n".to_vec())?;
                Ok(())
            }
        }

        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let server_pub = server_key.public_key().clone();
        let mut methods = MethodSet::empty();
        methods.push(MethodKind::Password);
        let mut server_cfg = server::Config::default();
        server_cfg.keys = vec![server_key];
        server_cfg.methods = methods;
        server_cfg.auth_rejection_time = Duration::from_millis(5);
        let cfg = Arc::new(server_cfg);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let srv_handle = tokio::spawn(async move {
            let mut srv = DenyingMockServer;
            let _ = srv.run_on_socket(cfg, &listener).await;
        });

        let dir = temp_dir("deny-channel-reqs");
        let kh = build_trusted_store(&dir, &[(port, &server_pub)]);
        let cred_store = store_with_passwords(&[(port, "tester", "deny-pw")]);

        let mut profile = SshProfile::new("strict-box", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::Password;
        profile.forward_agent = true;
        profile.set_env = vec![("DENIED_VAR".to_string(), "1".to_string())];

        let mut transport = SshTransport::with_known_hosts(SessionId::new(), profile, kh)
            .with_credential_store(cred_store)
            .with_reconnect_policy(ReconnectPolicy::disabled());
        let mut streams = transport
            .start(TerminalSize::new(80, 24))
            .await
            .expect("start transport");

        let mut warnings = Vec::new();
        let mut notices = Vec::new();
        let mut connected = false;
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        while !connected {
            tokio::select! {
                () = &mut deadline => panic!("timed out waiting for Connected"),
                ev = streams.control_rx.recv() => match ev {
                    Some(SessionControlEvent::PluginEvent(pe)) => {
                        if let Some(SshPluginEvent::SessionWarning(w)) =
                            SshPluginEvent::from_plugin_event(&pe)
                        {
                            warnings.push(w);
                        }
                    }
                    Some(SessionControlEvent::Notice(n)) => {
                        notices.push(n);
                    }
                    Some(SessionControlEvent::StateChanged(ConnectionState::Connected)) => {
                        connected = true;
                    }
                    Some(_) => {}
                    None => panic!("control channel closed early"),
                }
            }
        }

        assert!(
            warnings.iter().any(|w| matches!(
                w.kind,
                pawsh_ssh::SshSessionWarningKind::AgentForwardingDenied
            )),
            "expected AgentForwardingDenied warning, got: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| matches!(
                w.kind,
                pawsh_ssh::SshSessionWarningKind::EnvVarsRejected { ref vars }
                    if vars == &["DENIED_VAR"]
            )),
            "expected EnvVarsRejected([\"DENIED_VAR\"]) only (auto-injected defaults LESSCHARSET/COLORTERM must not spam warnings), got: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| matches!(
                w.kind,
                pawsh_ssh::SshSessionWarningKind::PtyAllocationDenied
            )),
            "expected PtyAllocationDenied warning, got: {warnings:?}"
        );
        assert!(
            notices
                .iter()
                .any(|n| n.level == pawsh_core::NoticeLevel::Warning),
            "expected warning SessionNotice, got: {notices:?}"
        );

        // Verify bilingual localization on all emitted warnings.
        for w in &warnings {
            let en = w.localized_message(pawsh_core::Locale::En);
            let zh = w.localized_message(pawsh_core::Locale::ZhCn);
            assert!(!en.is_empty() && !zh.is_empty() && en != zh);
        }

        // Verify shell output still arrived cleanly despite early request replies!
        let output = tokio::time::timeout(Duration::from_secs(2), streams.output_rx.recv())
            .await
            .expect("shell output timeout")
            .expect("shell output chunk");
        assert!(
            String::from_utf8_lossy(&output).contains("DENY_SHELL_READY"),
            "expected early shell output preserved"
        );

        transport.close().await.unwrap();
        srv_handle.abort();
        let _ = fs::remove_dir_all(&dir);
    }
}
