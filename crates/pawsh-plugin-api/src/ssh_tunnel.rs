//! Decoupled ephemeral SSH `-L` jump-tunnel service (`SshJumpTunnelProvider`) for
//! cross-plugin tunneling (`pawsh.rdp`, `pawsh.vnc`, `pawsh.ssh_tunnels`) with zero
//! compile-time dependencies on `pawsh-ssh` or `pawsh-plugin-ssh`.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::sync::Notify;

/// Read-only summary of a saved or `~/.ssh/config`-imported SSH host exposed by
/// [`SshJumpTunnelProvider`] so peer plugins can render a "Via SSH host" picker with zero
/// compile-time coupling to `pawsh-ssh` or `pawsh-plugin-ssh`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshJumpHostSummary {
    /// Stable SSH host profile ID (`ProfileId` string).
    pub id: String,
    /// Human-readable display label (e.g. `"Prod Bastion"`).
    pub name: String,
    /// Remote SSH hostname or IP address.
    pub host: String,
    /// Remote SSH port (typically `22`).
    pub port: u16,
    /// Configured SSH login username.
    pub username: String,
    /// Optional `ProxyJump` chain configured on this SSH host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<String>,
    /// `true` when at least one connected SSH session for this host is already open (reusable).
    pub has_live_session: bool,
}

impl SshJumpHostSummary {
    /// Compact `user@host[:port]` address label suitable for pickers and tooltips.
    pub fn display_address(&self) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == 22 {
            if self.username.is_empty() {
                host
            } else {
                format!("{}@{host}", self.username)
            }
        } else if self.username.is_empty() {
            format!("{host}:{}", self.port)
        } else {
            format!("{}@{host}:{}", self.username, self.port)
        }
    }
}

/// Request parameters for opening a loopback-only (`127.0.0.1:0`) ephemeral `-L` forward through
/// a saved or imported SSH host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EphemeralTunnelRequest {
    /// Target SSH host profile ID (matching [`SshJumpHostSummary::id`]).
    pub ssh_host_id: String,
    /// Target remote hostname or IP reachable from the SSH host (e.g. `"127.0.0.1"`, `"db.internal"`).
    pub remote_host: String,
    /// Target remote TCP port reachable from the SSH host (e.g. `3389`, `5900`, `5432`).
    pub remote_port: u16,
    /// Timeout covering SSH connection / ProxyJump establishment and local bind setup.
    pub timeout: Duration,
    /// Short purpose tag for tracing/diagnostics (e.g. `"rdp"`, `"vnc"`, `"postgres"`).
    pub purpose: String,
}

impl EphemeralTunnelRequest {
    pub fn new(
        ssh_host_id: impl Into<String>,
        remote_host: impl Into<String>,
        remote_port: u16,
    ) -> Self {
        Self {
            ssh_host_id: ssh_host_id.into(),
            remote_host: remote_host.into(),
            remote_port,
            timeout: Duration::from_secs(15),
            purpose: String::new(),
        }
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = purpose.into();
        self
    }
}

/// Errors produced when requesting or establishing an ephemeral SSH `-L` tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SshJumpTunnelError {
    #[error("SSH tunnel service is unavailable (enable the SSH plugin)")]
    ServiceUnavailable,
    #[error("SSH host '{0}' was not found")]
    HostNotFound(String),
    #[error("invalid tunnel target: {0}")]
    InvalidTarget(String),
    #[error("SSH tunnel setup timed out after {}s", .0.as_secs().max(1))]
    TimedOut(Duration),
    #[error("SSH tunnel setup cancelled")]
    Cancelled,
    #[error("SSH tunnel failed: {0}")]
    ConnectionFailed(String),
}

/// Lifecycle teardown hook backing an [`EphemeralTunnelHandle`].
pub trait EphemeralTunnelCloser: Send + Sync {
    /// Idempotently closes the loopback TCP listener, aborts forwarded streams, and disconnects
    /// any dedicated tunnel-only SSH transport.
    fn close(&self);

    /// Returns `true` while the loopback listener and underlying SSH transport remain alive.
    fn is_alive(&self) -> bool;
}

/// RAII handle owning an active loopback-only (`127.0.0.1:<ephemeral>`) SSH `-L` tunnel.
///
/// Dropping this handle (or calling [`Self::close`]) deterministically closes the listening port
/// and tears down any dedicated standalone SSH session opened for this tunnel.
pub struct EphemeralTunnelHandle {
    pub local_addr: SocketAddr,
    pub tunnel_id: String,
    pub ssh_host_id: String,
    pub ssh_host_label: String,
    pub remote_host: String,
    pub remote_port: u16,
    pub reused_live_session: bool,
    closer: Arc<dyn EphemeralTunnelCloser>,
}

impl EphemeralTunnelHandle {
    pub fn new(
        local_addr: SocketAddr,
        tunnel_id: impl Into<String>,
        req: &EphemeralTunnelRequest,
        ssh_host_label: impl Into<String>,
        reused_live_session: bool,
        closer: Arc<dyn EphemeralTunnelCloser>,
    ) -> Self {
        Self {
            local_addr,
            tunnel_id: tunnel_id.into(),
            ssh_host_id: req.ssh_host_id.clone(),
            ssh_host_label: ssh_host_label.into(),
            remote_host: req.remote_host.clone(),
            remote_port: req.remote_port,
            reused_live_session,
            closer,
        }
    }

    /// Loopback `127.0.0.1:<port>` endpoint string ready to dial or copy to clipboard.
    #[inline]
    pub fn local_endpoint(&self) -> String {
        format!("127.0.0.1:{}", self.local_addr.port())
    }

    /// Human-readable status badge text (`"via <ssh-host> -> 127.0.0.1:<port>"`).
    #[inline]
    pub fn status_badge_label(&self) -> String {
        format!("via {} -> {}", self.ssh_host_label, self.local_endpoint())
    }

    /// Returns `true` while the loopback listener and SSH transport remain active.
    #[inline]
    pub fn is_alive(&self) -> bool {
        self.closer.is_alive()
    }

    /// Deterministically closes the tunnel immediately (also executed automatically on `Drop`).
    #[inline]
    pub fn close(&self) {
        self.closer.close();
    }
}

impl Drop for EphemeralTunnelHandle {
    fn drop(&mut self) {
        self.closer.close();
    }
}

impl fmt::Debug for EphemeralTunnelHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EphemeralTunnelHandle")
            .field("tunnel_id", &self.tunnel_id)
            .field("local_addr", &self.local_addr)
            .field("ssh_host_id", &self.ssh_host_id)
            .field("ssh_host_label", &self.ssh_host_label)
            .field("remote_host", &self.remote_host)
            .field("remote_port", &self.remote_port)
            .field("reused_live_session", &self.reused_live_session)
            .field("alive", &self.is_alive())
            .finish_non_exhaustive()
    }
}

/// Decoupled ephemeral SSH `-L` tunnel service registered by `pawsh.ssh` in
/// [`crate::ServiceRegistry`] and consumed by `pawsh.rdp`, `pawsh.vnc`, and `pawsh.ssh_tunnels`
/// with **zero** cross-plugin compile-time dependencies.
pub trait SshJumpTunnelProvider: Send + Sync {
    /// Returns `true` while the backing SSH plugin is active and able to open tunnels.
    fn is_available(&self) -> bool {
        true
    }

    /// Lists all saved and imported SSH hosts available as jump/tunnel hops.
    fn list_hosts(&self) -> Vec<SshJumpHostSummary>;

    /// Looks up a single SSH host summary by its profile ID.
    fn find_host(&self, ssh_host_id: &str) -> Option<SshJumpHostSummary> {
        self.list_hosts().into_iter().find(|h| h.id == ssh_host_id)
    }

    /// Opens an ephemeral loopback (`127.0.0.1:0`) `-L` forward through `req.ssh_host_id` to
    /// `(req.remote_host, req.remote_port)`.
    ///
    /// Implementations must:
    /// - Bind strictly to loopback (`127.0.0.1:0`, never `0.0.0.0`).
    /// - Reuse an existing live SSH session when available, or dial the SSH host with full
    ///   `ProxyJump` and OS credential store support.
    /// - Respect `req.timeout` and cooperative cancellation (`cancel` notify or dropped future).
    /// - Return an RAII [`EphemeralTunnelHandle`] that deterministically closes the listener and
    ///   tears down any dedicated tunnel-only SSH session on drop/close.
    fn open_tunnel<'a>(
        &'a self,
        req: EphemeralTunnelRequest,
        cancel: Option<Arc<Notify>>,
    ) -> Pin<Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>>;

    /// Deterministically closes every active ephemeral tunnel owned by this provider.
    fn close_all(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServiceRegistry;
    use pawsh_core::PluginId;
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct TestCloser {
        alive: AtomicBool,
        close_calls: AtomicUsize,
    }

    impl TestCloser {
        fn new() -> Self {
            Self {
                alive: AtomicBool::new(true),
                close_calls: AtomicUsize::new(0),
            }
        }
    }

    impl EphemeralTunnelCloser for TestCloser {
        fn close(&self) {
            self.alive.store(false, Ordering::Release);
            self.close_calls.fetch_add(1, Ordering::AcqRel);
        }

        fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }
    }

    struct StubProvider {
        closer: Arc<TestCloser>,
    }

    impl SshJumpTunnelProvider for StubProvider {
        fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
            vec![SshJumpHostSummary {
                id: "bastion-1".to_string(),
                name: "Prod Bastion".to_string(),
                host: "bastion.example.com".to_string(),
                port: 2222,
                username: "ops".to_string(),
                jump_host: Some("edge-gw".to_string()),
                has_live_session: true,
            }]
        }

        fn open_tunnel<'a>(
            &'a self,
            req: EphemeralTunnelRequest,
            _cancel: Option<Arc<Notify>>,
        ) -> Pin<
            Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>,
        > {
            let closer = Arc::clone(&self.closer);
            Box::pin(async move {
                Ok(EphemeralTunnelHandle::new(
                    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 41234),
                    "tun-1",
                    &req,
                    "Prod Bastion",
                    true,
                    closer,
                ))
            })
        }
    }

    #[test]
    fn ephemeral_tunnel_handle_raii_drop_closes_and_formats_badge() {
        let closer = Arc::new(TestCloser::new());
        let provider: Arc<dyn SshJumpTunnelProvider> = Arc::new(StubProvider {
            closer: Arc::clone(&closer),
        });
        let reg = ServiceRegistry::new();
        reg.register(PluginId::new("pawsh.ssh"), Arc::new(provider));

        let resolved = reg
            .get::<Arc<dyn SshJumpTunnelProvider>>()
            .expect("registered provider");
        let hosts = resolved.list_hosts();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].display_address(), "ops@bastion.example.com:2222");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");
        let handle = rt
            .block_on(resolved.open_tunnel(
                EphemeralTunnelRequest::new("bastion-1", "10.0.1.5", 3389).with_purpose("rdp"),
                None,
            ))
            .expect("open tunnel");
        assert!(handle.is_alive());
        assert_eq!(handle.local_endpoint(), "127.0.0.1:41234");
        assert_eq!(
            handle.status_badge_label(),
            "via Prod Bastion -> 127.0.0.1:41234"
        );

        drop(handle);
        assert!(!closer.is_alive());
        assert_eq!(closer.close_calls.load(Ordering::Acquire), 1);

        reg.unregister_owner(&PluginId::new("pawsh.ssh"));
        assert!(reg.get::<Arc<dyn SshJumpTunnelProvider>>().is_none());
    }
}
