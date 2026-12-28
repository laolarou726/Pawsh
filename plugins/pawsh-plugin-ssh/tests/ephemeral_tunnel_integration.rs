//! End-to-end loopback SSH server integration tests for `SshEphemeralTunnelProvider`
//! (`SshJumpTunnelProvider` in `ServiceRegistry`):
//! - Loopback-only `127.0.0.1:<ephemeral>` bind (never `0.0.0.0`)
//! - TCP forwarding over SSH `direct-tcpip` (`-L`) to mock RDP/VNC/DB backends
//! - Full 2-hop `ProxyJump` forwarding (`bastion -> target -> backend`)
//! - Live SSH session reuse when an existing session is registered in `SshSessionRegistry`
//! - Deterministic listener teardown on `EphemeralTunnelHandle` drop / explicit close
//! - Clean teardown and `ServiceUnavailable` on `pawsh.ssh` hot-disable (`deactivate_plugin`)

use parking_lot::RwLock;
use pawsh_plugin_api::{
    AsyncRuntimeService, EphemeralTunnelRequest, PluginHost, PluginsConfig, SshJumpTunnelError,
    SshJumpTunnelProvider,
};
use pawsh_plugin_ssh::{SshEphemeralTunnelProvider, SshPlugin, SshSharedState};
use pawsh_ssh::{
    CredentialKey, InMemoryCredentialStore, KnownHostsStore, SshAuthMethod, SshClient,
    SshConnectOptions, SshProfile, SshSessionRegistry,
};
use russh::Channel;
use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
use ssh_key::{Algorithm, PrivateKey};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let d = std::env::temp_dir().join(format!(
        "pawsh-ephemeral-tun-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&d).expect("create temp test dir");
    d
}

#[derive(Clone)]
struct LoopbackSshServer {
    password: String,
    connections: Arc<AtomicU32>,
}

struct LoopbackSshConn {
    cfg: LoopbackSshServer,
}

impl server::Server for LoopbackSshServer {
    type Handler = LoopbackSshConn;

    fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
        self.connections.fetch_add(1, Ordering::AcqRel);
        LoopbackSshConn { cfg: self.clone() }
    }
}

impl server::Handler for LoopbackSshConn {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == "tester" && password == self.cfg.password {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::Reject {
                proceed_with_methods: None,
                partial_success: false,
            })
        }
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
}

async fn start_mock_ssh_server(
    password: &str,
) -> (
    SocketAddr,
    ssh_key::PublicKey,
    Arc<AtomicU32>,
    tokio::task::JoinHandle<()>,
) {
    let host_key = PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519)
        .expect("generate ed25519 host key");
    let pub_key = host_key.public_key().clone();
    let mut methods = russh::MethodSet::empty();
    methods.push(russh::MethodKind::Password);
    let mut server_cfg = server::Config::default();
    server_cfg.keys = vec![host_key];
    server_cfg.methods = methods;
    server_cfg.auth_rejection_time = Duration::from_millis(10);
    server_cfg.auth_rejection_time_initial = Some(Duration::from_millis(0));
    let cfg = Arc::new(server_cfg);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ssh listener");
    let addr = listener.local_addr().expect("mock ssh local_addr");
    let connections = Arc::new(AtomicU32::new(0));
    let mut srv = LoopbackSshServer {
        password: password.to_string(),
        connections: Arc::clone(&connections),
    };
    let task = tokio::spawn(async move {
        let _ = srv.run_on_socket(cfg, &listener).await;
    });
    (addr, pub_key, connections, task)
}

/// Spawns a local TCP echo server with a fixed response prefix (simulating a mock RDP/VNC/DB backend).
async fn start_mock_backend(prefix: &'static str) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock backend");
    let addr = listener.local_addr().expect("mock backend local_addr");
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                if let Ok(n) = stream.read(&mut buf).await
                    && n > 0
                {
                    let mut out = Vec::with_capacity(prefix.len() + n);
                    out.extend_from_slice(prefix.as_bytes());
                    out.extend_from_slice(&buf[..n]);
                    let _ = stream.write_all(&out).await;
                }
            });
        }
    });
    (addr, task)
}

async fn assert_port_closed(addr: SocketAddr) {
    let mut closed = false;
    for _ in 0..40 {
        if TcpStream::connect(addr).await.is_err() {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(
        closed,
        "expected ephemeral tunnel port {addr} to be closed after teardown"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ephemeral_tunnel_forwards_tcp_over_proxyjump_and_closes_port_on_drop() {
        let dir = temp_dir("proxyjump");
        let kh_path = dir.join("known_hosts");
        let known_hosts = KnownHostsStore::at_path(kh_path);

        let (jump_addr, jump_key, jump_conns, jump_srv) = start_mock_ssh_server("jump-pass").await;
        let (target_addr, target_key, target_conns, target_srv) =
            start_mock_ssh_server("target-pass").await;
        let (backend_addr, backend_task) = start_mock_backend("BACKEND:").await;

        known_hosts
            .trust_and_append("127.0.0.1", jump_addr.port(), &jump_key)
            .expect("record jump host key");
        known_hosts
            .trust_and_append("127.0.0.1", target_addr.port(), &target_key)
            .expect("record target host key");

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        cred_store.insert_sync(
            &CredentialKey::password("127.0.0.1", jump_addr.port(), "tester"),
            "jump-pass",
        );
        cred_store.insert_sync(
            &CredentialKey::password("127.0.0.1", target_addr.port(), "tester"),
            "target-pass",
        );

        let mut jump_profile = SshProfile::new("bastion", "127.0.0.1", "tester");
        jump_profile.port = jump_addr.port();
        jump_profile.auth = SshAuthMethod::Password;
        jump_profile.ssh_config_alias = Some("bastion".to_string());

        let mut target_profile = SshProfile::new("internal-gw", "127.0.0.1", "tester");
        target_profile.port = target_addr.port();
        target_profile.auth = SshAuthMethod::Password;
        target_profile.jump_host = Some("bastion".to_string());

        let target_id = target_profile.id.as_str().to_string();

        let shared = Arc::new(RwLock::new(SshSharedState {
            active: true,
            credential_store: cred_store,
            session_registry: Arc::new(SshSessionRegistry::new()),
            ssh_config_path_override: Some(dir.join("missing_ssh_config")),
            runtime_handle: Some(tokio::runtime::Handle::current()),
            ..Default::default()
        }));
        {
            let mut st = shared.write();
            st.upsert_saved_profile(jump_profile);
            st.upsert_saved_profile(target_profile);
        }

        let provider =
            SshEphemeralTunnelProvider::new(Arc::clone(&shared)).with_known_hosts(known_hosts);
        assert!(provider.is_available());
        let hosts = provider.list_hosts();
        assert_eq!(hosts.len(), 2);

        // Open ephemeral -L tunnel via 2-hop ProxyJump (bastion -> internal-gw -> mock backend).
        let handle = provider
            .open_tunnel(
                EphemeralTunnelRequest::new(&target_id, "127.0.0.1", backend_addr.port())
                    .with_timeout(Duration::from_secs(10))
                    .with_purpose("rdp"),
                None,
            )
            .await
            .expect("open ProxyJump ephemeral tunnel");

        assert_eq!(handle.local_addr.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_ne!(handle.local_addr.port(), 0);
        assert!(!handle.reused_live_session);
        assert!(handle.is_alive());
        assert_eq!(provider.active_tunnel_count(), 1);
        assert_eq!(
            handle.status_badge_label(),
            format!("via internal-gw -> 127.0.0.1:{}", handle.local_addr.port())
        );
        assert_eq!(jump_conns.load(Ordering::Acquire), 1);
        assert_eq!(target_conns.load(Ordering::Acquire), 1);

        // Send TCP traffic through the ephemeral loopback forward and verify roundtrip via backend!
        let mut client = TcpStream::connect(handle.local_addr)
            .await
            .expect("connect to ephemeral tunnel");
        client.write_all(b"ping-rdp").await.expect("write payload");
        let mut resp = [0u8; 64];
        let n = client.read(&mut resp).await.expect("read response");
        assert_eq!(&resp[..n], b"BACKEND:ping-rdp");
        drop(client);

        // Drop the RAII handle -> listening port MUST close deterministically!
        let bound_addr = handle.local_addr;
        drop(handle);
        assert_eq!(provider.active_tunnel_count(), 0);
        assert_port_closed(bound_addr).await;

        jump_srv.abort();
        target_srv.abort();
        backend_task.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ephemeral_tunnel_reuses_live_session_and_hot_disable_tears_down_cleanly() {
        let dir = temp_dir("reuse-and-disable");
        let kh_path = dir.join("known_hosts");
        let known_hosts = KnownHostsStore::at_path(kh_path);

        let (ssh_addr, ssh_key, ssh_conns, ssh_srv) = start_mock_ssh_server("live-pass").await;
        let (backend_addr, backend_task) = start_mock_backend("PG:").await;

        known_hosts
            .trust_and_append("127.0.0.1", ssh_addr.port(), &ssh_key)
            .expect("record host key");

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        cred_store.insert_sync(
            &CredentialKey::password("127.0.0.1", ssh_addr.port(), "tester"),
            "live-pass",
        );

        let mut ssh_profile = SshProfile::new("prod-db-bastion", "127.0.0.1", "tester");
        ssh_profile.port = ssh_addr.port();
        ssh_profile.auth = SshAuthMethod::Password;
        let ssh_profile_id = ssh_profile.id.as_str().to_string();

        let session_registry = Arc::new(SshSessionRegistry::new());
        let live_session = SshClient::connect(
            ssh_profile.clone(),
            SshConnectOptions {
                known_hosts: known_hosts.clone(),
                credential_store: cred_store.clone(),
                register_in: Some(Arc::clone(&session_registry)),
                ..SshConnectOptions::default()
            },
        )
        .await
        .expect("establish existing live SSH session");
        assert_eq!(ssh_conns.load(Ordering::Acquire), 1);

        let shared = Arc::new(RwLock::new(SshSharedState {
            credential_store: cred_store,
            session_registry: Arc::clone(&session_registry),
            ssh_config_path_override: Some(dir.join("missing_ssh_config")),
            ..Default::default()
        }));
        shared.write().upsert_saved_profile(ssh_profile);

        // Register SshPlugin via PluginHost and resolve SshJumpTunnelProvider from ServiceRegistry.
        let mut host = PluginHost::new();
        host.services().register_core(Arc::new(AsyncRuntimeService(
            tokio::runtime::Handle::current(),
        )));
        let plugin_id = host
            .register(Box::new(SshPlugin::new(Arc::clone(&shared))))
            .expect("register SshPlugin");
        host.activate_plugin(&plugin_id, &PluginsConfig::default(), &dir)
            .expect("activate SshPlugin");

        // Re-add our profile after activate_plugin loaded empty TOML config.
        shared
            .write()
            .upsert_saved_profile(live_session.profile().clone());

        let provider = host
            .services()
            .get::<Arc<dyn SshJumpTunnelProvider>>()
            .expect("SshJumpTunnelProvider registered in ServiceRegistry");
        assert!(provider.is_available());

        let listed = provider.list_hosts();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].has_live_session);

        // Opening tunnel MUST reuse the already-connected live session (still 1 SSH connection total!).
        let handle = provider
            .open_tunnel(
                EphemeralTunnelRequest::new(&ssh_profile_id, "127.0.0.1", backend_addr.port())
                    .with_purpose("postgres"),
                None,
            )
            .await
            .expect("open tunnel reusing live session");
        assert!(handle.reused_live_session);
        assert_eq!(
            ssh_conns.load(Ordering::Acquire),
            1,
            "must reuse existing live SSH session without opening a second SSH connection"
        );

        let mut client = TcpStream::connect(handle.local_addr)
            .await
            .expect("connect to reused-session tunnel");
        client.write_all(b"SELECT 1").await.expect("write query");
        let mut resp = [0u8; 64];
        let n = client.read(&mut resp).await.expect("read query reply");
        assert_eq!(&resp[..n], b"PG:SELECT 1");
        drop(client);

        // Hot-disable `pawsh.ssh` -> service purged, active tunnel closed deterministically!
        let bound_addr = handle.local_addr;
        host.deactivate_plugin(&plugin_id)
            .expect("deactivate SshPlugin");
        assert!(
            host.services()
                .get::<Arc<dyn SshJumpTunnelProvider>>()
                .is_none(),
            "ServiceRegistry must purge SshJumpTunnelProvider on deactivate"
        );
        assert!(!provider.is_available());
        assert!(!handle.is_alive());
        assert_port_closed(bound_addr).await;

        // Subsequent tunnel requests on the stale Arc fail immediately with ServiceUnavailable.
        let err = provider
            .open_tunnel(
                EphemeralTunnelRequest::new(&ssh_profile_id, "127.0.0.1", backend_addr.port()),
                None,
            )
            .await
            .expect_err("disabled provider must reject open_tunnel");
        assert_eq!(err, SshJumpTunnelError::ServiceUnavailable);

        live_session.disconnect().await;
        ssh_srv.abort();
        backend_task.abort();
        let _ = fs::remove_dir_all(&dir);
    }
}
