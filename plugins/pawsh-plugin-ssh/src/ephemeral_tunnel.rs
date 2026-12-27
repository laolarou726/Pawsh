//! Decoupled ephemeral SSH `-L` jump-tunnel provider (`SshEphemeralTunnelProvider`) registered
//! by `pawsh.ssh` in `ServiceRegistry` as `Arc<dyn SshJumpTunnelProvider>`.
//!
//! Enables peer plugins (`pawsh.rdp`, `pawsh.vnc`, `pawsh.ssh_tunnels`) to tunnel arbitrary TCP
//! targets through any saved or `~/.ssh/config`-imported SSH host (with full `ProxyJump` and
//! live-session reuse support) with zero compile-time coupling to `pawsh-ssh` or `pawsh-plugin-ssh`.

use crate::plugin::SshSharedState;
use parking_lot::{Mutex, RwLock};
use pawsh_core::TransportError;
use pawsh_plugin_api::{
    EphemeralTunnelCloser, EphemeralTunnelHandle, EphemeralTunnelRequest, SshJumpHostSummary,
    SshJumpTunnelError, SshJumpTunnelProvider,
};
use pawsh_ssh::{
    KnownHostsStore, LiveSshSession, ProfileJumpHostResolver, SshClient, SshConnectOptions,
    SshProfile, SystemFido2Provider,
};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;

/// Default connection timeout applied if a caller passes a zero duration.
const FALLBACK_TUNNEL_TIMEOUT: Duration = Duration::from_secs(15);

/// Guards an in-flight setup task on Core's Tokio runtime so dropping the caller's future
/// (e.g. via `tokio::select!` cancellation) aborts setup cleanly without leaking sockets/sessions.
struct AbortOnDrop<T> {
    handle: Option<JoinHandle<T>>,
}

impl<T> AbortOnDrop<T> {
    fn new(handle: JoinHandle<T>) -> Self {
        Self {
            handle: Some(handle),
        }
    }

    fn take(&mut self) -> Option<JoinHandle<T>> {
        self.handle.take()
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

struct ActiveTunnelsState {
    shutdown: bool,
    tunnels: HashMap<String, Arc<EphemeralTunnelCloserImpl>>,
}

impl ActiveTunnelsState {
    fn new() -> Self {
        Self {
            shutdown: false,
            tunnels: HashMap::new(),
        }
    }
}

struct EphemeralTunnelCloserImpl {
    tunnel_id: String,
    closed: AtomicBool,
    alive: Arc<AtomicBool>,
    cancel_tx: watch::Sender<bool>,
    accept_task: Mutex<Option<JoinHandle<()>>>,
    standalone_session: Mutex<Option<LiveSshSession>>,
    runtime_handle: tokio::runtime::Handle,
    active_tunnels: Arc<Mutex<ActiveTunnelsState>>,
}

impl EphemeralTunnelCloser for EphemeralTunnelCloserImpl {
    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.alive.store(false, Ordering::Release);
        let _ = self.cancel_tx.send(true);
        self.active_tunnels.lock().tunnels.remove(&self.tunnel_id);
        let task = self.accept_task.lock().take();
        if let Some(task) = task {
            task.abort();
        }
        let session = self.standalone_session.lock().take();
        if let Some(session) = session {
            let handle = self.runtime_handle.clone();
            handle.spawn(async move {
                session.disconnect().await;
            });
        }
        tracing::info!(tunnel_id = %self.tunnel_id, "ephemeral SSH tunnel closed");
    }

    fn is_alive(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && self.alive.load(Ordering::Acquire)
    }
}

/// Runtime implementation of [`SshJumpTunnelProvider`] backed by [`SshSharedState`].
pub struct SshEphemeralTunnelProvider {
    shared: Arc<RwLock<SshSharedState>>,
    known_hosts_override: RwLock<Option<KnownHostsStore>>,
    active_tunnels: Arc<Mutex<ActiveTunnelsState>>,
    next_tunnel_seq: AtomicU64,
}

impl SshEphemeralTunnelProvider {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        Self {
            shared,
            known_hosts_override: RwLock::new(None),
            active_tunnels: Arc::new(Mutex::new(ActiveTunnelsState::new())),
            next_tunnel_seq: AtomicU64::new(1),
        }
    }

    /// Overrides the `known_hosts` store used for standalone tunnel dials (for deterministic tests).
    #[must_use]
    pub fn with_known_hosts(self, store: KnownHostsStore) -> Self {
        *self.known_hosts_override.write() = Some(store);
        self
    }

    /// Returns the number of currently active ephemeral tunnels tracked by this provider.
    pub fn active_tunnel_count(&self) -> usize {
        self.active_tunnels.lock().tunnels.len()
    }

    fn find_profile_and_snapshot(
        &self,
        ssh_host_id: &str,
    ) -> Result<ConnectContext, SshJumpTunnelError> {
        if self.active_tunnels.lock().shutdown {
            return Err(SshJumpTunnelError::ServiceUnavailable);
        }
        let st = self.shared.read();
        if !st.active {
            return Err(SshJumpTunnelError::ServiceUnavailable);
        }
        let profile = st
            .saved_profiles
            .iter()
            .chain(st.imported_profiles.iter())
            .find(|p| p.id.as_str() == ssh_host_id)
            .map(|p| (**p).clone())
            .ok_or_else(|| SshJumpTunnelError::HostNotFound(ssh_host_id.to_string()))?;

        let existing_live = st
            .session_registry
            .find_by_profile(&profile.id)
            .into_iter()
            .find(LiveSshSession::is_connected);

        let known_hosts = self
            .known_hosts_override
            .read()
            .clone()
            .unwrap_or_else(KnownHostsStore::default_store);

        Ok(ConnectContext {
            profile,
            existing_live,
            known_hosts,
            credential_store: Arc::clone(&st.credential_store),
            credential_policy: st.credential_policy(),
            jump_profiles: st.all_profiles_for_jump_resolution(),
            runtime_handle: st.tokio_handle(),
        })
    }
}

struct ConnectContext {
    profile: SshProfile,
    existing_live: Option<LiveSshSession>,
    known_hosts: KnownHostsStore,
    credential_store: Arc<dyn pawsh_ssh::CredentialStore>,
    credential_policy: pawsh_ssh::CredentialPolicy,
    jump_profiles: Vec<SshProfile>,
    runtime_handle: tokio::runtime::Handle,
}

impl SshJumpTunnelProvider for SshEphemeralTunnelProvider {
    fn is_available(&self) -> bool {
        !self.active_tunnels.lock().shutdown && self.shared.read().active
    }

    fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
        if self.active_tunnels.lock().shutdown {
            return Vec::new();
        }
        let st = self.shared.read();
        if !st.active {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for profile in st.saved_profiles.iter().chain(st.imported_profiles.iter()) {
            let id = profile.id.as_str().to_string();
            if !seen.insert(id.clone()) {
                continue;
            }
            let has_live_session = st
                .session_registry
                .find_by_profile(&profile.id)
                .iter()
                .any(LiveSshSession::is_connected);
            out.push((
                profile.favorite,
                SshJumpHostSummary {
                    id,
                    name: profile.display_name(),
                    host: profile.host.clone(),
                    port: profile.port,
                    username: profile.username.clone(),
                    jump_host: profile.jump_host.clone(),
                    has_live_session,
                },
            ));
        }

        out.sort_by(|(fav_a, a), (fav_b, b)| {
            b.has_live_session
                .cmp(&a.has_live_session)
                .then_with(|| fav_b.cmp(fav_a))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });
        out.into_iter().map(|(_, summary)| summary).collect()
    }

    fn open_tunnel<'a>(
        &'a self,
        mut req: EphemeralTunnelRequest,
        cancel: Option<Arc<Notify>>,
    ) -> Pin<Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>>
    {
        Box::pin(async move {
            let ssh_host_id = req.ssh_host_id.trim().to_string();
            let remote_host = req.remote_host.trim().to_string();
            if ssh_host_id.is_empty() {
                return Err(SshJumpTunnelError::HostNotFound(ssh_host_id));
            }
            if remote_host.is_empty()
                || remote_host
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(SshJumpTunnelError::InvalidTarget(format!(
                    "invalid remote host '{remote_host}'"
                )));
            }
            if req.remote_port == 0 {
                return Err(SshJumpTunnelError::InvalidTarget(
                    "remote port must be between 1 and 65535".to_string(),
                ));
            }
            req.ssh_host_id = ssh_host_id;
            req.remote_host = remote_host;

            let timeout = if req.timeout.is_zero() {
                FALLBACK_TUNNEL_TIMEOUT
            } else {
                req.timeout
            };

            let connect_ctx = self.find_profile_and_snapshot(&req.ssh_host_id)?;
            let runtime_handle = connect_ctx.runtime_handle.clone();
            let ssh_host_label = connect_ctx.profile.display_name();
            let tunnel_seq = self.next_tunnel_seq.fetch_add(1, Ordering::AcqRel);
            let tunnel_id = if req.purpose.trim().is_empty() {
                format!("ephemeral-{tunnel_seq}")
            } else {
                format!("ephemeral-{}-{tunnel_seq}", req.purpose.trim())
            };

            let shared_ref = Arc::clone(&self.shared);
            let active_tunnels = Arc::clone(&self.active_tunnels);
            let req_clone = req.clone();
            let tunnel_id_clone = tunnel_id.clone();
            let runtime_for_task = runtime_handle.clone();

            // Run SSH establishment + loopback bind on Core's Tokio runtime so russh I/O tasks
            // and the accept loop outlive temporary caller runtimes (e.g. RDP's blocking reactor).
            let setup_task = runtime_handle.spawn(async move {
                let (session, reused_live_session) = if let Some(live) = connect_ctx.existing_live {
                    (live, true)
                } else {
                    let opts = SshConnectOptions {
                        known_hosts: connect_ctx.known_hosts,
                        credential_store: connect_ctx.credential_store,
                        credential_policy: connect_ctx.credential_policy,
                        jump_resolver: Arc::new(ProfileJumpHostResolver::new(
                            connect_ctx.jump_profiles,
                        )),
                        fido2_provider: SystemFido2Provider::default_provider(),
                        connect_timeout: timeout,
                        register_in: None,
                        ..SshConnectOptions::default()
                    };
                    let session = SshClient::connect(connect_ctx.profile, opts)
                        .await
                        .map_err(map_transport_error)?;
                    (session, false)
                };

                // Re-check provider shutdown & plugin activation before binding a local port.
                if active_tunnels.lock().shutdown || !shared_ref.read().active {
                    if !reused_live_session {
                        session.disconnect().await;
                    }
                    return Err(SshJumpTunnelError::ServiceUnavailable);
                }

                // Bind strictly to loopback 127.0.0.1:0 (NEVER 0.0.0.0).
                let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
                let listener = match TcpListener::bind(loopback).await {
                    Ok(listener) => listener,
                    Err(err) => {
                        if !reused_live_session {
                            session.disconnect().await;
                        }
                        return Err(SshJumpTunnelError::ConnectionFailed(format!(
                            "failed to bind local loopback ephemeral port: {err}"
                        )));
                    }
                };
                let local_addr = match listener.local_addr() {
                    Ok(addr) => addr,
                    Err(err) => {
                        drop(listener);
                        if !reused_live_session {
                            session.disconnect().await;
                        }
                        return Err(SshJumpTunnelError::ConnectionFailed(format!(
                            "failed to read bound loopback address: {err}"
                        )));
                    }
                };

                let (cancel_tx, cancel_rx) = watch::channel(false);
                let alive = Arc::new(AtomicBool::new(true));
                let closer = Arc::new(EphemeralTunnelCloserImpl {
                    tunnel_id: tunnel_id_clone.clone(),
                    closed: AtomicBool::new(false),
                    alive: Arc::clone(&alive),
                    cancel_tx,
                    accept_task: Mutex::new(None),
                    standalone_session: Mutex::new((!reused_live_session).then(|| session.clone())),
                    runtime_handle: runtime_for_task.clone(),
                    active_tunnels: Arc::clone(&active_tunnels),
                });

                let accept_task = runtime_for_task.spawn(run_ephemeral_accept_loop(
                    listener,
                    session,
                    req_clone.remote_host.clone(),
                    req_clone.remote_port,
                    Arc::clone(&alive),
                    cancel_rx,
                    Arc::clone(&closer),
                ));
                *closer.accept_task.lock() = Some(accept_task);

                // Atomically serialize registration against `close_all()` and deactivation under
                // `active_tunnels.lock()` so an in-flight setup task can never leak a listener or
                // standalone SSH session after deactivate().
                let registered = {
                    let mut state = active_tunnels.lock();
                    if state.shutdown || !shared_ref.read().active {
                        false
                    } else {
                        state
                            .tunnels
                            .insert(tunnel_id_clone.clone(), Arc::clone(&closer));
                        true
                    }
                };
                if !registered {
                    closer.close();
                    return Err(SshJumpTunnelError::ServiceUnavailable);
                }

                tracing::info!(
                    tunnel_id = %tunnel_id_clone,
                    ssh_host = %ssh_host_label,
                    local_addr = %local_addr,
                    remote_host = %req_clone.remote_host,
                    remote_port = req_clone.remote_port,
                    reused_live_session,
                    "ephemeral SSH -L tunnel ready"
                );

                let closer_dyn: Arc<dyn EphemeralTunnelCloser> = closer;
                Ok(EphemeralTunnelHandle::new(
                    local_addr,
                    tunnel_id_clone,
                    &req_clone,
                    ssh_host_label,
                    reused_live_session,
                    closer_dyn,
                ))
            });

            let mut setup_guard = AbortOnDrop::new(setup_task);
            let join_res = if let Some(cancel_notify) = cancel {
                let cancelled = cancel_notify.notified();
                tokio::pin!(cancelled);
                cancelled.as_mut().enable();
                let Some(handle_ref) = setup_guard.handle.as_mut() else {
                    return Err(SshJumpTunnelError::Cancelled);
                };
                tokio::select! {
                    biased;
                    () = cancelled => {
                        // setup_guard drops here and aborts the spawned setup task.
                        return Err(SshJumpTunnelError::Cancelled);
                    }
                    res = tokio::time::timeout(timeout, handle_ref) => {
                        let _ = setup_guard.take();
                        res
                    }
                }
            } else {
                let Some(handle_ref) = setup_guard.handle.as_mut() else {
                    return Err(SshJumpTunnelError::Cancelled);
                };
                let res = tokio::time::timeout(timeout, handle_ref).await;
                let _ = setup_guard.take();
                res
            };

            match join_res {
                Ok(Ok(Ok(handle))) => Ok(handle),
                Ok(Ok(Err(err))) => Err(err),
                Ok(Err(join_err)) => Err(SshJumpTunnelError::ConnectionFailed(format!(
                    "ephemeral tunnel setup task aborted: {join_err}"
                ))),
                Err(_) => Err(SshJumpTunnelError::TimedOut(timeout)),
            }
        })
    }

    fn close_all(&self) {
        let closers: Vec<Arc<EphemeralTunnelCloserImpl>> = {
            let mut state = self.active_tunnels.lock();
            state.shutdown = true;
            state.tunnels.drain().map(|(_, closer)| closer).collect()
        };
        for closer in closers {
            closer.close();
        }
    }
}

fn map_transport_error(err: TransportError) -> SshJumpTunnelError {
    match err {
        TransportError::Closed => SshJumpTunnelError::Cancelled,
        other => SshJumpTunnelError::ConnectionFailed(other.to_string()),
    }
}

async fn run_ephemeral_accept_loop(
    listener: TcpListener,
    session: LiveSshSession,
    remote_host: String,
    remote_port: u16,
    alive: Arc<AtomicBool>,
    mut cancel_rx: watch::Receiver<bool>,
    closer: Arc<EphemeralTunnelCloserImpl>,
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
                tracing::debug!(?err, "ephemeral tunnel accept error");
                continue;
            }
        };
        // Defense in depth: strictly accept loopback peers only.
        if !peer_addr.ip().is_loopback() {
            tracing::warn!(%peer_addr, "rejecting non-loopback peer on ephemeral SSH tunnel");
            drop(local_stream);
            continue;
        }
        let _ = local_stream.set_nodelay(true);

        let session = session.clone();
        let remote_host = remote_host.clone();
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
                    tracing::debug!(
                        ?err,
                        %remote_host,
                        remote_port,
                        "ephemeral tunnel direct-tcpip open failed"
                    );
                    return;
                }
            };
            let mut local_io = local_stream;
            let mut remote_io = channel.into_stream();
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut local_io, &mut remote_io) => {}
                () = wait_cancel(&mut conn_cancel) => {}
            }
        });
    }

    // Explicitly close the listening socket immediately upon exit.
    drop(listener);
    alive.store(false, Ordering::Release);
    closer
        .active_tunnels
        .lock()
        .tunnels
        .remove(&closer.tunnel_id);
    let standalone = closer.standalone_session.lock().take();
    if let Some(standalone) = standalone {
        standalone.disconnect().await;
    }
}

async fn wait_cancel(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn close_all_permanently_shuts_down_provider_even_while_shared_active() {
        let shared = Arc::new(RwLock::new(SshSharedState {
            active: true,
            ..Default::default()
        }));
        let provider = SshEphemeralTunnelProvider::new(Arc::clone(&shared));
        assert!(provider.is_available());

        // Calling close_all() atomically marks shutdown=true so even if `shared.active`
        // were still observed true concurrently, no new tunnel can ever be opened or registered.
        provider.close_all();
        assert!(!provider.is_available());
        assert_eq!(provider.list_hosts(), Vec::new());
        assert_eq!(provider.active_tunnel_count(), 0);

        let err = provider
            .open_tunnel(
                EphemeralTunnelRequest::new("any-host", "127.0.0.1", 5432),
                None,
            )
            .await
            .expect_err("shut-down provider must reject open_tunnel");
        assert_eq!(err, SshJumpTunnelError::ServiceUnavailable);
        assert_eq!(provider.active_tunnel_count(), 0);
    }
}
