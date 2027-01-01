//! Reconnect-aware live SSH session sharing (`LiveSshSession`), process-wide/injectable
//! `SshSessionRegistry`, incoming `-R` `RemoteForwardRegistry`, and headless `SshClient::connect`.

use crate::agent::{Fido2Provider, SystemFido2Provider};
use crate::connection_info::SshConnectionInfo;
use crate::credentials::{CredentialPolicy, CredentialStore, SystemCredentialStore};
use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::transport::DEFAULT_CONNECT_TIMEOUT;
use crate::transport::auth::SessionAuthCache;
use crate::transport::channel::{EstablishParams, establish_authenticated_generation};
use crate::transport::handler::PawshClientHandler;
use crate::transport::jump::{JumpHostResolver, ProfileJumpHostResolver};
use crate::transport::x11::X11ForwardingConfig;
use crate::tunnels::TunnelCounters;
use crate::types::{ProfileId, SshProfile};
use bytes::Bytes;
use parking_lot::RwLock;
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use russh::client::Handle;
use russh::{Channel, ChannelMsg, Disconnect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};

/// Local destination registered for an SSH remote port forward (`-R`).
#[derive(Clone)]
pub struct RemoteForwardTarget {
    pub local_host: String,
    pub local_port: u16,
    pub counters: Arc<TunnelCounters>,
    pub cancel_rx: watch::Receiver<bool>,
}

/// Thread-safe routing table mapping `(normalized_remote_bind_host, remote_port)` to local
/// dial targets for server-initiated `forwarded-tcpip` channels (`-R`).
#[derive(Default)]
pub struct RemoteForwardRegistry {
    routes: RwLock<HashMap<(String, u16), RemoteForwardTarget>>,
}

impl RemoteForwardRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_bind_host(host: &str) -> String {
        let trimmed = host.trim().to_ascii_lowercase();
        if trimmed.is_empty() || trimmed == "*" || trimmed == "0.0.0.0" || trimmed == "::" {
            String::new()
        } else if trimmed == "localhost" {
            "127.0.0.1".to_string()
        } else {
            trimmed
        }
    }

    pub fn register(&self, bind_host: &str, bind_port: u16, target: RemoteForwardTarget) {
        let key = (Self::normalize_bind_host(bind_host), bind_port);
        self.routes.write().insert(key, target);
    }

    pub fn unregister(&self, bind_host: &str, bind_port: u16) -> Option<RemoteForwardTarget> {
        let key = (Self::normalize_bind_host(bind_host), bind_port);
        self.routes.write().remove(&key)
    }

    /// Resolves an incoming server `connected_address` + `connected_port`, falling back to
    /// wildcard (`""`) and loopback aliases when servers report `127.0.0.1` vs `localhost` vs `::1`.
    pub fn lookup(
        &self,
        connected_address: &str,
        connected_port: u16,
    ) -> Option<RemoteForwardTarget> {
        let norm = Self::normalize_bind_host(connected_address);
        let guard = self.routes.read();
        if let Some(hit) = guard.get(&(norm.clone(), connected_port)) {
            return Some(hit.clone());
        }
        // Fallback 1: wildcard bind (`""`) registered for this port.
        if !norm.is_empty()
            && let Some(hit) = guard.get(&(String::new(), connected_port))
        {
            return Some(hit.clone());
        }
        // Fallback 2: IPv6 loopback `::1` matching IPv4 loopback `127.0.0.1` (and vice versa).
        if norm == "::1"
            && let Some(hit) = guard.get(&("127.0.0.1".to_string(), connected_port))
        {
            return Some(hit.clone());
        }
        if norm == "127.0.0.1"
            && let Some(hit) = guard.get(&("::1".to_string(), connected_port))
        {
            return Some(hit.clone());
        }
        // Fallback 3: if exactly one route exists for `connected_port`, match it.
        let mut matches = guard.iter().filter(|((_, p), _)| *p == connected_port);
        let first = matches.next();
        if matches.next().is_none() {
            return first.map(|(_, v)| v.clone());
        }
        None
    }

    pub fn clear(&self) {
        self.routes.write().clear();
    }
}

/// Generation-tagged live `russh` client handle plus all ancestor `ProxyJump` handles.
///
/// Intermediate jump handles stay alive for the lifetime of this generation and are torn
/// down cleanly in LIFO order (`target -> hop_N -> ... -> hop_0`).
pub struct SshHandleGeneration {
    pub epoch: u64,
    pub(crate) handle: Arc<Handle<PawshClientHandler>>,
    pub(crate) jump_handles: Vec<Arc<Handle<PawshClientHandler>>>,
    pub(crate) x11_forwarding: Option<Arc<X11ForwardingConfig>>,
    pub(crate) connection_info: Arc<RwLock<Option<SshConnectionInfo>>>,
}

impl SshHandleGeneration {
    pub(crate) fn new(
        epoch: u64,
        handle: Handle<PawshClientHandler>,
        jump_handles: Vec<Handle<PawshClientHandler>>,
        x11_forwarding: Option<Arc<X11ForwardingConfig>>,
        connection_info: Arc<RwLock<Option<SshConnectionInfo>>>,
    ) -> Self {
        Self {
            epoch,
            handle: Arc::new(handle),
            jump_handles: jump_handles.into_iter().map(Arc::new).collect(),
            x11_forwarding,
            connection_info,
        }
    }

    /// Returns the most recently negotiated SSH connection technical info for this generation.
    pub fn connection_info(&self) -> Option<SshConnectionInfo> {
        self.connection_info.read().clone()
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Gracefully disconnects the target SSH handle followed by all jump-host handles in LIFO order.
    pub async fn disconnect_lifo(&self, reason: &str) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, reason, "en")
            .await;
        for jump in self.jump_handles.iter().rev() {
            let _ = jump
                .disconnect(Disconnect::ByApplication, reason, "en")
                .await;
        }
    }
}

/// Marker prefix emitted by [`REMOTE_SHELL_CWD_PROBE_CMD`] so stray remote shell startup
/// banners on stdout can never be misread as a directory path.
pub const REMOTE_SHELL_CWD_MARKER: &str = "__PAWSH_CWD__=";

/// Read-only POSIX `sh` one-shot probe that resolves the live current working directory of the
/// interactive PTY shell sharing this [`LiveSshSession`]'s multiplexed `sshd` connection.
///
/// Works with zero PTY pollution even when the remote shell does not emit OSC 7 and even when the
/// prompt omits full directory paths (e.g. `[root@host log]#` or `$ `):
/// - Linux / Alpine / BusyBox: inspects `/proc/[0-9]*/stat` for the sibling PTY shell (`tty_nr != 0`)
///   under the same `sshd` session ancestor, preferring its foreground process group (`tpgid`) CWD.
/// - macOS / BSD: falls back to `ps` + `lsof -d cwd -Fn` on the sibling PTY process.
/// - Contains no single quotes or `!` characters inside the command body so it runs safely under
///   `bash`, `zsh`, `dash`, `ash`, `fish`, `csh`, and `tcsh` login shells.
pub const REMOTE_SHELL_CWD_PROBE_CMD: &str = r#"sh -c 'PATH="$PATH:/usr/sbin:/sbin"; if [ -r /proc/self/stat ]; then read -r s < /proc/self/stat || exit 1; s=${s##*) }; set -- $s; p1=$2; p2=""; if [ -r "/proc/$p1/stat" ]; then read -r s < "/proc/$p1/stat" && { s=${s##*) }; set -- $s; case "$5" in 0) p2=$2 ;; esac; }; fi; for anc in "$p1" "$p2"; do case "$anc" in ""|0|1) continue ;; esac; for f in /proc/[0-9]*/stat; do [ -r "$f" ] || continue; read -r s < "$f" || continue; pid=${s%% *}; [ "$pid" = "$$" ] && continue; [ "$pid" = "$p1" ] && continue; s=${s##*) }; set -- $s; [ "$2" = "$anc" ] || continue; case "$5" in ""|0) continue ;; esac; d=""; if [ "$6" -gt 0 ] 2>/dev/null; then d=$(readlink "/proc/$6/cwd" 2>/dev/null || (cd "/proc/$6/cwd" 2>/dev/null && pwd -P)); fi; if [ -z "$d" ]; then d=$(readlink "/proc/$pid/cwd" 2>/dev/null || (cd "/proc/$pid/cwd" 2>/dev/null && pwd -P)); fi; if [ -n "$d" ]; then printf "__PAWSH_CWD__=%s\n" "$d"; exit 0; fi; done; done; elif command -v ps >/dev/null 2>&1 && command -v lsof >/dev/null 2>&1; then p1=$(ps -o ppid= -p $$ 2>/dev/null | tr -d " \t\r\n"); p2=""; if [ -n "$p1" ]; then t1=$(ps -o tty= -p "$p1" 2>/dev/null | tr -d " \t\r\n"); case "$t1" in ""|"?"|"??") p2=$(ps -o ppid= -p "$p1" 2>/dev/null | tr -d " \t\r\n") ;; esac; fi; for anc in "$p1" "$p2"; do case "$anc" in ""|0|1) continue ;; esac; hit=$(ps -o pid=,ppid=,tty= -ax 2>/dev/null | while read -r pid ppid tty; do [ "$ppid" = "$anc" ] || continue; [ "$pid" = "$$" ] && continue; [ "$pid" = "$p1" ] && continue; case "$tty" in ""|"?"|"??") continue ;; esac; printf "%s %s\n" "$pid" "$tty"; break; done); if [ -n "$hit" ]; then set -- $hit; spid=$1; stty=$2; fg=$(ps -o pid=,stat= -t "$stty" 2>/dev/null | while read -r pid st; do case "$st" in *+*) printf "%s\n" "$pid"; break ;; esac; done); d=""; if [ -n "$fg" ]; then d=$(lsof -a -p "$fg" -d cwd -Fn 2>/dev/null | sed -n "s/^n//p" | head -n 1); fi; if [ -z "$d" ]; then d=$(lsof -a -p "$spid" -d cwd -Fn 2>/dev/null | sed -n "s/^n//p" | head -n 1); fi; if [ -n "$d" ]; then printf "__PAWSH_CWD__=%s\n" "$d"; exit 0; fi; fi; done; fi'"#;

/// Parses stdout returned by [`REMOTE_SHELL_CWD_PROBE_CMD`] into a validated absolute POSIX path.
pub fn parse_remote_shell_cwd_output(output: &ExecOutput) -> Option<String> {
    if output.exit_status.is_some_and(|code| code != 0) {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut resolved = None;
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let Some(path) = line.strip_prefix(REMOTE_SHELL_CWD_MARKER) else {
            continue;
        };
        if path.is_empty()
            || !path.starts_with('/')
            || path.ends_with(" (deleted)")
            || path.chars().any(char::is_control)
        {
            continue;
        }
        resolved = Some(path.to_string());
    }
    resolved
}

/// Result returned by [`LiveSshSession::exec_oneshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_status: Option<u32>,
}

impl ExecOutput {
    pub fn stdout_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_lossy(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

struct LiveSshSessionInner {
    current: RwLock<Option<Arc<SshHandleGeneration>>>,
    epoch_tx: watch::Sender<u64>,
    remote_forwards: Arc<RemoteForwardRegistry>,
    closed: AtomicBool,
}

/// Shareable, reconnect-aware handle to an authenticated SSH connection.
///
/// Cheaply cloneable (`Arc`), `Send + Sync`, and safe to share concurrently across the
/// interactive PTY, SFTP subsystem, SCP exec transfers, port-forwarding tunnels, and
/// remote telemetry collectors.
#[derive(Clone)]
pub struct LiveSshSession {
    session_id: SessionId,
    profile: Arc<SshProfile>,
    inner: Arc<LiveSshSessionInner>,
}

impl LiveSshSession {
    pub(crate) fn new(
        session_id: SessionId,
        profile: Arc<SshProfile>,
        remote_forwards: Arc<RemoteForwardRegistry>,
    ) -> Self {
        let (epoch_tx, _) = watch::channel(0u64);
        Self {
            session_id,
            profile,
            inner: Arc::new(LiveSshSessionInner {
                current: RwLock::new(None),
                epoch_tx,
                remote_forwards,
                closed: AtomicBool::new(false),
            }),
        }
    }

    /// Creates a detached [`LiveSshSession`] handle with no active network generation yet
    /// (useful for registry/UI integration tests without dialing an SSH server).
    pub fn new_detached(session_id: SessionId, profile: Arc<SshProfile>) -> Self {
        Self::new(session_id, profile, Arc::new(RemoteForwardRegistry::new()))
    }

    #[inline]
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    #[inline]
    pub fn profile(&self) -> &SshProfile {
        &self.profile
    }

    #[inline]
    pub fn profile_arc(&self) -> Arc<SshProfile> {
        Arc::clone(&self.profile)
    }

    #[inline]
    pub fn epoch(&self) -> u64 {
        *self.inner.epoch_tx.borrow()
    }

    /// Subscribes to connection generation changes (`epoch` increments on every silent reconnect).
    pub fn subscribe_epoch(&self) -> watch::Receiver<u64> {
        self.inner.epoch_tx.subscribe()
    }

    /// Returns the shared incoming `-R` forwarding registry bound to this session's `Handler`.
    pub fn remote_forwards(&self) -> &Arc<RemoteForwardRegistry> {
        &self.inner.remote_forwards
    }

    /// Returns the active negotiated SSH cryptographic metadata for this live session, if any.
    pub fn connection_info(&self) -> Option<SshConnectionInfo> {
        self.inner
            .current
            .read()
            .as_ref()
            .and_then(|generation| generation.connection_info())
    }

    /// Returns `true` if a live, open `russh::client::Handle` is currently attached.
    pub fn is_connected(&self) -> bool {
        if self.inner.closed.load(Ordering::Acquire) {
            return false;
        }
        self.inner
            .current
            .read()
            .as_ref()
            .is_some_and(|generation| !generation.is_closed())
    }

    pub(crate) fn set_generation(&self, generation: Arc<SshHandleGeneration>) {
        let epoch = generation.epoch;
        *self.inner.current.write() = Some(generation);
        let _ = self.inner.epoch_tx.send_replace(epoch);
    }

    pub(crate) fn clear_generation(&self) -> Option<Arc<SshHandleGeneration>> {
        self.inner.current.write().take()
    }

    pub(crate) fn mark_closed(&self) -> Option<Arc<SshHandleGeneration>> {
        self.inner.closed.store(true, Ordering::Release);
        self.inner.remote_forwards.clear();
        self.inner.current.write().take()
    }

    pub(crate) fn current_generation(&self) -> Result<Arc<SshHandleGeneration>, TransportError> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(TransportError::Closed);
        }
        self.inner
            .current
            .read()
            .as_ref()
            .filter(|g| !g.is_closed())
            .cloned()
            .ok_or(TransportError::Closed)
    }

    /// Opens a fresh multiplexed SSH `"session"` channel (for SFTP, SCP, telemetry, or exec).
    pub async fn open_session_channel(
        &self,
    ) -> Result<Channel<russh::client::Msg>, TransportError> {
        let generation = self.current_generation()?;
        generation
            .handle
            .channel_open_session()
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "failed to open SSH session channel: {err}"
                ))
            })
    }

    /// Opens a multiplexed `direct-tcpip` channel (for `-L` local forwards and `-D` SOCKS5).
    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
        origin_host: &str,
        origin_port: u16,
    ) -> Result<Channel<russh::client::Msg>, TransportError> {
        let generation = self.current_generation()?;
        generation
            .handle
            .channel_open_direct_tcpip(host, u32::from(port), origin_host, u32::from(origin_port))
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "direct-tcpip to {host}:{port} failed: {err}"
                ))
            })
    }

    /// Registers a local target and requests remote TCP/IP port forwarding (`-R`) from the server.
    ///
    /// Returns the actual bound remote port (important when `bind_port == 0`).
    pub async fn request_remote_forward(
        &self,
        bind_host: &str,
        bind_port: u16,
        target: RemoteForwardTarget,
    ) -> Result<u16, TransportError> {
        let generation = self.current_generation()?;
        // Pre-register when port is known so early incoming connections never race with registration.
        if bind_port != 0 {
            self.inner
                .remote_forwards
                .register(bind_host, bind_port, target.clone());
        }

        match generation
            .handle
            .tcpip_forward(bind_host, u32::from(bind_port))
            .await
        {
            Ok(returned_port) => {
                let actual_port = if bind_port == 0 || returned_port != 0 {
                    if let Ok(port) = u16::try_from(returned_port) {
                        port
                    } else {
                        if bind_port != 0 {
                            self.inner.remote_forwards.unregister(bind_host, bind_port);
                        }
                        return Err(TransportError::ConnectionFailed(format!(
                            "server returned out-of-range remote forward port {returned_port}"
                        )));
                    }
                } else {
                    bind_port
                };
                if actual_port != bind_port || bind_port == 0 {
                    self.inner
                        .remote_forwards
                        .register(bind_host, actual_port, target);
                }
                Ok(actual_port)
            }
            Err(err) => {
                if bind_port != 0 {
                    self.inner.remote_forwards.unregister(bind_host, bind_port);
                }
                Err(TransportError::ConnectionFailed(format!(
                    "remote port forward {bind_host}:{bind_port} denied: {err}"
                )))
            }
        }
    }

    /// Cancels a remote TCP/IP port forward (`-R`) on the server and removes its local route.
    pub async fn cancel_remote_forward(
        &self,
        bind_host: &str,
        bind_port: u16,
    ) -> Result<(), TransportError> {
        self.inner.remote_forwards.unregister(bind_host, bind_port);
        let Ok(generation) = self.current_generation() else {
            return Ok(());
        };
        generation
            .handle
            .cancel_tcpip_forward(bind_host, u32::from(bind_port))
            .await
            .map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "cancel remote forward {bind_host}:{bind_port} failed: {err}"
                ))
            })
    }

    /// Sends an active SSH keepalive/ping probe and measures RTT within `timeout`.
    pub async fn ping(&self, timeout: Duration) -> Result<Duration, TransportError> {
        let generation = self.current_generation()?;
        let start = Instant::now();
        tokio::time::timeout(timeout, generation.handle.send_ping())
            .await
            .map_err(|_| {
                TransportError::ConnectionFailed(format!(
                    "SSH ping timed out after {}ms",
                    timeout.as_millis()
                ))
            })?
            .map_err(|err| TransportError::ConnectionFailed(format!("SSH ping failed: {err}")))?;
        Ok(start.elapsed())
    }

    /// Executes a non-interactive one-shot command on a dedicated multiplexed exec channel
    /// (zero impact on the interactive PTY).
    pub async fn exec_oneshot(
        &self,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecOutput, TransportError> {
        let fut = async {
            let mut channel = self.open_session_channel().await?;
            channel
                .exec(true, command.as_bytes().to_vec())
                .await
                .map_err(|err| {
                    TransportError::ConnectionFailed(format!("SSH exec failed: {err}"))
                })?;

            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut exit_status = None;

            while let Some(msg) = channel.wait().await {
                match msg {
                    ChannelMsg::Data { data } => stdout.extend_from_slice(&data),
                    ChannelMsg::ExtendedData { data, ext: 1 } => {
                        stderr.extend_from_slice(&data);
                    }
                    ChannelMsg::ExitStatus { exit_status: code } => exit_status = Some(code),
                    ChannelMsg::Failure => {
                        return Err(TransportError::ConnectionFailed(
                            "remote server rejected SSH exec request".to_string(),
                        ));
                    }
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }

            Ok(ExecOutput {
                stdout,
                stderr,
                exit_status,
            })
        };

        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            TransportError::ConnectionFailed(format!(
                "SSH exec timed out after {}ms",
                timeout.as_millis()
            ))
        })?
    }

    /// Probes the live working directory of the interactive PTY shell sharing this SSH connection
    /// via a read-only multiplexed `exec` channel (zero PTY pollution).
    ///
    /// Returns `Ok(Some(abs_posix_path))` when resolved, `Ok(None)` when the remote host has no
    /// sibling PTY shell or does not support `/proc` / `lsof` inspection, or `Err` on transport
    /// failure / exec rejection / timeout.
    pub async fn probe_shell_cwd(
        &self,
        timeout: Duration,
    ) -> Result<Option<String>, TransportError> {
        let out = self
            .exec_oneshot(REMOTE_SHELL_CWD_PROBE_CMD, timeout)
            .await?;
        Ok(parse_remote_shell_cwd_output(&out))
    }

    /// Disconnects this standalone session cleanly (for callers created via [`SshClient::connect`]).
    pub async fn disconnect(&self) {
        if let Some(generation) = self.mark_closed() {
            generation.disconnect_lifo("closed by client").await;
        }
    }
}

/// Lifecycle notifications broadcast by [`SshSessionRegistry`].
#[derive(Clone, Debug)]
pub enum SshRegistryEvent {
    Registered {
        session_id: SessionId,
        profile: Arc<SshProfile>,
    },
    Reconnected {
        session_id: SessionId,
        epoch: u64,
    },
    Unregistered {
        session_id: SessionId,
    },
}

/// Thread-safe registry mapping active SSH [`SessionId`]s to shareable [`LiveSshSession`]s.
///
/// Lives in Layer 1 (`pawsh-ssh`) so SSH-aware plugins (`sftp`, `scp`, `ssh-tunnels`, `telemetry`)
/// can bind directly to live SSH connections without coupling to `pawsh-plugin-ssh` or Core.
pub struct SshSessionRegistry {
    sessions: RwLock<HashMap<SessionId, LiveSshSession>>,
    events: broadcast::Sender<SshRegistryEvent>,
}

static GLOBAL_SESSION_REGISTRY: OnceLock<Arc<SshSessionRegistry>> = OnceLock::new();

impl Default for SshSessionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SshSessionRegistry {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(64);
        Self {
            sessions: RwLock::new(HashMap::new()),
            events,
        }
    }

    /// Process-wide default registry used automatically by [`crate::SshTransport`] unless
    /// overridden via `with_session_registry(...)` in tests.
    pub fn global() -> &'static Arc<Self> {
        GLOBAL_SESSION_REGISTRY.get_or_init(|| Arc::new(Self::new()))
    }

    pub fn register(&self, session: LiveSshSession) {
        let sid = session.session_id();
        let profile = session.profile_arc();
        self.sessions.write().insert(sid, session);
        let _ = self.events.send(SshRegistryEvent::Registered {
            session_id: sid,
            profile,
        });
    }

    pub fn notify_reconnected(&self, session_id: SessionId, epoch: u64) {
        let _ = self
            .events
            .send(SshRegistryEvent::Reconnected { session_id, epoch });
    }

    pub fn unregister(&self, session_id: SessionId) -> Option<LiveSshSession> {
        let removed = self.sessions.write().remove(&session_id);
        if removed.is_some() {
            let _ = self
                .events
                .send(SshRegistryEvent::Unregistered { session_id });
        }
        removed
    }

    pub fn get(&self, session_id: SessionId) -> Option<LiveSshSession> {
        self.sessions.read().get(&session_id).cloned()
    }

    pub fn find_by_profile(&self, profile_id: &ProfileId) -> Vec<LiveSshSession> {
        self.sessions
            .read()
            .values()
            .filter(|s| &s.profile().id == profile_id && s.is_connected())
            .cloned()
            .collect()
    }

    pub fn list(&self) -> Vec<LiveSshSession> {
        self.sessions.read().values().cloned().collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SshRegistryEvent> {
        self.events.subscribe()
    }
}

/// Configuration options for establishing a standalone headless [`LiveSshSession`] via [`SshClient::connect`].
pub struct SshConnectOptions {
    pub session_id: SessionId,
    pub known_hosts: KnownHostsStore,
    pub credential_store: Arc<dyn CredentialStore>,
    pub credential_policy: CredentialPolicy,
    pub prompts: Arc<SshPromptBroker>,
    pub jump_resolver: Arc<dyn JumpHostResolver>,
    pub fido2_provider: Arc<dyn Fido2Provider>,
    pub connect_timeout: Duration,
    pub control_tx: Option<mpsc::UnboundedSender<SessionControlEvent>>,
    pub register_in: Option<Arc<SshSessionRegistry>>,
}

impl Default for SshConnectOptions {
    fn default() -> Self {
        Self {
            session_id: SessionId::new(),
            known_hosts: KnownHostsStore::default_store(),
            credential_store: SystemCredentialStore::default_store(),
            credential_policy: CredentialPolicy::default(),
            prompts: Arc::new(SshPromptBroker::new()),
            jump_resolver: Arc::new(ProfileJumpHostResolver::from_default_ssh_config()),
            fido2_provider: SystemFido2Provider::default_provider(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            control_tx: None,
            register_in: None,
        }
    }
}

/// Headless SSH client factory producing a [`LiveSshSession`] without allocating a PTY or shell.
///
/// Used by standalone SFTP windows/tabs, standalone port-forwarding tunnels, and tests.
pub struct SshClient;

impl SshClient {
    pub async fn connect(
        profile: SshProfile,
        opts: SshConnectOptions,
    ) -> Result<LiveSshSession, TransportError> {
        let (output_tx, _output_rx) = mpsc::channel::<Bytes>(8);
        let headless = opts.control_tx.is_none();
        let control_tx = opts.control_tx.unwrap_or_else(|| {
            // Drop the receiver immediately so headless/standalone connects fail fast
            // instead of deadlocking forever on unknown host keys or interactive auth.
            let (tx, _rx) = mpsc::unbounded_channel();
            tx
        });
        let (_cancel_tx, mut cancel_rx) = watch::channel(false);
        let disconnect_reason = Arc::new(parking_lot::Mutex::new(None));
        let remote_forwards = Arc::new(RemoteForwardRegistry::new());
        let mut auth_cache = SessionAuthCache::default();

        let params = EstablishParams {
            session_id: opts.session_id,
            profile: &profile,
            known_hosts: &opts.known_hosts,
            credential_store: &opts.credential_store,
            credential_policy: opts.credential_policy,
            prompts: &opts.prompts,
            jump_resolver: &opts.jump_resolver,
            fido2_provider: &opts.fido2_provider,
            connect_timeout: opts.connect_timeout,
            output_tx: &output_tx,
            control_tx: &control_tx,
            disconnect_reason,
            remote_forwards: Arc::clone(&remote_forwards),
            auth_cache: &mut auth_cache,
            silent_mode: false,
            epoch: 1,
        };

        let generation = match establish_authenticated_generation(params, &mut cancel_rx).await {
            Ok(gen_handle) => gen_handle,
            Err(TransportError::Closed) if headless => {
                return Err(TransportError::AuthFailed(
                    "headless SSH connection requires a trusted host key in ~/.ssh/known_hosts and non-interactive authentication (SSH agent, unencrypted key, or saved OS vault credential)"
                        .to_string(),
                ));
            }
            Err(err) => return Err(err),
        };
        let live = LiveSshSession::new(opts.session_id, Arc::new(profile), remote_forwards);
        live.set_generation(Arc::new(generation));

        if let Some(ref reg) = opts.register_in {
            reg.register(live.clone());
        }

        Ok(live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_forward_registry_normalizes_wildcard_and_loopback_hosts() {
        let reg = RemoteForwardRegistry::new();
        let (_tx, rx) = watch::channel(false);
        let target = RemoteForwardTarget {
            local_host: "127.0.0.1".into(),
            local_port: 8080,
            counters: Arc::new(TunnelCounters::new()),
            cancel_rx: rx,
        };
        reg.register("0.0.0.0", 9000, target);
        assert!(reg.lookup("0.0.0.0", 9000).is_some());
        assert!(reg.lookup("", 9000).is_some());
        assert!(reg.lookup("192.168.1.10", 9000).is_some()); // wildcard match
        assert!(reg.lookup("127.0.0.1", 9001).is_none());
        reg.unregister("*", 9000);
        assert!(reg.lookup("0.0.0.0", 9000).is_none());
    }

    #[tokio::test]
    async fn headless_connect_dropped_control_rx_fails_fast_instead_of_deadlocking() {
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        let broker = SshPromptBroker::new();
        let sid = SessionId::new();

        let hk = tokio::time::timeout(
            Duration::from_millis(200),
            broker.request_host_key(
                &tx,
                sid,
                "unknown.example".into(),
                22,
                "ssh-ed25519".into(),
                "SHA256:test".into(),
                crate::types::HostKeyStatus::Unknown,
            ),
        )
        .await
        .expect("headless host-key prompt must fail immediately without hanging");
        assert!(matches!(hk, Err(TransportError::Closed)));

        let auth = tokio::time::timeout(
            Duration::from_millis(200),
            broker.request_auth(
                &tx,
                sid,
                "unknown.example".into(),
                "ops".into(),
                crate::types::AuthPromptKind::Password,
            ),
        )
        .await
        .expect("headless auth prompt must fail immediately without hanging");
        assert!(matches!(auth, Err(TransportError::Closed)));
    }

    #[test]
    fn parse_remote_shell_cwd_output_handles_markers_spaces_banners_and_rejects_invalid() {
        let ok = ExecOutput {
            stdout: b"Welcome banner\n__PAWSH_CWD__=/var/www/my app\r\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(
            parse_remote_shell_cwd_output(&ok).as_deref(),
            Some("/var/www/my app")
        );

        let deleted = ExecOutput {
            stdout: b"__PAWSH_CWD__=/tmp/gone (deleted)\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(parse_remote_shell_cwd_output(&deleted), None);

        let relative = ExecOutput {
            stdout: b"__PAWSH_CWD__=relative/dir\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(parse_remote_shell_cwd_output(&relative), None);

        let nonzero = ExecOutput {
            stdout: b"__PAWSH_CWD__=/var/log\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(1),
        };
        assert_eq!(parse_remote_shell_cwd_output(&nonzero), None);

        let control = ExecOutput {
            stdout: b"__PAWSH_CWD__=/tmp/\x1b[31mbad\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(parse_remote_shell_cwd_output(&control), None);

        // Verify probe script avoids `!` and nested single quotes for csh/tcsh/fish safety.
        assert!(!REMOTE_SHELL_CWD_PROBE_CMD.contains('!'));
        assert_eq!(
            REMOTE_SHELL_CWD_PROBE_CMD
                .chars()
                .filter(|&c| c == '\'')
                .count(),
            2
        );
    }
}
