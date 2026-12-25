//! Headless persistent `pawsh-mux-server` daemon protocol and multi-client async IPC engine.
//!
//! Supports:
//! - Length-prefixed binary/JSON framing (`[u32 BE len][UTF-8 JSON]`, 4 MiB frame cap)
//! - Multi-client attach/detach fan-out to persistent `portable-pty` sessions
//! - Bounded per-session [`ScrollbackRingBuffer`] replay on re-attach
//! - Local Unix domain sockets (`#[cfg(unix)]`) and authenticated localhost loopback TCP with
//!   constant-time 256-bit token validation (`#[cfg(windows)]` default, cross-platform supported)

use parking_lot::{Mutex, RwLock};
use pawsh_core::plan_utf8_pty_locale_env;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, mpsc, watch};
use uuid::Uuid;

/// Maximum wire frame payload size (`4 MiB`).
pub const MAX_MUX_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Default per-session scrollback ring buffer size (`256 KiB`).
pub const DEFAULT_SCROLLBACK_BYTES: usize = 256 * 1024;

#[inline]
fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Generates a random 256-bit hex authentication token for local loopback daemon sockets.
pub fn generate_auth_token() -> String {
    let mut hasher = Sha256::new();
    hasher.update(Uuid::new_v4().as_bytes());
    hasher.update(Uuid::new_v4().as_bytes());
    hasher.update(now_epoch_ms().to_le_bytes());
    hex::encode(hasher.finalize())
}

/// Constant-time byte comparison for auth token verification.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Errors produced by [`MuxServer`] or [`MuxClient`].
#[derive(Debug, Error)]
pub enum MuxDaemonError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol serialization error: {0}")]
    Codec(#[from] serde_json::Error),
    #[error("frame exceeds maximum size ({0} bytes)")]
    FrameTooLarge(usize),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("remote server error: {0}")]
    ServerError(String),
    #[error("connection closed")]
    Closed,
}

/// Bounded circular byte buffer preserving recent session output for instant re-attach replay.
#[derive(Clone, Debug)]
pub struct ScrollbackRingBuffer {
    buf: VecDeque<u8>,
    capacity: usize,
}

impl ScrollbackRingBuffer {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1024);
        Self {
            buf: VecDeque::with_capacity(cap.min(64 * 1024)),
            capacity: cap,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if data.len() >= self.capacity {
            self.buf.clear();
            let start = data.len() - self.capacity;
            self.buf.extend(&data[start..]);
            return;
        }
        let overflow = self
            .buf
            .len()
            .saturating_add(data.len())
            .saturating_sub(self.capacity);
        if overflow > 0 {
            self.buf.drain(..overflow);
        }
        self.buf.extend(data);
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.buf.len());
        let (a, b) = self.buf.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Metadata describing a persistent session hosted inside `pawsh-mux-server`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxSessionInfo {
    pub session_id: String,
    pub name: String,
    pub program: Option<String>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub attached_clients: usize,
    pub alive: bool,
    pub created_epoch_ms: u64,
}

/// Framed IPC wire protocol messages exchanged between [`MuxClient`] and [`MuxServer`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MuxProtocolMessage {
    Authenticate {
        token: String,
    },
    AuthResult {
        ok: bool,
        error: Option<String>,
    },
    CreateSession {
        name: Option<String>,
        program: Option<String>,
        #[serde(default)]
        args: Vec<String>,
        cwd: Option<String>,
        cols: u16,
        rows: u16,
    },
    SessionCreated {
        session: MuxSessionInfo,
    },
    Attach {
        session_id: String,
        #[serde(default = "default_replay_true")]
        replay_scrollback: bool,
    },
    Attached {
        session: MuxSessionInfo,
        scrollback_bytes: Vec<u8>,
    },
    Detach {
        session_id: String,
    },
    Detached {
        session_id: String,
    },
    ListSessions,
    SessionList {
        sessions: Vec<MuxSessionInfo>,
    },
    Input {
        session_id: String,
        data: Vec<u8>,
    },
    Output {
        session_id: String,
        data: Vec<u8>,
    },
    Resize {
        session_id: String,
        cols: u16,
        rows: u16,
    },
    KillSession {
        session_id: String,
    },
    SessionKilled {
        session_id: String,
    },
    SessionExited {
        session_id: String,
        exit_code: Option<i32>,
    },
    Ping {
        seq: u64,
    },
    Pong {
        seq: u64,
    },
    Error {
        message: String,
    },
}

const fn default_replay_true() -> bool {
    true
}

/// Writes one length-prefixed JSON frame (`[u32 BE len][payload]`).
pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &MuxProtocolMessage,
) -> Result<(), MuxDaemonError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_MUX_FRAME_BYTES {
        return Err(MuxDaemonError::FrameTooLarge(payload.len()));
    }
    let len_bytes = u32::try_from(payload.len())
        .map_err(|_| MuxDaemonError::FrameTooLarge(payload.len()))?
        .to_be_bytes();
    writer.write_all(&len_bytes).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads one length-prefixed JSON frame (`[u32 BE len][payload]`).
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<MuxProtocolMessage, MuxDaemonError> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(MuxDaemonError::Closed);
        }
        Err(e) => return Err(MuxDaemonError::Io(e)),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_MUX_FRAME_BYTES {
        return Err(MuxDaemonError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(serde_json::from_slice(&payload)?)
}

/// IPC transport endpoint for `pawsh-mux-server`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MuxEndpoint {
    #[cfg(unix)]
    Unix { path: PathBuf },
    /// Loopback TCP listener (`127.0.0.1:<port>`) protected by a mandatory per-daemon 256-bit
    /// authentication token (default on Windows; supported cross-platform).
    Loopback { addr: SocketAddr, token: String },
}

impl MuxEndpoint {
    /// Creates an ephemeral localhost loopback endpoint (`127.0.0.1:0`) with a fresh random token.
    pub fn ephemeral_loopback() -> Self {
        Self::Loopback {
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            token: generate_auth_token(),
        }
    }

    /// Saves this endpoint descriptor JSON to disk (useful for local client auto-discovery).
    pub fn write_descriptor(&self, path: &Path) -> Result<(), std::io::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, bytes)
    }

    /// Reads an endpoint descriptor JSON written by a running `pawsh-mux-server`.
    pub fn read_descriptor(path: &Path) -> Result<Self, MuxDaemonError> {
        let bytes = std::fs::read(path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn display_address(&self) -> String {
        match self {
            #[cfg(unix)]
            Self::Unix { path } => path.display().to_string(),
            Self::Loopback { addr, .. } => addr.to_string(),
        }
    }
}

/// Parameters for spawning a backend process inside `pawsh-mux-server`.
#[derive(Clone, Debug)]
pub struct CreateSessionParams {
    pub session_id: String,
    pub name: String,
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

/// Output/exit events pushed asynchronously by a session backend into [`MuxServer`].
#[derive(Clone, Debug)]
pub enum BackendEvent {
    Output(Vec<u8>),
    Exited(Option<i32>),
}

/// Abstract backend owned by a persistent mux session (real `portable-pty` or test double).
pub trait MuxSessionBackend: Send + Sync {
    fn write(&self, data: &[u8]) -> Result<(), String>;
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String>;
    fn kill(&self);
}

/// Factory spawning persistent [`MuxSessionBackend`] instances for [`MuxServer`].
pub trait MuxSessionFactory: Send + Sync {
    fn spawn(
        &self,
        params: &CreateSessionParams,
        event_tx: mpsc::UnboundedSender<BackendEvent>,
    ) -> Result<Arc<dyn MuxSessionBackend>, String>;
}

/// Production [`MuxSessionFactory`] backed by `portable-pty` persistent shells.
#[derive(Clone, Debug, Default)]
pub struct PortablePtyFactory;

struct PortablePtyBackend {
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    closed: Arc<AtomicBool>,
}

impl MuxSessionBackend for PortablePtyBackend {
    fn write(&self, data: &[u8]) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("session backend closed".to_string());
        }
        let mut guard = self.writer.lock();
        let Some(writer) = guard.as_mut() else {
            return Err("PTY writer unavailable".to_string());
        };
        writer
            .write_all(data)
            .and_then(|()| writer.flush())
            .map_err(|e| e.to_string())
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let guard = self.master.lock();
        let Some(master) = guard.as_ref() else {
            return Err("PTY master unavailable".to_string());
        };
        master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(2),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())
    }

    fn kill(&self) {
        self.closed.store(true, Ordering::Release);
        let _ = self.writer.lock().take();
        let _ = self.master.lock().take();
        let child = self.child.lock().take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for PortablePtyBackend {
    fn drop(&mut self) {
        self.kill();
    }
}

impl MuxSessionFactory for PortablePtyFactory {
    fn spawn(
        &self,
        params: &CreateSessionParams,
        event_tx: mpsc::UnboundedSender<BackendEvent>,
    ) -> Result<Arc<dyn MuxSessionBackend>, String> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: params.rows.max(1),
                cols: params.cols.max(2),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("failed to open PTY: {e}"))?;

        let program = params
            .program
            .clone()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(default_os_shell);
        let mut cmd = CommandBuilder::new(&program);
        cmd.args(&params.args);
        if let Some(ref cwd) = params.cwd {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("PAWSH_MUX_SESSION", &params.session_id);
        let locale_plan =
            plan_utf8_pty_locale_env(|key| cmd.get_env(key).and_then(std::ffi::OsStr::to_str));
        for key in locale_plan.remove {
            cmd.env_remove(key);
        }
        for (key, value) in locale_plan.set {
            cmd.env(key, value);
        }
        #[cfg(target_os = "windows")]
        {
            let existing_wslenv = cmd.get_env("WSLENV").and_then(std::ffi::OsStr::to_str);
            let merged_wslenv = pawsh_core::merge_wslenv_entries(
                existing_wslenv,
                &["LESSCHARSET/u", "COLORTERM/u"],
            );
            cmd.env("WSLENV", merged_wslenv);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("failed to spawn '{program}': {e}"))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("failed to clone PTY reader: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("failed to take PTY writer: {e}"))?;

        let child_arc = Arc::new(Mutex::new(Some(child)));
        let closed = Arc::new(AtomicBool::new(false));
        let child_rd = Arc::clone(&child_arc);
        let closed_rd = Arc::clone(&closed);
        let sid = params.session_id.clone();

        std::thread::Builder::new()
            .name(format!("pawsh-mux-pty-{sid}"))
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if event_tx
                                .send(BackendEvent::Output(buf[..n].to_vec()))
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                closed_rd.store(true, Ordering::Release);
                let exit_code = child_rd
                    .lock()
                    .take()
                    .and_then(|mut c| c.wait().ok())
                    .map(|st| st.exit_code().cast_signed());
                let _ = event_tx.send(BackendEvent::Exited(exit_code));
            })
            .map_err(|e| format!("failed to spawn PTY reader thread: {e}"))?;

        Ok(Arc::new(PortablePtyBackend {
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(Some(writer)),
            child: child_arc,
            closed,
        }))
    }
}

fn default_os_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

/// Deterministic in-memory echo backend factory useful for headless multi-client tests.
#[derive(Clone, Debug, Default)]
pub struct EchoLoopbackFactory {
    pub initial_banner: Option<Vec<u8>>,
}

struct EchoLoopbackBackend {
    event_tx: mpsc::UnboundedSender<BackendEvent>,
    closed: AtomicBool,
    last_size: Mutex<(u16, u16)>,
}

impl MuxSessionBackend for EchoLoopbackBackend {
    fn write(&self, data: &[u8]) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("closed".to_string());
        }
        self.event_tx
            .send(BackendEvent::Output(data.to_vec()))
            .map_err(|_| "event channel closed".to_string())
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        *self.last_size.lock() = (cols, rows);
        Ok(())
    }

    fn kill(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            let _ = self.event_tx.send(BackendEvent::Exited(Some(0)));
        }
    }
}

impl MuxSessionFactory for EchoLoopbackFactory {
    fn spawn(
        &self,
        params: &CreateSessionParams,
        event_tx: mpsc::UnboundedSender<BackendEvent>,
    ) -> Result<Arc<dyn MuxSessionBackend>, String> {
        if let Some(ref banner) = self.initial_banner {
            let _ = event_tx.send(BackendEvent::Output(banner.clone()));
        }
        Ok(Arc::new(EchoLoopbackBackend {
            event_tx,
            closed: AtomicBool::new(false),
            last_size: Mutex::new((params.cols, params.rows)),
        }))
    }
}

/// Server configuration for [`MuxServer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MuxServerConfig {
    pub scrollback_bytes: usize,
    pub max_sessions: usize,
}

impl Default for MuxServerConfig {
    fn default() -> Self {
        Self {
            scrollback_bytes: DEFAULT_SCROLLBACK_BYTES,
            max_sessions: 128,
        }
    }
}

struct ManagedSession {
    info: RwLock<MuxSessionInfo>,
    scrollback: Mutex<ScrollbackRingBuffer>,
    subscribers: Mutex<HashMap<u64, mpsc::UnboundedSender<MuxProtocolMessage>>>,
    backend: Arc<dyn MuxSessionBackend>,
}

struct ServerState {
    config: MuxServerConfig,
    auth_token: Option<String>,
    factory: Arc<dyn MuxSessionFactory>,
    sessions: RwLock<HashMap<String, Arc<ManagedSession>>>,
    next_client_id: AtomicU64,
}

impl ServerState {
    fn list_sessions(&self) -> Vec<MuxSessionInfo> {
        let mut list: Vec<MuxSessionInfo> = self
            .sessions
            .read()
            .values()
            .map(|s| s.info.read().clone())
            .collect();
        list.sort_by_key(|a| a.created_epoch_ms);
        list
    }

    fn create_session(
        self: &Arc<Self>,
        name: Option<String>,
        program: Option<String>,
        args: Vec<String>,
        cwd: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<MuxSessionInfo, String> {
        if self.sessions.read().len() >= self.config.max_sessions {
            return Err(format!(
                "maximum session limit ({}) reached",
                self.config.max_sessions
            ));
        }

        let session_id = name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| Uuid::new_v4().to_string(), ToString::to_string);

        if self.sessions.read().contains_key(&session_id) {
            return Err(format!("session '{session_id}' already exists"));
        }

        let display_name = name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| session_id.clone());

        let (event_tx, mut event_rx) = mpsc::unbounded_channel::<BackendEvent>();
        let params = CreateSessionParams {
            session_id: session_id.clone(),
            name: display_name.clone(),
            program: program.clone(),
            args,
            cwd: cwd.clone(),
            cols: cols.max(2),
            rows: rows.max(1),
        };
        let backend = self.factory.spawn(&params, event_tx)?;

        let info = MuxSessionInfo {
            session_id: session_id.clone(),
            name: display_name,
            program,
            cwd,
            cols: params.cols,
            rows: params.rows,
            attached_clients: 0,
            alive: true,
            created_epoch_ms: now_epoch_ms(),
        };

        let managed = Arc::new(ManagedSession {
            info: RwLock::new(info.clone()),
            scrollback: Mutex::new(ScrollbackRingBuffer::new(self.config.scrollback_bytes)),
            subscribers: Mutex::new(HashMap::new()),
            backend,
        });

        self.sessions
            .write()
            .insert(session_id.clone(), Arc::clone(&managed));

        // Pump backend output into the ring buffer + fan-out to all attached clients.
        let managed_bg = Arc::clone(&managed);
        let sid_bg = session_id;
        tokio::spawn(async move {
            while let Some(ev) = event_rx.recv().await {
                match ev {
                    BackendEvent::Output(data) => {
                        if data.is_empty() {
                            continue;
                        }
                        // Lock scrollback + subscribers together so concurrent Attach sees a
                        // strictly consistent cut between replay snapshot and live frames.
                        managed_bg.scrollback.lock().push(&data);
                        let msg = MuxProtocolMessage::Output {
                            session_id: sid_bg.clone(),
                            data,
                        };
                        let mut subs = managed_bg.subscribers.lock();
                        subs.retain(|_, tx| tx.send(msg.clone()).is_ok());
                        managed_bg.info.write().attached_clients = subs.len();
                    }
                    BackendEvent::Exited(exit_code) => {
                        managed_bg.info.write().alive = false;
                        let msg = MuxProtocolMessage::SessionExited {
                            session_id: sid_bg.clone(),
                            exit_code,
                        };
                        let subs = managed_bg.subscribers.lock();
                        for tx in subs.values() {
                            let _ = tx.send(msg.clone());
                        }
                        break;
                    }
                }
            }
        });

        Ok(info)
    }

    fn detach_client_from_all(&self, client_id: u64) {
        let sessions: Vec<Arc<ManagedSession>> = self.sessions.read().values().cloned().collect();
        for sess in sessions {
            let mut subs = sess.subscribers.lock();
            if subs.remove(&client_id).is_some() {
                sess.info.write().attached_clients = subs.len();
            }
        }
    }

    fn kill_all_sessions(&self) {
        let all: Vec<Arc<ManagedSession>> = self.sessions.write().drain().map(|(_, s)| s).collect();
        for sess in all {
            sess.backend.kill();
        }
    }
}

/// Headless persistent `pawsh-mux-server` handle owning an async accept loop and live sessions.
pub struct MuxServer {
    endpoint: MuxEndpoint,
    state: Arc<ServerState>,
    shutdown_tx: watch::Sender<bool>,
    #[cfg(unix)]
    cleanup_unix_path: Option<PathBuf>,
}

impl MuxServer {
    /// Binds and starts a production `portable-pty`-backed [`MuxServer`] on `endpoint`.
    pub async fn bind(
        endpoint: MuxEndpoint,
        config: MuxServerConfig,
    ) -> Result<Self, MuxDaemonError> {
        Self::bind_with_factory(endpoint, config, Arc::new(PortablePtyFactory)).await
    }

    /// Binds and starts a [`MuxServer`] with a custom [`MuxSessionFactory`].
    pub async fn bind_with_factory(
        endpoint: MuxEndpoint,
        config: MuxServerConfig,
        factory: Arc<dyn MuxSessionFactory>,
    ) -> Result<Self, MuxDaemonError> {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        match endpoint {
            #[cfg(unix)]
            MuxEndpoint::Unix { path } => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                if path.exists() {
                    let _ = std::fs::remove_file(&path);
                }
                let listener = tokio::net::UnixListener::bind(&path).inspect_err(|err| {
                    tracing::error!(socket = %path.display(), %err, "failed to bind mux unix listener");
                })?;
                tracing::info!(socket = %path.display(), "mux daemon unix listener started");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                }
                let state = Arc::new(ServerState {
                    config,
                    auth_token: None,
                    factory,
                    sessions: RwLock::new(HashMap::new()),
                    next_client_id: AtomicU64::new(1),
                });
                let state_bg = Arc::clone(&state);
                let mut rx = shutdown_rx;
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = rx.changed() => {
                                if *rx.borrow() { break; }
                            }
                            accepted = listener.accept() => {
                                match accepted {
                                    Ok((stream, _)) => {
                                        let st = Arc::clone(&state_bg);
                                        let (r, w) = stream.into_split();
                                        tokio::spawn(handle_client_connection(r, w, st));
                                    }
                                    Err(err) => {
                                        tracing::error!(?err, "mux unix listener accept error; stopping listener");
                                        break;
                                    }
                                }
                            }
                        }
                    }
                });
                Ok(Self {
                    endpoint: MuxEndpoint::Unix { path: path.clone() },
                    state,
                    shutdown_tx,
                    cleanup_unix_path: Some(path),
                })
            }
            MuxEndpoint::Loopback { addr, token } => {
                let listener = TcpListener::bind(addr).await.inspect_err(|err| {
                    tracing::error!(%addr, %err, "failed to bind mux loopback listener");
                })?;
                let bound_addr = listener.local_addr()?;
                tracing::info!(addr = %bound_addr, "mux daemon loopback listener started");
                let state = Arc::new(ServerState {
                    config,
                    auth_token: (!token.is_empty()).then(|| token.clone()),
                    factory,
                    sessions: RwLock::new(HashMap::new()),
                    next_client_id: AtomicU64::new(1),
                });
                let state_bg = Arc::clone(&state);
                let mut rx = shutdown_rx;
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = rx.changed() => {
                                if *rx.borrow() { break; }
                            }
                            accepted = listener.accept() => {
                                match accepted {
                                    Ok((stream, _)) => {
                                        let _ = stream.set_nodelay(true);
                                        let st = Arc::clone(&state_bg);
                                        let (r, w) = stream.into_split();
                                        tokio::spawn(handle_client_connection(r, w, st));
                                    }
                                    Err(err) => {
                                        tracing::error!(?err, "mux loopback listener accept error; stopping listener");
                                        break;
                                    }
                                }
                            }
                        }
                    }
                });
                Ok(Self {
                    endpoint: MuxEndpoint::Loopback {
                        addr: bound_addr,
                        token,
                    },
                    state,
                    shutdown_tx,
                    #[cfg(unix)]
                    cleanup_unix_path: None,
                })
            }
        }
    }

    pub fn endpoint(&self) -> &MuxEndpoint {
        &self.endpoint
    }

    pub fn session_count(&self) -> usize {
        self.state.sessions.read().len()
    }

    pub fn list_sessions(&self) -> Vec<MuxSessionInfo> {
        self.state.list_sessions()
    }

    /// Gracefully stops accepting new clients and terminates all owned sessions.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.state.kill_all_sessions();
        #[cfg(unix)]
        if let Some(ref p) = self.cleanup_unix_path {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for MuxServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn handle_client_connection<R, W>(mut reader: R, mut writer: W, state: Arc<ServerState>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    // Mandatory auth handshake when a token is configured (always true on Windows loopback).
    if let Some(ref expected) = state.auth_token {
        match read_frame(&mut reader).await {
            Ok(MuxProtocolMessage::Authenticate { token })
                if constant_time_eq(token.as_bytes(), expected.as_bytes()) =>
            {
                if write_frame(
                    &mut writer,
                    &MuxProtocolMessage::AuthResult {
                        ok: true,
                        error: None,
                    },
                )
                .await
                .is_err()
                {
                    return;
                }
            }
            Ok(_) => {
                let _ = write_frame(
                    &mut writer,
                    &MuxProtocolMessage::AuthResult {
                        ok: false,
                        error: Some("invalid authentication token".to_string()),
                    },
                )
                .await;
                return;
            }
            Err(_) => return,
        }
    }

    let client_id = state.next_client_id.fetch_add(1, Ordering::Relaxed);
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<MuxProtocolMessage>();

    let writer_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write_frame(&mut writer, &msg).await.is_err() {
                break;
            }
        }
    });

    while let Ok(msg) = read_frame(&mut reader).await {
        match msg {
            MuxProtocolMessage::Authenticate { .. } => {
                let _ = out_tx.send(MuxProtocolMessage::AuthResult {
                    ok: true,
                    error: None,
                });
            }
            MuxProtocolMessage::Ping { seq } => {
                let _ = out_tx.send(MuxProtocolMessage::Pong { seq });
            }
            MuxProtocolMessage::ListSessions => {
                let _ = out_tx.send(MuxProtocolMessage::SessionList {
                    sessions: state.list_sessions(),
                });
            }
            MuxProtocolMessage::CreateSession {
                name,
                program,
                args,
                cwd,
                cols,
                rows,
            } => match state.create_session(name, program, args, cwd, cols, rows) {
                Ok(session) => {
                    let _ = out_tx.send(MuxProtocolMessage::SessionCreated { session });
                }
                Err(message) => {
                    let _ = out_tx.send(MuxProtocolMessage::Error { message });
                }
            },
            MuxProtocolMessage::Attach {
                session_id,
                replay_scrollback,
            } => {
                let maybe_sess = state.sessions.read().get(&session_id).cloned();
                let Some(sess) = maybe_sess else {
                    let _ = out_tx.send(MuxProtocolMessage::Error {
                        message: format!("session '{session_id}' not found"),
                    });
                    continue;
                };
                // Take scrollback snapshot while registering subscriber so no output is dropped.
                let scrollback_bytes = {
                    let sb = sess.scrollback.lock();
                    let mut subs = sess.subscribers.lock();
                    subs.insert(client_id, out_tx.clone());
                    sess.info.write().attached_clients = subs.len();
                    if replay_scrollback {
                        sb.snapshot()
                    } else {
                        Vec::new()
                    }
                };
                let info = sess.info.read().clone();
                let _ = out_tx.send(MuxProtocolMessage::Attached {
                    session: info,
                    scrollback_bytes,
                });
            }
            MuxProtocolMessage::Detach { session_id } => {
                let maybe_sess = state.sessions.read().get(&session_id).cloned();
                if let Some(sess) = maybe_sess {
                    let mut subs = sess.subscribers.lock();
                    subs.remove(&client_id);
                    sess.info.write().attached_clients = subs.len();
                }
                let _ = out_tx.send(MuxProtocolMessage::Detached { session_id });
            }
            MuxProtocolMessage::Input { session_id, data } => {
                let maybe_sess = state.sessions.read().get(&session_id).cloned();
                if let Some(sess) = maybe_sess {
                    if let Err(err) = sess.backend.write(&data) {
                        let _ = out_tx.send(MuxProtocolMessage::Error { message: err });
                    }
                } else {
                    let _ = out_tx.send(MuxProtocolMessage::Error {
                        message: format!("session '{session_id}' not found"),
                    });
                }
            }
            MuxProtocolMessage::Resize {
                session_id,
                cols,
                rows,
            } => {
                let maybe_sess = state.sessions.read().get(&session_id).cloned();
                if let Some(sess) = maybe_sess {
                    if let Err(err) = sess.backend.resize(cols, rows) {
                        let _ = out_tx.send(MuxProtocolMessage::Error { message: err });
                    } else {
                        let mut info = sess.info.write();
                        info.cols = cols.max(2);
                        info.rows = rows.max(1);
                    }
                }
            }
            MuxProtocolMessage::KillSession { session_id } => {
                let removed = state.sessions.write().remove(&session_id);
                if let Some(sess) = removed {
                    sess.backend.kill();
                    let _ = out_tx.send(MuxProtocolMessage::SessionKilled { session_id });
                } else {
                    let _ = out_tx.send(MuxProtocolMessage::Error {
                        message: format!("session '{session_id}' not found"),
                    });
                }
            }
            _ => {}
        }
    }

    // Client disconnected — detach cleanly WITHOUT killing persistent sessions!
    state.detach_client_from_all(client_id);
    drop(out_tx);
    let _ = writer_task.await;
}

/// Asynchronous output/exit event pushed by [`MuxServer`] to an attached [`MuxClient`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MuxClientEvent {
    Output {
        session_id: String,
        data: Vec<u8>,
    },
    SessionExited {
        session_id: String,
        exit_code: Option<i32>,
    },
}

enum ClientWriter {
    Tcp(tokio::net::tcp::OwnedWriteHalf),
    #[cfg(unix)]
    Unix(tokio::net::unix::OwnedWriteHalf),
}

impl ClientWriter {
    async fn send(&mut self, msg: &MuxProtocolMessage) -> Result<(), MuxDaemonError> {
        match self {
            Self::Tcp(w) => write_frame(w, msg).await,
            #[cfg(unix)]
            Self::Unix(w) => write_frame(w, msg).await,
        }
    }
}

/// Async IPC client connecting to a running [`MuxServer`] with clean RPC/stream demultiplexing.
pub struct MuxClient {
    writer: AsyncMutex<ClientWriter>,
    rpc_lock: AsyncMutex<()>,
    rpc_rx: AsyncMutex<mpsc::UnboundedReceiver<MuxProtocolMessage>>,
    event_rx: AsyncMutex<mpsc::UnboundedReceiver<MuxClientEvent>>,
}

impl MuxClient {
    /// Connects to `endpoint` and performs authentication automatically when required.
    pub async fn connect(endpoint: &MuxEndpoint) -> Result<Self, MuxDaemonError> {
        let (writer, rpc_rx, event_rx, auth_token) = match endpoint {
            #[cfg(unix)]
            MuxEndpoint::Unix { path } => {
                let stream = tokio::net::UnixStream::connect(path).await?;
                let (r, w) = stream.into_split();
                let (rpc_tx, rpc_rx) = mpsc::unbounded_channel();
                let (ev_tx, ev_rx) = mpsc::unbounded_channel();
                tokio::spawn(client_reader_loop(r, rpc_tx, ev_tx));
                (ClientWriter::Unix(w), rpc_rx, ev_rx, None)
            }
            MuxEndpoint::Loopback { addr, token } => {
                let stream = TcpStream::connect(addr).await?;
                let _ = stream.set_nodelay(true);
                let (r, w) = stream.into_split();
                let (rpc_tx, rpc_rx) = mpsc::unbounded_channel();
                let (ev_tx, ev_rx) = mpsc::unbounded_channel();
                tokio::spawn(client_reader_loop(r, rpc_tx, ev_tx));
                (
                    ClientWriter::Tcp(w),
                    rpc_rx,
                    ev_rx,
                    (!token.is_empty()).then(|| token.clone()),
                )
            }
        };

        let client = Self {
            writer: AsyncMutex::new(writer),
            rpc_lock: AsyncMutex::new(()),
            rpc_rx: AsyncMutex::new(rpc_rx),
            event_rx: AsyncMutex::new(event_rx),
        };

        if let Some(token) = auth_token {
            match client
                .rpc(MuxProtocolMessage::Authenticate { token })
                .await?
            {
                MuxProtocolMessage::AuthResult { ok: true, .. } => {}
                MuxProtocolMessage::AuthResult {
                    ok: false, error, ..
                } => {
                    return Err(MuxDaemonError::AuthFailed(
                        error.unwrap_or_else(|| "rejected".to_string()),
                    ));
                }
                other => {
                    return Err(MuxDaemonError::AuthFailed(format!(
                        "unexpected auth response: {other:?}"
                    )));
                }
            }
        }

        Ok(client)
    }

    async fn send_only(&self, msg: &MuxProtocolMessage) -> Result<(), MuxDaemonError> {
        let mut w = self.writer.lock().await;
        w.send(msg).await
    }

    async fn rpc(&self, msg: MuxProtocolMessage) -> Result<MuxProtocolMessage, MuxDaemonError> {
        let _rpc_guard = self.rpc_lock.lock().await;
        self.send_only(&msg).await?;
        let mut rx = self.rpc_rx.lock().await;
        rx.recv().await.ok_or(MuxDaemonError::Closed)
    }

    pub async fn ping(&self, seq: u64) -> Result<u64, MuxDaemonError> {
        match self.rpc(MuxProtocolMessage::Ping { seq }).await? {
            MuxProtocolMessage::Pong { seq } => Ok(seq),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to Ping: {other:?}"
            ))),
        }
    }

    pub async fn list_sessions(&self) -> Result<Vec<MuxSessionInfo>, MuxDaemonError> {
        match self.rpc(MuxProtocolMessage::ListSessions).await? {
            MuxProtocolMessage::SessionList { sessions } => Ok(sessions),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to ListSessions: {other:?}"
            ))),
        }
    }

    pub async fn create_session(
        &self,
        name: Option<String>,
        program: Option<String>,
        args: Vec<String>,
        cwd: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<MuxSessionInfo, MuxDaemonError> {
        match self
            .rpc(MuxProtocolMessage::CreateSession {
                name,
                program,
                args,
                cwd,
                cols,
                rows,
            })
            .await?
        {
            MuxProtocolMessage::SessionCreated { session } => Ok(session),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to CreateSession: {other:?}"
            ))),
        }
    }

    pub async fn attach(
        &self,
        session_id: impl Into<String>,
        replay_scrollback: bool,
    ) -> Result<(MuxSessionInfo, Vec<u8>), MuxDaemonError> {
        match self
            .rpc(MuxProtocolMessage::Attach {
                session_id: session_id.into(),
                replay_scrollback,
            })
            .await?
        {
            MuxProtocolMessage::Attached {
                session,
                scrollback_bytes,
            } => Ok((session, scrollback_bytes)),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to Attach: {other:?}"
            ))),
        }
    }

    pub async fn detach(&self, session_id: impl Into<String>) -> Result<(), MuxDaemonError> {
        match self
            .rpc(MuxProtocolMessage::Detach {
                session_id: session_id.into(),
            })
            .await?
        {
            MuxProtocolMessage::Detached { .. } => Ok(()),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to Detach: {other:?}"
            ))),
        }
    }

    pub async fn send_input(
        &self,
        session_id: impl Into<String>,
        data: Vec<u8>,
    ) -> Result<(), MuxDaemonError> {
        self.send_only(&MuxProtocolMessage::Input {
            session_id: session_id.into(),
            data,
        })
        .await
    }

    pub async fn resize(
        &self,
        session_id: impl Into<String>,
        cols: u16,
        rows: u16,
    ) -> Result<(), MuxDaemonError> {
        self.send_only(&MuxProtocolMessage::Resize {
            session_id: session_id.into(),
            cols,
            rows,
        })
        .await
    }

    pub async fn kill_session(&self, session_id: impl Into<String>) -> Result<(), MuxDaemonError> {
        match self
            .rpc(MuxProtocolMessage::KillSession {
                session_id: session_id.into(),
            })
            .await?
        {
            MuxProtocolMessage::SessionKilled { .. } => Ok(()),
            MuxProtocolMessage::Error { message } => Err(MuxDaemonError::ServerError(message)),
            other => Err(MuxDaemonError::ServerError(format!(
                "unexpected reply to KillSession: {other:?}"
            ))),
        }
    }

    /// Awaits the next asynchronous [`MuxClientEvent`] (`Output` or `SessionExited`).
    pub async fn recv_event(&self) -> Option<MuxClientEvent> {
        self.event_rx.lock().await.recv().await
    }
}

async fn client_reader_loop<R: AsyncRead + Unpin>(
    mut reader: R,
    rpc_tx: mpsc::UnboundedSender<MuxProtocolMessage>,
    ev_tx: mpsc::UnboundedSender<MuxClientEvent>,
) {
    while let Ok(msg) = read_frame(&mut reader).await {
        match msg {
            MuxProtocolMessage::Output { session_id, data } => {
                let _ = ev_tx.send(MuxClientEvent::Output { session_id, data });
            }
            MuxProtocolMessage::SessionExited {
                session_id,
                exit_code,
            } => {
                let _ = ev_tx.send(MuxClientEvent::SessionExited {
                    session_id,
                    exit_code,
                });
            }
            other => {
                let _ = rpc_tx.send(other);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn scrollback_ring_buffer_caps_and_preserves_latest_bytes() {
        let mut rb = ScrollbackRingBuffer::new(1024);
        rb.push(&vec![b'a'; 800]);
        rb.push(&vec![b'b'; 500]);
        let snap = rb.snapshot();
        assert_eq!(snap.len(), 1024);
        assert_eq!(&snap[..524], &vec![b'a'; 524][..]);
        assert_eq!(&snap[524..], &vec![b'b'; 500][..]);
    }

    #[tokio::test]
    async fn mux_server_multi_client_attach_detach_and_scrollback_replay() {
        let factory = Arc::new(EchoLoopbackFactory {
            initial_banner: Some(b"WELCOME\n".to_vec()),
        });
        let server = MuxServer::bind_with_factory(
            MuxEndpoint::ephemeral_loopback(),
            MuxServerConfig::default(),
            factory,
        )
        .await
        .unwrap();
        let ep = server.endpoint().clone();

        // Wrong token must be rejected cleanly
        match &ep {
            MuxEndpoint::Loopback { addr, .. } => {
                let bad = MuxEndpoint::Loopback {
                    addr: *addr,
                    token: "wrong-token".to_string(),
                };
                let err = MuxClient::connect(&bad).await;
                assert!(matches!(err, Err(MuxDaemonError::AuthFailed(_))));
            }
            #[cfg(unix)]
            MuxEndpoint::Unix { .. } => {}
        }

        // Client 1 creates a session and attaches
        let c1 = MuxClient::connect(&ep).await.unwrap();
        assert_eq!(c1.ping(77).await.unwrap(), 77);
        let created = c1
            .create_session(Some("work".to_string()), None, Vec::new(), None, 100, 30)
            .await
            .unwrap();
        assert_eq!(created.session_id, "work");

        // Allow banner pump to land in scrollback
        tokio::time::sleep(Duration::from_millis(25)).await;

        let (info1, replay1) = c1.attach("work", true).await.unwrap();
        assert_eq!(info1.attached_clients, 1);
        assert_eq!(replay1, b"WELCOME\n");

        // Client 2 attaches simultaneously -> both receive live fan-out
        let c2 = MuxClient::connect(&ep).await.unwrap();
        let (info2, replay2) = c2.attach("work", true).await.unwrap();
        assert_eq!(info2.attached_clients, 2);
        assert_eq!(replay2, b"WELCOME\n");

        c1.send_input("work", b"line-1\n".to_vec()).await.unwrap();
        let ev1 = tokio::time::timeout(Duration::from_secs(2), c1.recv_event())
            .await
            .unwrap()
            .unwrap();
        let ev2 = tokio::time::timeout(Duration::from_secs(2), c2.recv_event())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            ev1,
            MuxClientEvent::Output {
                session_id: "work".to_string(),
                data: b"line-1\n".to_vec(),
            }
        );
        assert_eq!(ev2, ev1);

        // Client 2 detaches; Client 1 keeps writing -> buffered while Client 2 is away
        c2.detach("work").await.unwrap();
        c1.send_input("work", b"while-detached\n".to_vec())
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(2), c1.recv_event())
            .await
            .unwrap()
            .unwrap();

        // Client 1 also detaches; session stays alive on daemon!
        c1.detach("work").await.unwrap();
        let list = c2.list_sessions().await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].alive);
        assert_eq!(list[0].attached_clients, 0);

        // Client 3 re-attaches later and replays full scrollback history!
        let c3 = MuxClient::connect(&ep).await.unwrap();
        let (info3, replay3) = c3.attach("work", true).await.unwrap();
        assert_eq!(info3.attached_clients, 1);
        assert_eq!(replay3, b"WELCOME\nline-1\nwhile-detached\n");

        c3.kill_session("work").await.unwrap();
        assert_eq!(c3.list_sessions().await.unwrap().len(), 0);
        server.shutdown();
    }

    #[tokio::test]
    async fn mux_server_preserves_session_on_abrupt_client_drop_and_supports_resize() {
        let server = MuxServer::bind_with_factory(
            MuxEndpoint::ephemeral_loopback(),
            MuxServerConfig::default(),
            Arc::new(EchoLoopbackFactory::default()),
        )
        .await
        .unwrap();
        let ep = server.endpoint().clone();

        // Descriptor persistence roundtrip
        let desc_path = std::env::temp_dir().join(format!("pawsh-mux-ep-{}.json", Uuid::new_v4()));
        ep.write_descriptor(&desc_path).unwrap();
        assert_eq!(MuxEndpoint::read_descriptor(&desc_path).unwrap(), ep);
        let _ = std::fs::remove_file(&desc_path);

        {
            let c1 = MuxClient::connect(&ep).await.unwrap();
            let _ = c1
                .create_session(Some("persist".to_string()), None, Vec::new(), None, 80, 24)
                .await
                .unwrap();
            let _ = c1.attach("persist", true).await.unwrap();
            c1.resize("persist", 140, 44).await.unwrap();
            c1.send_input("persist", b"before-drop\n".to_vec())
                .await
                .unwrap();
            let _ = tokio::time::timeout(Duration::from_secs(2), c1.recv_event())
                .await
                .unwrap();
            // Drop c1 abruptly WITHOUT calling detach!
        }

        tokio::time::sleep(Duration::from_millis(30)).await;
        let c2 = MuxClient::connect(&ep).await.unwrap();
        let list = c2.list_sessions().await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].alive);
        assert_eq!(list[0].cols, 140);
        assert_eq!(list[0].rows, 44);
        assert_eq!(list[0].attached_clients, 0);

        let (_, replay) = c2.attach("persist", true).await.unwrap();
        assert_eq!(replay, b"before-drop\n");
        server.shutdown();
    }
}
