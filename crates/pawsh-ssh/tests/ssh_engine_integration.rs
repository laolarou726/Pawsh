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
    CONTROL_SYSTEM_WAKE, ConnectionState, SessionControlEvent, SessionId, SessionTransport,
    TerminalSize, TransportControl,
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
    CredentialKey, InMemoryCredentialStore, KnownHostsStore, MockFido2Provider,
    ProfileJumpHostResolver, ProxyConfig, ProxyKind, ReconnectNoticeState, ReconnectPolicy,
    RemoteTelemetryHandle, RemoteTelemetryStatus, ScpClient, SecurityKeyHandle, SftpBinding,
    SftpClient, SftpError, SshAuthMethod, SshClient, SshConnectOptions, SshPluginEvent, SshProfile,
    SshSessionRegistry, SshTransport, SystemLifecycleMonitor, TransferCancelToken, TunnelConfig,
    TunnelManager, TunnelSpec, collect_once,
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
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!(
        "pawsh-ssh-int-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&d).unwrap();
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
    sftp_root: Option<PathBuf>,
    allow_telemetry: bool,
    scp_missing: bool,
    drop_first_shell_after_ms: Option<u64>,
    shell_count: Arc<AtomicU32>,
    connection_count: Arc<AtomicU32>,
}

impl FullMockServer {
    fn password(pw: &str) -> Self {
        Self {
            password: Some(pw.to_string()),
            allowed_pubkey: None,
            sftp_root: None,
            allow_telemetry: true,
            scp_missing: false,
            drop_first_shell_after_ms: None,
            shell_count: Arc::new(AtomicU32::new(0)),
            connection_count: Arc::new(AtomicU32::new(0)),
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
        let Ok(listener) = TcpListener::bind((bind_host, *port as u16)).await else {
            return Ok(false);
        };
        let actual_port = listener.local_addr().unwrap().port();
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
    let mut methods = MethodSet::empty();
    if mock.password.is_some() {
        methods.push(MethodKind::Password);
    }
    if mock.allowed_pubkey.is_some() {
        methods.push(MethodKind::PublicKey);
    }
    let config = Arc::new(server::Config {
        keys: vec![server_key],
        methods,
        auth_rejection_time: Duration::from_millis(5),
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
                        w.write_u32(entries.len() as u32);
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
                    match fs::rename(resolve(&old), resolve(&new)) {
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
        kh.trust_and_append("127.0.0.1", *port, pubkey).unwrap();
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
            credential_store: Arc::clone(&cred_store) as _,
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
            SessionControlEvent::PluginEvent(pe) => match SshPluginEvent::from_plugin_event(&pe) {
                Some(SshPluginEvent::HardwareKeyTouchRequired { key_type, .. }) => {
                    assert_eq!(key_type, "sk-ssh-ed25519@openssh.com");
                    saw_touch_required = true;
                }
                Some(SshPluginEvent::HardwareKeyTouchCleared { .. }) => {
                    saw_touch_cleared = true;
                }
                _ => {}
            },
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

    assert!(saw_first_connected && saw_reconnecting && saw_reconnected_notice && saw_core_notice);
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
    assert_eq!(sftp.server_version().await, 3);
    assert_eq!(sftp.realpath(".").await.unwrap(), "/");

    sftp.mkdir("/work", Some(0o755)).await.unwrap();

    // Generate 220 KiB payload (exercises multi-chunk 16-deep pipelining!).
    let local_src = dir.join("upload_220k.bin");
    let payload: Vec<u8> = (0..(220 * 1024)).map(|i| (i % 251) as u8).collect();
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
    assert!(
        sftp.download_file(
            "/work/blob_renamed.bin",
            &dir.join("never.bin"),
            &pre_cancel,
            |_| {}
        )
        .await
        .is_err()
    );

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

    let payload_big: Vec<u8> = (0..(96 * 1024)).map(|i| (i % 251) as u8).collect();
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
