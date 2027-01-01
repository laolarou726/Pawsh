//! Transport providers (`tmux-cc://` and `mux://`), URI parsers, configuration model, and
//! [`QuickConnectProvider`] for `pawsh.mux`.

use crate::daemon::{
    DEFAULT_SCROLLBACK_BYTES, MuxClient, MuxClientEvent, MuxEndpoint, MuxServer, MuxServerConfig,
};
use crate::i18n::MuxKey;
use crate::plugin::{MuxSessionRuntimeInfo, MuxSharedState};
use crate::tmux_adapter::{NativeMuxSyncEvent, TmuxControlAdapter};
use crate::{SCHEME_MUX, SCHEME_TMUX_CC};
use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionState, ConnectionTechDetail,
    DEFAULT_OUTPUT_CHANNEL_CAPACITY, SessionConnectionInfo, SessionControlEvent, SessionId,
    SessionNotice, SessionTarget, SessionTransport, SplitDirection, TerminalSize, TransportControl,
    TransportError, TransportPluginEvent, TransportStreams, plan_utf8_pty_locale_env,
};
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider, TransportProvider,
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use tokio::sync::mpsc;

/// Transport control command kind requesting clean detach without killing remote/daemon processes.
pub const CONTROL_MUX_DETACH: &str = "mux.detach";
/// Transport control command kind requesting a new tmux window.
pub const CONTROL_MUX_NEW_WINDOW: &str = "mux.new_window";
/// Transport control command kind requesting a tmux pane split (`SplitDirection`).
pub const CONTROL_MUX_SPLIT: &str = "mux.split";
/// Plugin event kind emitted when `tmux -CC` produces a [`NativeMuxSyncEvent`].
pub const EVENT_TMUX_SYNC: &str = "mux.tmux_sync";

/// Multiplexer transport mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MuxMode {
    #[default]
    TmuxCc,
    PawshMux,
}

impl MuxMode {
    pub const ALL: [Self; 2] = [Self::TmuxCc, Self::PawshMux];

    pub const fn message_key(self) -> MuxKey {
        match self {
            Self::TmuxCc => MuxKey::ModeTmuxCc,
            Self::PawshMux => MuxKey::ModePawshMux,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Persisted configuration for `pawsh.mux`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MuxPluginConfig {
    pub tmux_binary: String,
    pub ssh_binary: String,
    pub native_layout_sync: bool,
    pub scrollback_bytes: usize,
    pub default_endpoint: Option<MuxEndpoint>,
    pub saved_profiles: Vec<MuxSavedProfile>,
}

impl Default for MuxPluginConfig {
    fn default() -> Self {
        Self {
            tmux_binary: "tmux".to_string(),
            ssh_binary: "ssh".to_string(),
            native_layout_sync: true,
            scrollback_bytes: DEFAULT_SCROLLBACK_BYTES,
            default_endpoint: None,
            saved_profiles: Vec::new(),
        }
    }
}

impl MuxPluginConfig {
    pub fn from_toml(val: Option<&toml::Value>) -> Self {
        let mut cfg = val
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    pub fn normalize(&mut self) {
        if self.tmux_binary.trim().is_empty() {
            self.tmux_binary = "tmux".to_string();
        }
        if self.ssh_binary.trim().is_empty() {
            self.ssh_binary = "ssh".to_string();
        }
        self.scrollback_bytes = self.scrollback_bytes.clamp(16 * 1024, 4 * 1024 * 1024);
    }
}

/// Saved quick-connect mux profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxSavedProfile {
    pub id: String,
    pub name: String,
    pub mode: MuxMode,
    pub session_name: String,
    #[serde(default)]
    pub ssh_host: Option<String>,
    #[serde(default)]
    pub endpoint: Option<MuxEndpoint>,
}

/// Target payload for `tmux-cc://` sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TmuxCcTarget {
    pub session_name: String,
    #[serde(default)]
    pub ssh_host: Option<String>,
    #[serde(default)]
    pub ssh_port: Option<u16>,
    #[serde(default)]
    pub create_if_missing: bool,
}

impl TmuxCcTarget {
    pub fn local(session_name: impl Into<String>) -> Self {
        Self {
            session_name: session_name.into(),
            ssh_host: None,
            ssh_port: None,
            create_if_missing: true,
        }
    }

    pub fn to_session_target(&self) -> SessionTarget {
        let subtitle = match &self.ssh_host {
            Some(host) => format!("tmux -CC · {host}/{}", self.session_name),
            None => format!("tmux -CC · {}", self.session_name),
        };
        let mut target =
            SessionTarget::custom(SCHEME_TMUX_CC, format!("tmux: {}", self.session_name), self)
                .unwrap_or_else(|_| SessionTarget::local_default());
        target.subtitle = Some(subtitle);
        target.icon_path = Some("icons/layout-grid.svg".to_string());
        target
    }

    /// Builds safe argv `(program, args)` for spawning `tmux -u -CC` locally or over SSH.
    pub fn build_command(&self, cfg: &MuxPluginConfig) -> (String, Vec<String>) {
        let session = sanitize_session_name(&self.session_name);
        if let Some(ref host) = self.ssh_host
            && !host.trim().is_empty()
        {
            let mut args = vec![
                "-t".to_string(),
                "-o".to_string(),
                "SendEnv=LANG".to_string(),
                "-o".to_string(),
                "SendEnv=LC_*".to_string(),
                "-o".to_string(),
                "SendEnv=LESSCHARSET".to_string(),
                "-o".to_string(),
                "SendEnv=COLORTERM".to_string(),
            ];
            if let Some(port) = self.ssh_port {
                args.push("-p".to_string());
                args.push(port.to_string());
            }
            args.push(host.trim().to_string());
            args.push(cfg.tmux_binary.clone());
            args.push("-u".to_string());
            args.push("-CC".to_string());
            if self.create_if_missing {
                args.push("new-session".to_string());
                args.push("-A".to_string());
                args.push("-s".to_string());
            } else {
                args.push("attach-session".to_string());
                args.push("-t".to_string());
            }
            args.push(session);
            (cfg.ssh_binary.clone(), args)
        } else {
            let mut args = vec!["-u".to_string(), "-CC".to_string()];
            if self.create_if_missing {
                args.push("new-session".to_string());
                args.push("-A".to_string());
                args.push("-s".to_string());
            } else {
                args.push("attach-session".to_string());
                args.push("-t".to_string());
            }
            args.push(session);
            (cfg.tmux_binary.clone(), args)
        }
    }
}

/// Target payload for headless persistent `mux://` (`pawsh-mux-server`) sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PawshMuxTarget {
    pub session_name: String,
    #[serde(default)]
    pub endpoint: Option<MuxEndpoint>,
    #[serde(default)]
    pub program: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "default_true")]
    pub replay_scrollback: bool,
}

const fn default_true() -> bool {
    true
}

impl PawshMuxTarget {
    pub fn new(session_name: impl Into<String>) -> Self {
        Self {
            session_name: session_name.into(),
            endpoint: None,
            program: None,
            args: Vec::new(),
            cwd: None,
            replay_scrollback: true,
        }
    }

    pub fn to_session_target(&self) -> SessionTarget {
        let subtitle = match &self.endpoint {
            Some(ep) => format!("mux · {} @ {}", self.session_name, ep.display_address()),
            None => format!("mux · {} (local daemon)", self.session_name),
        };
        let mut target =
            SessionTarget::custom(SCHEME_MUX, format!("mux: {}", self.session_name), self)
                .unwrap_or_else(|_| SessionTarget::local_default());
        target.subtitle = Some(subtitle);
        target.icon_path = Some("icons/layout-grid.svg".to_string());
        target
    }
}

/// Validates a mux/tmux session name (alphanumeric plus `.`, `_`, `-`, `:`).
pub fn is_valid_session_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 96
        && !trimmed.starts_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
}

fn sanitize_session_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
        .collect();
    if cleaned.is_empty() {
        "main".to_string()
    } else {
        cleaned
    }
}

/// Parses `tmux-cc://[ssh/[user@]host[:port]/]<session>` into a [`TmuxCcTarget`].
pub fn parse_tmux_cc_uri(raw: &str) -> Option<TmuxCcTarget> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("tmux-cc://")
        .or_else(|| trimmed.strip_prefix("TMUX-CC://"))?;
    let rest = rest.trim_matches('/');
    if rest.is_empty() {
        return Some(TmuxCcTarget::local("main"));
    }
    if let Some(ssh_rest) = rest.strip_prefix("ssh/") {
        let mut parts = ssh_rest.splitn(2, '/');
        let host_port = parts.next()?.trim();
        let session = parts.next().map_or("main", str::trim);
        if host_port.is_empty() {
            return None;
        }
        let (host, port) = split_optional_port(host_port);
        if host.is_empty() || !is_valid_session_name(session) {
            return None;
        }
        Some(TmuxCcTarget {
            session_name: session.to_string(),
            ssh_host: Some(host.to_string()),
            ssh_port: port,
            create_if_missing: true,
        })
    } else {
        if !is_valid_session_name(rest) {
            return None;
        }
        Some(TmuxCcTarget::local(rest))
    }
}

/// Parses `mux://[<host:port>/]<session>[?token=<hex>]` into a [`PawshMuxTarget`].
pub fn parse_mux_uri(raw: &str) -> Option<PawshMuxTarget> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("mux://")
        .or_else(|| trimmed.strip_prefix("MUX://"))?;
    let (path_part, query_part) = match rest.split_once('?') {
        Some((p, q)) => (p.trim_matches('/'), Some(q)),
        None => (rest.trim_matches('/'), None),
    };
    let mut token = String::new();
    if let Some(q) = query_part {
        for kv in q.split('&') {
            if let Some((k, v)) = kv.split_once('=')
                && k == "token"
            {
                token = v.to_string();
            }
        }
    }

    if path_part.is_empty() {
        return Some(PawshMuxTarget::new("main"));
    }

    if let Some((addr_str, sess)) = path_part.split_once('/')
        && let Ok(addr) = addr_str.parse::<SocketAddr>()
    {
        let sess_name = if sess.is_empty() { "main" } else { sess };
        if !is_valid_session_name(sess_name) {
            return None;
        }
        return Some(PawshMuxTarget {
            session_name: sess_name.to_string(),
            endpoint: Some(MuxEndpoint::Loopback { addr, token }),
            program: None,
            args: Vec::new(),
            cwd: None,
            replay_scrollback: true,
        });
    }

    if !is_valid_session_name(path_part) {
        return None;
    }
    Some(PawshMuxTarget::new(path_part))
}

fn split_optional_port(host_port: &str) -> (&str, Option<u16>) {
    if let Some(idx) = host_port.rfind(':')
        && let Ok(port) = host_port[idx + 1..].parse::<u16>()
        && port > 0
    {
        return (&host_port[..idx], Some(port));
    }
    (host_port, None)
}

// ---------------------------------------------------------------------------
// `tmux-cc://` SessionTransport & TransportProvider
// ---------------------------------------------------------------------------

/// PTY-backed `tmux -CC` control-mode [`SessionTransport`] translating Pawsh I/O through
/// [`TmuxControlAdapter`].
pub struct TmuxCcTransport {
    session_id: SessionId,
    target: SessionTarget,
    spec: TmuxCcTarget,
    program: String,
    args: Vec<String>,
    shared: Arc<RwLock<MuxSharedState>>,
    adapter: Arc<Mutex<TmuxControlAdapter>>,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    write_tx: Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
    control_tx: Mutex<Option<mpsc::UnboundedSender<SessionControlEvent>>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    started: AtomicBool,
    closed: Arc<AtomicBool>,
}

impl TmuxCcTransport {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        spec: TmuxCcTarget,
        config: &MuxPluginConfig,
        shared: Arc<RwLock<MuxSharedState>>,
    ) -> Self {
        let (program, args) = spec.build_command(config);
        Self {
            session_id,
            target,
            spec,
            program,
            args,
            shared,
            adapter: Arc::new(Mutex::new(TmuxControlAdapter::new())),
            master: Mutex::new(None),
            write_tx: Mutex::new(None),
            control_tx: Mutex::new(None),
            child: Arc::new(Mutex::new(None)),
            started: AtomicBool::new(false),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn flush_adapter_commands(&self) -> Result<(), TransportError> {
        let wire = self.adapter.lock().take_outgoing_wire_bytes();
        if wire.is_empty() {
            return Ok(());
        }
        let tx = self.write_tx.lock().clone().ok_or(TransportError::Closed)?;
        tx.try_send(wire).map_err(|_| TransportError::Closed)
    }

    fn publish_runtime_info(&self) {
        let ad = self.adapter.lock();
        let name = if ad.session_name().is_empty() {
            self.spec.session_name.clone()
        } else {
            ad.session_name().to_string()
        };
        let info = MuxSessionRuntimeInfo {
            session_id: self.session_id,
            mode: MuxMode::TmuxCc,
            mux_session_name: name,
            window_count: ad.window_count().max(1),
            pane_count: ad.pane_count().max(1),
            attached_clients: 1,
            paused: ad.paused_count() > 0,
        };
        self.shared
            .write()
            .active_sessions
            .insert(self.session_id, info);
    }
}

#[async_trait]
impl SessionTransport for TmuxCcTransport {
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
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(TransportError::Other(
                "tmux-cc transport already started".to_string(),
            ));
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: initial_size.rows.max(1),
                cols: initial_size.cols.max(2),
                pixel_width: initial_size.pixel_width(),
                pixel_height: initial_size.pixel_height(),
            })
            .map_err(|e| {
                self.started.store(false, Ordering::Release);
                TransportError::Other(format!("failed to open tmux -CC PTY: {e}"))
            })?;

        let mut cmd = CommandBuilder::new(&self.program);
        cmd.args(&self.args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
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

        let child = pair.slave.spawn_command(cmd).map_err(|e| {
            self.started.store(false, Ordering::Release);
            TransportError::ConnectionFailed(format!("failed to spawn '{}': {e}", self.program))
        })?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| TransportError::Other(format!("clone PTY reader: {e}")))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| TransportError::Other(format!("take PTY writer: {e}")))?;

        let (write_tx, write_rx) = std_mpsc::sync_channel::<Vec<u8>>(256);
        let closed_wr = Arc::clone(&self.closed);
        std::thread::Builder::new()
            .name(format!("pawsh-tmux-wr-{}", self.session_id))
            .spawn(move || {
                while let Ok(chunk) = write_rx.recv() {
                    if writer
                        .write_all(&chunk)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                    if closed_wr.load(Ordering::Acquire) {
                        break;
                    }
                }
            })
            .map_err(|e| TransportError::Other(format!("spawn writer thread: {e}")))?;

        *self.master.lock() = Some(pair.master);
        *self.write_tx.lock() = Some(write_tx);
        *self.child.lock() = Some(child);
        self.closed.store(false, Ordering::Release);

        // Queue initial client dimensions + window list sync.
        {
            let mut ad = self.adapter.lock();
            ad.resize_client(initial_size.cols, initial_size.rows);
            ad.list_windows();
        }
        let _ = self.flush_adapter_commands();
        self.publish_runtime_info();

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        *self.control_tx.lock() = Some(control_tx.clone());
        tracing::info!(
            session_id = %self.session_id,
            tmux_session = %self.spec.session_name,
            "tmux mux session connected"
        );
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let is_remote = self.spec.ssh_host.is_some();
        let conn_info = SessionConnectionInfo {
            protocol: "tmux -CC".to_string(),
            endpoint: self.spec.session_name.clone(),
            security_level: if is_remote {
                ConnectionSecurityLevel::Modern
            } else {
                ConnectionSecurityLevel::Local
            },
            key_exchange: Some(if is_remote { "SSH" } else { "Control Mode" }.to_string()),
            cipher: None,
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "tmux -CC"),
                ConnectionTechDetail::mono(
                    ConnectionDetailKind::SessionName,
                    self.spec.session_name.clone(),
                ),
                ConnectionTechDetail::text(
                    ConnectionDetailKind::Transport,
                    if is_remote { "Remote SSH" } else { "Local" },
                ),
            ],
        };
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(SCHEME_TMUX_CC, self.session_id),
        ));

        let sid = self.session_id;
        let adapter = Arc::clone(&self.adapter);
        let shared = Arc::clone(&self.shared);
        let child_arc = Arc::clone(&self.child);
        let closed_rd = Arc::clone(&self.closed);
        let default_name = self.spec.session_name.clone();

        std::thread::Builder::new()
            .name(format!("pawsh-tmux-rd-{sid}"))
            .spawn(move || {
                let mut buf = vec![0u8; 32 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let sync_events = adapter.lock().feed_bytes(&buf[..n]);
                            for ev in sync_events {
                                if let NativeMuxSyncEvent::PaneOutput { ref data, .. } = ev
                                    && !data.is_empty()
                                    && output_tx.blocking_send(Bytes::from(data.clone())).is_err()
                                {
                                    break;
                                }
                                let _ = control_tx.send(SessionControlEvent::PluginEvent(
                                    TransportPluginEvent::new(
                                        SCHEME_TMUX_CC,
                                        sid,
                                        EVENT_TMUX_SYNC,
                                        ev,
                                    ),
                                ));
                            }
                            let ad = adapter.lock();
                            let name = if ad.session_name().is_empty() {
                                default_name.clone()
                            } else {
                                ad.session_name().to_string()
                            };
                            shared.write().active_sessions.insert(
                                sid,
                                MuxSessionRuntimeInfo {
                                    session_id: sid,
                                    mode: MuxMode::TmuxCc,
                                    mux_session_name: name,
                                    window_count: ad.window_count().max(1),
                                    pane_count: ad.pane_count().max(1),
                                    attached_clients: 1,
                                    paused: ad.paused_count() > 0,
                                },
                            );
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }

                closed_rd.store(true, Ordering::Release);
                shared.write().active_sessions.remove(&sid);
                let exit_code = child_arc
                    .lock()
                    .take()
                    .and_then(|mut c| c.wait().ok())
                    .map(|st| st.exit_code().cast_signed());
                let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
                let _ = control_tx.send(SessionControlEvent::StateChanged(
                    ConnectionState::Disconnected { reason: None },
                ));
            })
            .map_err(|e| TransportError::Other(format!("spawn reader thread: {e}")))?;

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
        self.adapter.lock().send_keys_active(data);
        self.flush_adapter_commands()
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        if let Some(master) = self.master.lock().as_ref() {
            let _ = master.resize(PtySize {
                rows: size.rows.max(1),
                cols: size.cols.max(2),
                pixel_width: size.pixel_width(),
                pixel_height: size.pixel_height(),
            });
        }
        self.adapter.lock().resize_client(size.cols, size.rows);
        self.flush_adapter_commands()
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.adapter.lock().detach();
        let _ = self.flush_adapter_commands();
        self.closed.store(true, Ordering::Release);
        self.shared.write().active_sessions.remove(&self.session_id);
        let _ = self.write_tx.lock().take();
        let _ = self.master.lock().take();
        let child = self.child.lock().take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        match control.kind {
            CONTROL_MUX_DETACH => {
                self.adapter.lock().detach();
                self.flush_adapter_commands()?;
                if let Some(tx) = self.control_tx.lock().as_ref() {
                    let _ = tx.send(SessionControlEvent::Notice(SessionNotice::info(
                        "Detaching tmux -CC session…",
                        2000,
                    )));
                }
                Ok(())
            }
            CONTROL_MUX_NEW_WINDOW => {
                let name = control.downcast_ref::<String>().map(String::as_str);
                self.adapter.lock().new_window(name);
                self.flush_adapter_commands()
            }
            CONTROL_MUX_SPLIT => {
                let dir = control
                    .downcast_ref::<SplitDirection>()
                    .copied()
                    .unwrap_or(SplitDirection::Horizontal);
                let mut ad = self.adapter.lock();
                let pane = ad
                    .active_pane()
                    .unwrap_or(crate::tmux_protocol::TmuxPaneId(0));
                ad.split_pane(pane, dir);
                drop(ad);
                self.flush_adapter_commands()
            }
            _ => Err(TransportError::Unsupported(format!(
                "unsupported tmux-cc control '{}'",
                control.kind
            ))),
        }
    }
}

/// [`TransportProvider`] handling `"tmux-cc"` (`tmux-cc://...`).
pub struct TmuxCcTransportProvider {
    shared: Arc<RwLock<MuxSharedState>>,
}

impl TmuxCcTransportProvider {
    pub fn new(shared: Arc<RwLock<MuxSharedState>>) -> Self {
        Self { shared }
    }
}

#[async_trait]
impl TransportProvider for TmuxCcTransportProvider {
    fn scheme(&self) -> &'static str {
        SCHEME_TMUX_CC
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let spec: TmuxCcTarget = target
            .decode_payload()
            .map_err(|e| TransportError::Other(format!("invalid tmux-cc payload: {e}")))?;
        let cfg = self.shared.read().config.clone();
        Ok(Box::new(TmuxCcTransport::new(
            session_id,
            target.clone(),
            spec,
            &cfg,
            Arc::clone(&self.shared),
        )))
    }
}

// ---------------------------------------------------------------------------
// `mux://` SessionTransport & TransportProvider (`pawsh-mux-server`)
// ---------------------------------------------------------------------------

/// Client [`SessionTransport`] attaching to a persistent `pawsh-mux-server` session over local
/// IPC with automatic scrollback replay and non-destructive detach.
pub struct PawshMuxTransport {
    session_id: SessionId,
    target: SessionTarget,
    spec: PawshMuxTarget,
    shared: Arc<RwLock<MuxSharedState>>,
    client: Mutex<Option<Arc<MuxClient>>>,
    control_tx: Mutex<Option<mpsc::UnboundedSender<SessionControlEvent>>>,
    closed: Arc<AtomicBool>,
}

impl PawshMuxTransport {
    pub fn new(
        session_id: SessionId,
        target: SessionTarget,
        spec: PawshMuxTarget,
        shared: Arc<RwLock<MuxSharedState>>,
    ) -> Self {
        Self {
            session_id,
            target,
            spec,
            shared,
            client: Mutex::new(None),
            control_tx: Mutex::new(None),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    async fn resolve_endpoint(&self) -> Result<MuxEndpoint, TransportError> {
        if let Some(ref ep) = self.spec.endpoint {
            return Ok(ep.clone());
        }
        if let Some(ref ep) = self.shared.read().config.default_endpoint {
            return Ok(ep.clone());
        }
        if let Some(ref srv) = self.shared.read().embedded_server {
            return Ok(srv.endpoint().clone());
        }

        let scrollback_bytes = self.shared.read().config.scrollback_bytes;
        let server = MuxServer::bind(
            MuxEndpoint::ephemeral_loopback(),
            MuxServerConfig {
                scrollback_bytes,
                ..MuxServerConfig::default()
            },
        )
        .await
        .map_err(|e| {
            TransportError::ConnectionFailed(format!("failed to start local mux daemon: {e}"))
        })?;
        let ep = server.endpoint().clone();
        self.shared.write().embedded_server = Some(Arc::new(server));
        Ok(ep)
    }
}

#[async_trait]
impl SessionTransport for PawshMuxTransport {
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
        let ep = self.resolve_endpoint().await?;
        let client =
            Arc::new(MuxClient::connect(&ep).await.map_err(|e| {
                TransportError::ConnectionFailed(format!("mux connect failed: {e}"))
            })?);

        let mux_name = sanitize_session_name(&self.spec.session_name);
        let existing = client
            .list_sessions()
            .await
            .map_err(|e| TransportError::Other(e.to_string()))?;
        if !existing.iter().any(|s| s.session_id == mux_name && s.alive) {
            let _ = client
                .create_session(
                    Some(mux_name.clone()),
                    self.spec.program.clone(),
                    self.spec.args.clone(),
                    self.spec.cwd.clone(),
                    initial_size.cols,
                    initial_size.rows,
                )
                .await
                .map_err(|e| TransportError::Other(format!("mux create session failed: {e}")))?;
        }

        let (info, replay) = client
            .attach(mux_name.clone(), self.spec.replay_scrollback)
            .await
            .map_err(|e| TransportError::Other(format!("mux attach failed: {e}")))?;

        *self.client.lock() = Some(Arc::clone(&client));
        self.closed.store(false, Ordering::Release);

        self.shared.write().active_sessions.insert(
            self.session_id,
            MuxSessionRuntimeInfo {
                session_id: self.session_id,
                mode: MuxMode::PawshMux,
                mux_session_name: info.name.clone(),
                window_count: 1,
                pane_count: 1,
                attached_clients: info.attached_clients,
                paused: false,
            },
        );

        let (output_tx, output_rx) = mpsc::channel::<Bytes>(DEFAULT_OUTPUT_CHANNEL_CAPACITY);
        let (control_tx, control_rx) = mpsc::unbounded_channel::<SessionControlEvent>();
        *self.control_tx.lock() = Some(control_tx.clone());
        tracing::info!(session_id = %self.session_id, "mux daemon session connected");
        let _ = control_tx.send(SessionControlEvent::StateChanged(
            ConnectionState::Connected,
        ));
        let conn_info = SessionConnectionInfo {
            protocol: "Pawsh Mux".to_string(),
            endpoint: info.name.clone(),
            security_level: ConnectionSecurityLevel::Local,
            key_exchange: Some("Local Daemon".to_string()),
            cipher: None,
            mac: None,
            is_aead: false,
            host_key: None,
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "Pawsh Mux"),
                ConnectionTechDetail::mono(ConnectionDetailKind::SessionName, info.name.clone()),
                ConnectionTechDetail::text(ConnectionDetailKind::Transport, "Local"),
            ],
        };
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            conn_info.into_plugin_event(SCHEME_MUX, self.session_id),
        ));

        if !replay.is_empty() {
            let _ = output_tx.send(Bytes::from(replay)).await;
        }

        let sid = self.session_id;
        let shared = Arc::clone(&self.shared);
        let closed_bg = Arc::clone(&self.closed);
        tokio::spawn(async move {
            while let Some(ev) = client.recv_event().await {
                match ev {
                    MuxClientEvent::Output { data, .. } => {
                        if !data.is_empty() && output_tx.send(Bytes::from(data)).await.is_err() {
                            break;
                        }
                    }
                    MuxClientEvent::SessionExited { exit_code, .. } => {
                        let _ = control_tx.send(SessionControlEvent::Exited { code: exit_code });
                        break;
                    }
                }
            }
            closed_bg.store(true, Ordering::Release);
            shared.write().active_sessions.remove(&sid);
            let _ = control_tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Disconnected { reason: None },
            ));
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
        let client = self.client.lock().clone().ok_or(TransportError::Closed)?;
        client
            .send_input(
                sanitize_session_name(&self.spec.session_name),
                data.to_vec(),
            )
            .await
            .map_err(|e| TransportError::Other(e.to_string()))
    }

    async fn resize(&self, size: TerminalSize) -> Result<(), TransportError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        let client = self.client.lock().clone().ok_or(TransportError::Closed)?;
        client
            .resize(
                sanitize_session_name(&self.spec.session_name),
                size.cols,
                size.rows,
            )
            .await
            .map_err(|e| TransportError::Other(e.to_string()))
    }

    async fn close(&self) -> Result<(), TransportError> {
        self.closed.store(true, Ordering::Release);
        self.shared.write().active_sessions.remove(&self.session_id);
        let client = self.client.lock().take();
        if let Some(client) = client {
            // Detach cleanly so persistent daemon session survives!
            let _ = client
                .detach(sanitize_session_name(&self.spec.session_name))
                .await;
        }
        Ok(())
    }

    fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
        if control.kind == CONTROL_MUX_DETACH {
            let client = self.client.lock().clone();
            if let Some(client) = client {
                let name = sanitize_session_name(&self.spec.session_name);
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        let _ = client.detach(name).await;
                    });
                }
            }
            if let Some(tx) = self.control_tx.lock().as_ref() {
                let _ = tx.send(SessionControlEvent::Notice(SessionNotice::info(
                    "Detached from persistent Pawsh Mux session",
                    2000,
                )));
            }
            return Ok(());
        }
        Err(TransportError::Unsupported(format!(
            "unsupported mux control '{}'",
            control.kind
        )))
    }
}

/// [`TransportProvider`] handling `"mux"` (`mux://...`).
pub struct PawshMuxTransportProvider {
    shared: Arc<RwLock<MuxSharedState>>,
}

impl PawshMuxTransportProvider {
    pub fn new(shared: Arc<RwLock<MuxSharedState>>) -> Self {
        Self { shared }
    }
}

#[async_trait]
impl TransportProvider for PawshMuxTransportProvider {
    fn scheme(&self) -> &'static str {
        SCHEME_MUX
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let spec: PawshMuxTarget = target
            .decode_payload()
            .map_err(|e| TransportError::Other(format!("invalid mux payload: {e}")))?;
        Ok(Box::new(PawshMuxTransport::new(
            session_id,
            target.clone(),
            spec,
            Arc::clone(&self.shared),
        )))
    }
}

// ---------------------------------------------------------------------------
// QuickConnectProvider (`tmux-cc://` & `mux://`)
// ---------------------------------------------------------------------------

/// Quick-connect provider surfacing direct `tmux-cc://` / `mux://` targets and saved/live
/// multiplexer sessions in Pawsh's Command Palette.
pub struct MuxQuickConnectProvider {
    shared: Arc<RwLock<MuxSharedState>>,
}

impl MuxQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<MuxSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for MuxQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        crate::PLUGIN_ID
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: crate::PLUGIN_ID.to_string(),
            display_name: MuxKey::PanelTitle.key().to_string(),
            short_name: MuxKey::SidebarShortName.key().to_string(),
            icon_path: Some("icons/layout-grid.svg".to_string()),
            transport_schemes: vec![SCHEME_TMUX_CC.to_string(), SCHEME_MUX.to_string()],
            primary_create_command: Some(CommandId::new(crate::CMD_OPEN_PANEL)),
            refresh_command: None,
            priority: 60,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![ConnectionCreateAction {
            id: crate::CMD_OPEN_PANEL.to_string(),
            label: MuxKey::MenuNewMux.key().to_string(),
            description: Some(MuxKey::MenuNewMuxDesc.key().to_string()),
            icon_path: Some("icons/layout-grid.svg".to_string()),
            command_id: CommandId::new(crate::CMD_OPEN_PANEL),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⌥X"
                } else {
                    "Ctrl+Alt+X"
                }
                .to_string(),
            ),
            priority: 60,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if let Some(tmux) = parse_tmux_cc_uri(trimmed) {
            let target = tmux.to_session_target();
            return Some(QuickConnectEntry {
                id: format!("direct-tmux-cc:{}", tmux.session_name),
                provider_id: self.provider_id().to_string(),
                title: target.label.clone(),
                subtitle: target.subtitle.clone().unwrap_or_default(),
                badge: Some("tmux -CC".to_string()),
                icon_path: Some("icons/layout-grid.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: true,
                target,
                edit_command: None,
                delete_command: None,
            });
        }
        if let Some(mux) = parse_mux_uri(trimmed) {
            let target = mux.to_session_target();
            return Some(QuickConnectEntry {
                id: format!("direct-mux:{}", mux.session_name),
                provider_id: self.provider_id().to_string(),
                title: target.label.clone(),
                subtitle: target.subtitle.clone().unwrap_or_default(),
                badge: Some("Mux".to_string()),
                icon_path: Some("icons/layout-grid.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: true,
                target,
                edit_command: None,
                delete_command: None,
            });
        }
        None
    }

    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
        let q = query.trim().to_ascii_lowercase();
        let st = self.shared.read();
        let mut entries = Vec::new();

        // Always offer built-in quick defaults when matching `tmux` or `mux`.
        let i18n = pawsh_core::global_i18n().snapshot();
        let default_tmux = TmuxCcTarget::local("main").to_session_target();
        let default_mux = PawshMuxTarget::new("main").to_session_target();
        let builtins = [
            (
                "builtin-tmux-cc-main",
                i18n.msg(MuxKey::QcTmuxMainTitle).into_owned(),
                i18n.msg(MuxKey::QcTmuxMainSubtitle).into_owned(),
                "tmux -CC",
                default_tmux,
            ),
            (
                "builtin-mux-main",
                i18n.msg(MuxKey::QcMuxMainTitle).into_owned(),
                i18n.msg(MuxKey::QcMuxMainSubtitle).into_owned(),
                "Mux",
                default_mux,
            ),
        ];

        for (id, title, subtitle, badge, target) in builtins {
            if q.is_empty()
                || title.to_ascii_lowercase().contains(&q)
                || subtitle.to_ascii_lowercase().contains(&q)
                || badge.to_ascii_lowercase().contains(&q)
            {
                entries.push(QuickConnectEntry {
                    id: id.to_string(),
                    provider_id: self.provider_id().to_string(),
                    title,
                    subtitle,
                    badge: Some(badge.to_string()),
                    icon_path: Some("icons/layout-grid.svg".to_string()),
                    color_tag: None,
                    favorite: false,
                    is_direct: false,
                    target,
                    edit_command: None,
                    delete_command: None,
                });
            }
        }

        for profile in &st.config.saved_profiles {
            if !q.is_empty()
                && !profile.name.to_ascii_lowercase().contains(&q)
                && !profile.session_name.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let (badge, target) = match profile.mode {
                MuxMode::TmuxCc => (
                    "tmux -CC",
                    TmuxCcTarget {
                        session_name: profile.session_name.clone(),
                        ssh_host: profile.ssh_host.clone(),
                        ssh_port: None,
                        create_if_missing: true,
                    }
                    .to_session_target(),
                ),
                MuxMode::PawshMux => (
                    "Mux",
                    PawshMuxTarget {
                        session_name: profile.session_name.clone(),
                        endpoint: profile.endpoint.clone(),
                        program: None,
                        args: Vec::new(),
                        cwd: None,
                        replay_scrollback: true,
                    }
                    .to_session_target(),
                ),
            };
            entries.push(QuickConnectEntry {
                id: format!("saved-mux:{}", profile.id),
                provider_id: self.provider_id().to_string(),
                title: profile.name.clone(),
                subtitle: target.subtitle.clone().unwrap_or_default(),
                badge: Some(badge.to_string()),
                icon_path: Some("icons/layout-grid.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target,
                edit_command: None,
                delete_command: None,
            });
        }

        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_and_ssh_tmux_cc_and_mux_uris() {
        let local = parse_tmux_cc_uri("tmux-cc://dev").unwrap();
        assert_eq!(local.session_name, "dev");
        assert!(local.ssh_host.is_none());

        let remote = parse_tmux_cc_uri("tmux-cc://ssh/ops@10.0.0.5:2222/prod").unwrap();
        assert_eq!(remote.session_name, "prod");
        assert_eq!(remote.ssh_host.as_deref(), Some("ops@10.0.0.5"));
        assert_eq!(remote.ssh_port, Some(2222));

        let mux = parse_mux_uri("mux://127.0.0.1:4555/build?token=abc123").unwrap();
        assert_eq!(mux.session_name, "build");
        assert!(matches!(
            mux.endpoint,
            Some(MuxEndpoint::Loopback { ref token, .. }) if token == "abc123"
        ));

        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let qc = MuxQuickConnectProvider::new(shared);
        assert!(qc.parse_direct_target("tmux-cc://work").is_some());
        assert!(qc.parse_direct_target("mux://work").is_some());
        assert!(qc.parse_direct_target("ssh://host").is_none());
        assert_eq!(qc.search_entries("tmux").len(), 1);
        assert_eq!(qc.search_entries("").len(), 2);

        let meta = qc.provider_meta();
        assert_eq!(meta.provider_id, crate::PLUGIN_ID);
        assert_eq!(meta.transport_schemes, vec!["tmux-cc", "mux"]);
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(crate::CMD_OPEN_PANEL)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = qc.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id.as_str(), crate::CMD_OPEN_PANEL);

        let cfg = MuxPluginConfig::default();
        let (local_prog, local_args) = local.build_command(&cfg);
        assert_eq!(local_prog, "tmux");
        assert_eq!(local_args[0], "-u");
        assert_eq!(local_args[1], "-CC");

        let (remote_prog, remote_args) = remote.build_command(&cfg);
        assert_eq!(remote_prog, "ssh");
        assert!(remote_args.iter().any(|a| a == "SendEnv=LANG"));
        assert!(remote_args.iter().any(|a| a == "SendEnv=LESSCHARSET"));
        assert!(remote_args.windows(2).any(|w| w == ["-u", "-CC"]));
    }

    #[tokio::test]
    async fn pawsh_mux_transport_attaches_streams_and_detaches_without_killing_session() {
        use crate::daemon::EchoLoopbackFactory;
        let server = MuxServer::bind_with_factory(
            MuxEndpoint::ephemeral_loopback(),
            MuxServerConfig::default(),
            Arc::new(EchoLoopbackFactory {
                initial_banner: Some(b"BANNER\n".to_vec()),
            }),
        )
        .await
        .unwrap();
        let ep = server.endpoint().clone();

        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let spec = PawshMuxTarget {
            session_name: "t1".to_string(),
            endpoint: Some(ep.clone()),
            program: None,
            args: Vec::new(),
            cwd: None,
            replay_scrollback: true,
        };
        let target = spec.to_session_target();
        let sid = SessionId::new();
        let mut transport = PawshMuxTransport::new(sid, target, spec, Arc::clone(&shared));
        let mut streams = transport.start(TerminalSize::new(100, 30)).await.unwrap();

        transport.write(b"ping\n").await.unwrap();
        let mut collected = Vec::new();
        while collected.len() < b"BANNER\nping\n".len() {
            let chunk =
                tokio::time::timeout(std::time::Duration::from_secs(2), streams.output_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            collected.extend_from_slice(&chunk);
        }
        assert!(collected.ends_with(b"ping\n"));
        assert!(shared.read().active_sessions.contains_key(&sid));

        transport.close().await.unwrap();
        assert!(!shared.read().active_sessions.contains_key(&sid));
        // Persistent daemon session stays alive after transport close/detach!
        let verify_client = MuxClient::connect(&ep).await.unwrap();
        let list = verify_client.list_sessions().await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].alive);
        server.shutdown();
    }
}
