//! SSH port-forwarding engine (`-L` Local, `-R` Remote, `-D` Dynamic SOCKS5) with one-click
//! start/stop/toggle, lock-free per-tunnel byte/connection counters, local port conflict
//! detection + free-port suggestion, and automatic `-R` re-registration across silent reconnects.

pub mod counters;
pub mod socks5;
pub mod types;

pub use counters::{ActiveConnectionGuard, CountingIo, TunnelCounters, TunnelStatsSnapshot};
pub use socks5::Socks5ConnectTarget;
pub use types::{PortConflictHint, TunnelConfig, TunnelId, TunnelSpec, TunnelState};

use crate::session::{LiveSshSession, RemoteForwardTarget, SshClient, SshConnectOptions};
use crate::transport::proxy::format_socket_addr;
use crate::tunnels::socks5::{
    REP_CONNECTION_REFUSED, REP_SUCCEEDED, read_socks5_connect_request, send_socks5_reply,
};
use crate::types::SshProfile;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{SessionId, TransportError};
use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::TcpListener as StdTcpListener;
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Error returned when starting or toggling an SSH port-forwarding tunnel.
#[derive(Debug, Error)]
pub enum TunnelError {
    #[error("local port conflict on {0:?}")]
    PortConflict(Box<PortConflictHint>),
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("tunnel failed: {0}")]
    Other(String),
}

impl TunnelError {
    pub fn conflict_hint(&self) -> Option<&PortConflictHint> {
        match self {
            Self::PortConflict(h) => Some(h.as_ref()),
            _ => None,
        }
    }
}

/// Snapshot of a running or errored tunnel for UI list rendering.
#[derive(Clone, Debug)]
pub struct TunnelRuntimeSnapshot {
    pub id: TunnelId,
    pub name: String,
    pub session_id: SessionId,
    pub spec: TunnelSpec,
    pub state: TunnelState,
    pub stats: TunnelStatsSnapshot,
}

struct TunnelEntry {
    config: TunnelConfig,
    session: LiveSshSession,
    state: Arc<RwLock<TunnelState>>,
    counters: Arc<TunnelCounters>,
    prev_sample: Mutex<Option<(u64, u64, Instant)>>,
    cancel_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    owns_standalone_session: bool,
    bound_remote_port: Arc<RwLock<Option<(String, u16)>>>,
}

/// Probes whether `bind_host:port` is currently available for local binding (`-L` / `-D`).
///
/// Returns `None` if the port is free (or if `port == 0` for OS-ephemeral allocation).
/// Returns an actionable [`PortConflictHint`] with a nearby free port suggestion if bound or denied.
pub fn probe_local_port_conflict(
    bind_host: &str,
    port: u16,
    active_local_binds: Option<&[(String, String, u16)]>,
) -> Option<PortConflictHint> {
    if port == 0 {
        return None;
    }
    let host = if bind_host.trim().is_empty() {
        "127.0.0.1"
    } else {
        bind_host.trim()
    };
    let bind_addr = format_socket_addr(host, port);

    // Check active Pawsh tunnels first for a richer conflict label.
    let conflicting_tunnel = active_local_binds.and_then(|binds| {
        binds
            .iter()
            .find(|(_, bh, bp)| *bp == port && hosts_may_overlap(host, bh))
            .map(|(name, _, _)| name.clone())
    });

    if conflicting_tunnel.is_some() {
        let suggested = find_free_local_port(host, port);
        return Some(PortConflictHint {
            bind_addr,
            port,
            suggested_port: suggested,
            conflicting_tunnel: conflicting_tunnel.clone(),
            detail: format!(
                "Port {port} on {host} is already used by Pawsh tunnel '{}'",
                conflicting_tunnel.as_deref().unwrap_or("unknown")
            ),
        });
    }

    match StdTcpListener::bind(&bind_addr) {
        Ok(listener) => {
            drop(listener);
            None
        }
        Err(err) => {
            let detail = match err.kind() {
                ErrorKind::AddrInUse => {
                    format!("Port {port} on {host} is already in use by another process")
                }
                ErrorKind::PermissionDenied => format!(
                    "Permission denied binding {bind_addr} (ports < 1024 require elevated privileges)"
                ),
                ErrorKind::AddrNotAvailable => {
                    format!("Local bind address {host} is not available on this machine")
                }
                _ => format!("Cannot bind {bind_addr}: {err}"),
            };
            let suggested_port = if err.kind() == ErrorKind::AddrNotAvailable {
                None
            } else {
                find_free_local_port(host, port)
            };
            Some(PortConflictHint {
                bind_addr,
                port,
                suggested_port,
                conflicting_tunnel: None,
                detail,
            })
        }
    }
}

fn hosts_may_overlap(a: &str, b: &str) -> bool {
    let a = a.trim().to_ascii_lowercase();
    let b = b.trim().to_ascii_lowercase();
    if a == b {
        return true;
    }
    let a_wild = a.is_empty() || a == "0.0.0.0" || a == "::" || a == "*";
    let b_wild = b.is_empty() || b == "0.0.0.0" || b == "::" || b == "*";
    if a_wild || b_wild {
        return true;
    }
    (a == "localhost" && (b == "127.0.0.1" || b == "::1"))
        || (b == "localhost" && (a == "127.0.0.1" || a == "::1"))
}

fn find_free_local_port(host: &str, preferred_start: u16) -> Option<u16> {
    let start = if preferred_start < 1024 {
        preferred_start.saturating_add(10_000)
    } else {
        preferred_start.saturating_add(1)
    };

    for offset in 0u16..16 {
        let candidate = start.saturating_add(offset);
        if candidate < 1024 {
            continue;
        }
        let addr = format_socket_addr(host, candidate);
        if let Ok(listener) = StdTcpListener::bind(&addr) {
            let p = listener.local_addr().ok().map_or(candidate, |a| a.port());
            drop(listener);
            return Some(p);
        }
    }

    // Fallback: ask the OS for any ephemeral free port on `host`.
    let ephemeral = format_socket_addr(host, 0);
    StdTcpListener::bind(&ephemeral)
        .ok()
        .and_then(|l| l.local_addr().ok().map(|a| a.port()))
}

/// Manages active SSH port-forwarding tunnels (`-L`, `-R`, `-D`) across one or more [`LiveSshSession`]s.
#[derive(Default)]
pub struct TunnelManager {
    entries: RwLock<HashMap<TunnelId, TunnelEntry>>,
    last_errors: RwLock<HashMap<TunnelId, TunnelState>>,
}

impl TunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a tunnel bound to an existing [`LiveSshSession`].
    ///
    /// Returns the actual bound listening port (local port for `-L`/`-D`, remote port for `-R`).
    pub async fn start_tunnel(
        &self,
        cfg: TunnelConfig,
        session: LiveSshSession,
    ) -> Result<u16, TunnelError> {
        self.start_tunnel_internal(cfg, session, false).await
    }

    /// Connects a dedicated headless [`LiveSshSession`] via [`SshClient::connect`] and starts `cfg` on it.
    ///
    /// Calling [`Self::stop_tunnel`] automatically disconnects the standalone session.
    pub async fn start_standalone_tunnel(
        &self,
        cfg: TunnelConfig,
        profile: SshProfile,
        opts: SshConnectOptions,
    ) -> Result<u16, TunnelError> {
        let session = SshClient::connect(profile, opts).await?;
        match self.start_tunnel_internal(cfg, session.clone(), true).await {
            Ok(port) => Ok(port),
            Err(err) => {
                session.disconnect().await;
                Err(err)
            }
        }
    }

    /// One-click toggle: stops the tunnel if currently active, or starts it on `session` if stopped.
    ///
    /// Returns `Ok(true)` if the tunnel is now active, or `Ok(false)` if stopped.
    pub async fn toggle_tunnel(
        &self,
        cfg: TunnelConfig,
        session: LiveSshSession,
    ) -> Result<bool, TunnelError> {
        if self.is_running(&cfg.id) {
            self.stop_tunnel(&cfg.id).await;
            Ok(false)
        } else {
            self.start_tunnel(cfg, session).await?;
            Ok(true)
        }
    }

    async fn start_tunnel_internal(
        &self,
        cfg: TunnelConfig,
        session: LiveSshSession,
        owns_standalone_session: bool,
    ) -> Result<u16, TunnelError> {
        // Stop any existing instance with the same TunnelId first.
        if self.entries.read().contains_key(&cfg.id) {
            self.stop_tunnel(&cfg.id).await;
        }
        self.last_errors.write().remove(&cfg.id);

        let active_binds: Vec<(String, String, u16)> = {
            let guard = self.entries.read();
            guard
                .values()
                .filter_map(|e| {
                    let (bh, lp) = e.config.spec.local_bind()?;
                    let actual_port = match *e.state.read() {
                        TunnelState::Active { bound_port } => bound_port,
                        _ => lp,
                    };
                    Some((e.config.name.clone(), bh.to_string(), actual_port))
                })
                .collect()
        };

        let counters = Arc::new(TunnelCounters::new());
        let state = Arc::new(RwLock::new(TunnelState::Starting));
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let bound_remote_port = Arc::new(RwLock::new(None));

        match &cfg.spec {
            TunnelSpec::Local {
                bind_host,
                local_port,
                remote_host,
                remote_port,
            } => {
                let host = normalize_local_bind_host(bind_host);
                if let Some(hint) =
                    probe_local_port_conflict(host, *local_port, Some(&active_binds))
                {
                    let err_state = TunnelState::Error {
                        message: hint.detail.clone(),
                        conflict: Some(hint.clone()),
                    };
                    self.last_errors.write().insert(cfg.id.clone(), err_state);
                    return Err(TunnelError::PortConflict(Box::new(hint)));
                }

                let addr = format_socket_addr(host, *local_port);
                let listener = match TcpListener::bind(&addr).await {
                    Ok(l) => l,
                    Err(io_err) => {
                        tracing::error!(tunnel_id = %cfg.id, bind_addr = %addr, error = %io_err, "failed to bind local SSH tunnel");
                        let hint = PortConflictHint {
                            bind_addr: addr.clone(),
                            port: *local_port,
                            suggested_port: find_free_local_port(host, *local_port),
                            conflicting_tunnel: None,
                            detail: format!("Failed to bind {addr}: {io_err}"),
                        };
                        let err_state = TunnelState::Error {
                            message: hint.detail.clone(),
                            conflict: Some(hint.clone()),
                        };
                        self.last_errors.write().insert(cfg.id.clone(), err_state);
                        return Err(TunnelError::PortConflict(Box::new(hint)));
                    }
                };
                let bound_port = listener.local_addr().map_or(*local_port, |a| a.port());
                tracing::info!(
                    tunnel_id = %cfg.id,
                    kind = "local",
                    bind_host = %host,
                    bound_port,
                    remote_host = %remote_host,
                    remote_port,
                    "SSH local tunnel started"
                );
                *state.write() = TunnelState::Active { bound_port };

                let task = tokio::spawn(run_local_forward(
                    listener,
                    session.clone(),
                    remote_host.clone(),
                    *remote_port,
                    Arc::clone(&counters),
                    Arc::clone(&state),
                    cancel_rx,
                ));

                self.entries.write().insert(
                    cfg.id.clone(),
                    TunnelEntry {
                        config: cfg,
                        session,
                        state,
                        counters,
                        prev_sample: Mutex::new(None),
                        cancel_tx,
                        task,
                        owns_standalone_session,
                        bound_remote_port,
                    },
                );
                Ok(bound_port)
            }
            TunnelSpec::Dynamic {
                bind_host,
                local_port,
            } => {
                let host = normalize_local_bind_host(bind_host);
                if let Some(hint) =
                    probe_local_port_conflict(host, *local_port, Some(&active_binds))
                {
                    let err_state = TunnelState::Error {
                        message: hint.detail.clone(),
                        conflict: Some(hint.clone()),
                    };
                    self.last_errors.write().insert(cfg.id.clone(), err_state);
                    return Err(TunnelError::PortConflict(Box::new(hint)));
                }

                let addr = format_socket_addr(host, *local_port);
                let listener = match TcpListener::bind(&addr).await {
                    Ok(l) => l,
                    Err(io_err) => {
                        tracing::error!(tunnel_id = %cfg.id, bind_addr = %addr, error = %io_err, "failed to bind SOCKS5 SSH tunnel");
                        let hint = PortConflictHint {
                            bind_addr: addr.clone(),
                            port: *local_port,
                            suggested_port: find_free_local_port(host, *local_port),
                            conflicting_tunnel: None,
                            detail: format!("Failed to bind SOCKS5 listener {addr}: {io_err}"),
                        };
                        let err_state = TunnelState::Error {
                            message: hint.detail.clone(),
                            conflict: Some(hint.clone()),
                        };
                        self.last_errors.write().insert(cfg.id.clone(), err_state);
                        return Err(TunnelError::PortConflict(Box::new(hint)));
                    }
                };
                let bound_port = listener.local_addr().map_or(*local_port, |a| a.port());
                tracing::info!(
                    tunnel_id = %cfg.id,
                    kind = "dynamic_socks5",
                    bind_host = %host,
                    bound_port,
                    "SSH SOCKS5 tunnel started"
                );
                *state.write() = TunnelState::Active { bound_port };

                let task = tokio::spawn(run_dynamic_socks5_forward(
                    listener,
                    session.clone(),
                    Arc::clone(&counters),
                    Arc::clone(&state),
                    cancel_rx,
                ));

                self.entries.write().insert(
                    cfg.id.clone(),
                    TunnelEntry {
                        config: cfg,
                        session,
                        state,
                        counters,
                        prev_sample: Mutex::new(None),
                        cancel_tx,
                        task,
                        owns_standalone_session,
                        bound_remote_port,
                    },
                );
                Ok(bound_port)
            }
            TunnelSpec::Remote {
                remote_bind_host,
                remote_port,
                local_host,
                local_port,
            } => {
                let target = RemoteForwardTarget {
                    local_host: normalize_local_bind_host(local_host).to_string(),
                    local_port: *local_port,
                    counters: Arc::clone(&counters),
                    cancel_rx: cancel_rx.clone(),
                };
                let bound_port = match session
                    .request_remote_forward(remote_bind_host, *remote_port, target.clone())
                    .await
                {
                    Ok(p) => p,
                    Err(err) => {
                        tracing::error!(
                            tunnel_id = %cfg.id,
                            remote_bind_host = %remote_bind_host,
                            remote_port,
                            %err,
                            "failed to start SSH remote tunnel"
                        );
                        let err_state = TunnelState::Error {
                            message: err.to_string(),
                            conflict: None,
                        };
                        self.last_errors.write().insert(cfg.id.clone(), err_state);
                        return Err(TunnelError::Transport(err));
                    }
                };

                tracing::info!(
                    tunnel_id = %cfg.id,
                    kind = "remote",
                    remote_bind_host = %remote_bind_host,
                    bound_port,
                    local_host = %target.local_host,
                    local_port = target.local_port,
                    "SSH remote tunnel started"
                );

                *bound_remote_port.write() = Some((remote_bind_host.clone(), bound_port));
                *state.write() = TunnelState::Active { bound_port };

                // Keep remote forward automatically re-registered across silent reconnect epochs.
                let task = tokio::spawn(watch_remote_forward_reconnects(
                    session.clone(),
                    remote_bind_host.clone(),
                    *remote_port,
                    target,
                    Arc::clone(&bound_remote_port),
                    Arc::clone(&state),
                    cancel_rx,
                ));

                self.entries.write().insert(
                    cfg.id.clone(),
                    TunnelEntry {
                        config: cfg,
                        session,
                        state,
                        counters,
                        prev_sample: Mutex::new(None),
                        cancel_tx,
                        task,
                        owns_standalone_session,
                        bound_remote_port,
                    },
                );
                Ok(bound_port)
            }
        }
    }

    /// Stops a running tunnel cleanly and releases its local/remote ports.
    pub async fn stop_tunnel(&self, id: &TunnelId) -> bool {
        self.last_errors.write().remove(id);
        let entry = self.entries.write().remove(id);
        let Some(entry) = entry else {
            return false;
        };

        let _ = entry.cancel_tx.send(true);
        *entry.state.write() = TunnelState::Stopped;

        let remote_binding = entry.bound_remote_port.read().clone();
        if let Some((bind_host, bind_port)) = remote_binding {
            let _ = entry
                .session
                .cancel_remote_forward(&bind_host, bind_port)
                .await;
        }

        entry.task.abort();
        let _ = entry.task.await;

        if entry.owns_standalone_session {
            entry.session.disconnect().await;
        }
        tracing::info!(tunnel_id = %id, "SSH tunnel stopped");
        true
    }

    /// Stops all tunnels attached to a specific SSH [`SessionId`].
    pub async fn stop_all_for_session(&self, session_id: SessionId) {
        let ids: Vec<TunnelId> = self
            .entries
            .read()
            .iter()
            .filter(|(_, e)| e.session.session_id() == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.stop_tunnel(&id).await;
        }
    }

    /// Stops every active tunnel managed by this instance.
    pub async fn stop_all(&self) {
        let ids: Vec<TunnelId> = self.entries.read().keys().cloned().collect();
        for id in ids {
            self.stop_tunnel(&id).await;
        }
    }

    pub fn is_running(&self, id: &TunnelId) -> bool {
        self.entries
            .read()
            .get(id)
            .is_some_and(|e| e.state.read().is_running())
    }

    pub fn state(&self, id: &TunnelId) -> TunnelState {
        if let Some(entry) = self.entries.read().get(id) {
            return entry.state.read().clone();
        }
        if let Some(err) = self.last_errors.read().get(id) {
            return err.clone();
        }
        TunnelState::Stopped
    }

    /// Clears any cached error/conflict state remembered for `id` (e.g. after the user switches
    /// to a suggested free port or edits the tunnel configuration).
    pub fn clear_error(&self, id: &TunnelId) -> bool {
        self.last_errors.write().remove(id).is_some()
    }

    pub fn counters(&self, id: &TunnelId) -> Option<Arc<TunnelCounters>> {
        self.entries.read().get(id).map(|e| Arc::clone(&e.counters))
    }

    /// Takes a live traffic snapshot for `id`, calculating instantaneous bytes/sec rates
    /// since the previous call to `snapshot_stats` / `list_snapshots`.
    pub fn snapshot_stats(&self, id: &TunnelId) -> Option<TunnelStatsSnapshot> {
        let guard = self.entries.read();
        let entry = guard.get(id)?;
        Some(sample_entry_stats(entry))
    }

    /// Returns snapshots for all currently managed tunnels (sorted by tunnel name).
    pub fn list_snapshots(&self) -> Vec<TunnelRuntimeSnapshot> {
        let guard = self.entries.read();
        let mut out: Vec<TunnelRuntimeSnapshot> = guard
            .values()
            .map(|entry| TunnelRuntimeSnapshot {
                id: entry.config.id.clone(),
                name: entry.config.name.clone(),
                session_id: entry.session.session_id(),
                spec: entry.config.spec.clone(),
                state: entry.state.read().clone(),
                stats: sample_entry_stats(entry),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}

fn sample_entry_stats(entry: &TunnelEntry) -> TunnelStatsSnapshot {
    let now = Instant::now();
    let mut prev_guard = entry.prev_sample.lock();
    let prev_tuple = prev_guard.map(|(tx, rx, t)| (tx, rx, now.duration_since(t).as_secs_f64()));
    let snap = entry.counters.snapshot(prev_tuple);
    *prev_guard = Some((snap.bytes_tx, snap.bytes_rx, now));
    snap
}

fn normalize_local_bind_host(host: &str) -> &str {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        "127.0.0.1"
    } else {
        trimmed
    }
}

async fn run_local_forward(
    listener: TcpListener,
    session: LiveSshSession,
    remote_host: String,
    remote_port: u16,
    counters: Arc<TunnelCounters>,
    state: Arc<RwLock<TunnelState>>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    loop {
        let accept = tokio::select! {
            biased;
            () = wait_cancel(&mut cancel_rx) => break,
            res = listener.accept() => res,
        };
        let (local_stream, peer_addr) = match accept {
            Ok(pair) => pair,
            Err(err) => {
                tracing::debug!(?err, "local tunnel accept error");
                counters.record_failed();
                continue;
            }
        };
        let _ = local_stream.set_nodelay(true);

        let session = session.clone();
        let remote_host = remote_host.clone();
        let counters = Arc::clone(&counters);
        let mut conn_cancel = cancel_rx.clone();

        tokio::spawn(async move {
            let origin_ip = peer_addr.ip().to_string();
            let origin_port = peer_addr.port();
            let channel = match session
                .open_direct_tcpip(&remote_host, remote_port, &origin_ip, origin_port)
                .await
            {
                Ok(ch) => ch,
                Err(err) => {
                    tracing::debug!(?err, %remote_host, remote_port, "local tunnel direct-tcpip failed");
                    counters.record_failed();
                    return;
                }
            };
            let _active_guard = counters.enter_connection();
            let mut local_io = CountingIo::wrap_local(local_stream, Arc::clone(&counters));
            let mut remote_io = channel.into_stream();
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut local_io, &mut remote_io) => {}
                () = wait_cancel(&mut conn_cancel) => {}
            }
        });
    }
    *state.write() = TunnelState::Stopped;
}

async fn run_dynamic_socks5_forward(
    listener: TcpListener,
    session: LiveSshSession,
    counters: Arc<TunnelCounters>,
    state: Arc<RwLock<TunnelState>>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    loop {
        let accept = tokio::select! {
            biased;
            () = wait_cancel(&mut cancel_rx) => break,
            res = listener.accept() => res,
        };
        let (mut local_stream, peer_addr) = match accept {
            Ok(pair) => pair,
            Err(err) => {
                tracing::debug!(?err, "SOCKS5 tunnel accept error");
                counters.record_failed();
                continue;
            }
        };
        let _ = local_stream.set_nodelay(true);

        let session = session.clone();
        let counters = Arc::clone(&counters);
        let mut conn_cancel = cancel_rx.clone();

        tokio::spawn(async move {
            let target = match read_socks5_connect_request(&mut local_stream).await {
                Ok(t) => t,
                Err(err) => {
                    tracing::debug!(?err, "SOCKS5 handshake rejected");
                    counters.record_failed();
                    return;
                }
            };

            let origin_ip = peer_addr.ip().to_string();
            let origin_port = peer_addr.port();
            let channel = match session
                .open_direct_tcpip(&target.host, target.port, &origin_ip, origin_port)
                .await
            {
                Ok(ch) => ch,
                Err(err) => {
                    tracing::debug!(?err, host = %target.host, port = target.port, "SOCKS5 direct-tcpip failed");
                    let _ = send_socks5_reply(&mut local_stream, REP_CONNECTION_REFUSED).await;
                    counters.record_failed();
                    return;
                }
            };

            if send_socks5_reply(&mut local_stream, REP_SUCCEEDED)
                .await
                .is_err()
            {
                counters.record_failed();
                return;
            }

            let _active_guard = counters.enter_connection();
            let mut local_io = CountingIo::wrap_local(local_stream, Arc::clone(&counters));
            let mut remote_io = channel.into_stream();
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut local_io, &mut remote_io) => {}
                () = wait_cancel(&mut conn_cancel) => {}
            }
        });
    }
    *state.write() = TunnelState::Stopped;
}

async fn watch_remote_forward_reconnects(
    session: LiveSshSession,
    remote_bind_host: String,
    configured_remote_port: u16,
    target: RemoteForwardTarget,
    bound_remote_port: Arc<RwLock<Option<(String, u16)>>>,
    state: Arc<RwLock<TunnelState>>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    let mut epoch_rx = session.subscribe_epoch();
    let mut last_epoch = *epoch_rx.borrow();

    loop {
        tokio::select! {
            biased;
            () = wait_cancel(&mut cancel_rx) => break,
            changed = epoch_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let new_epoch = *epoch_rx.borrow();
                if new_epoch <= last_epoch {
                    continue;
                }
                last_epoch = new_epoch;
                *state.write() = TunnelState::Reconnecting;
                match session
                    .request_remote_forward(&remote_bind_host, configured_remote_port, target.clone())
                    .await
                {
                    Ok(port) => {
                        *bound_remote_port.write() = Some((remote_bind_host.clone(), port));
                        *state.write() = TunnelState::Active { bound_port: port };
                    }
                    Err(err) => {
                        *state.write() = TunnelState::Error {
                            message: format!("failed to re-register remote forward after reconnect: {err}"),
                            conflict: None,
                        };
                    }
                }
            }
        }
    }
}

async fn wait_cancel(cancel_rx: &mut watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_local_port_conflict_detects_occupied_port_and_suggests_free_port() {
        let occupied = StdTcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupied.local_addr().unwrap().port();

        let hint = probe_local_port_conflict("127.0.0.1", port, None)
            .expect("occupied port must report conflict");
        assert_eq!(hint.port, port);
        assert!(hint.suggested_port.is_some());
        assert_ne!(hint.suggested_port.unwrap(), port);

        // Ephemeral port 0 never conflicts.
        assert!(probe_local_port_conflict("127.0.0.1", 0, None).is_none());

        drop(occupied);
        assert!(probe_local_port_conflict("127.0.0.1", port, None).is_none());
    }

    #[test]
    fn probe_local_port_conflict_reports_conflicting_pawsh_tunnel_name() {
        let active = vec![("DB Tunnel".to_string(), "127.0.0.1".to_string(), 15432u16)];
        let hint = probe_local_port_conflict("localhost", 15432, Some(&active))
            .expect("overlapping Pawsh tunnel must report conflict");
        assert_eq!(hint.conflicting_tunnel.as_deref(), Some("DB Tunnel"));
        assert!(hint.detail.contains("DB Tunnel"));
    }

    #[test]
    fn tunnel_manager_clear_error_resets_cached_conflict_state() {
        let mgr = TunnelManager::new();
        let tid = TunnelId::from_slug("conflict-test");
        mgr.last_errors.write().insert(
            tid.clone(),
            TunnelState::Error {
                message: "port in use".into(),
                conflict: Some(PortConflictHint {
                    bind_addr: "127.0.0.1:5432".into(),
                    port: 5432,
                    suggested_port: Some(5433),
                    conflicting_tunnel: None,
                    detail: "port in use".into(),
                }),
            },
        );
        assert!(matches!(mgr.state(&tid), TunnelState::Error { .. }));
        assert!(mgr.clear_error(&tid));
        assert!(!mgr.clear_error(&tid));
        assert_eq!(mgr.state(&tid), TunnelState::Stopped);
    }
}
