//! End-to-end runtime integration tests for OpenSSH config completeness (`StrictHostKeyChecking`,
//! `UserKnownHostsFile`/`GlobalKnownHostsFile`/`HostKeyAlias`, `ConnectTimeout`,
//! `ConnectionAttempts`, `RemoteCommand` + `RequestTTY`, `AddKeysToAgent`) and per-host
//! `legacy_compatibility` crypto negotiation against real in-process `russh` servers.

use parking_lot::Mutex;
use pawsh_core::{ConnectionState, SessionControlEvent, SessionId, SessionTransport, TerminalSize};
use pawsh_ssh::credentials::{
    CredentialKey, CredentialStore, InMemoryCredentialStore, SecretString,
};
use pawsh_ssh::{
    AddKeysToAgent, HostKeyDecision, KnownHostsStore, ReconnectPolicy, RequestTty,
    SshAgentPreference, SshAuthMethod, SshPluginEvent, SshProfile, SshTransport,
    StrictHostKeyChecking,
};
use russh::server::{self, Auth, Msg as ServerMsg, Server as _, Session as ServerSession};
use russh::{Channel, ChannelId, MethodKind, MethodSet, Preferred, cipher, kex, mac};
use ssh_key::{Algorithm, LineEnding, PrivateKey};
use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pawsh-p44-runtime-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[derive(Clone, Default)]
struct ObservedServerEvents {
    pty_requests: Arc<AtomicUsize>,
    shell_requests: Arc<AtomicUsize>,
    exec_commands: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct RuntimeTestServer {
    expected_password: Option<String>,
    allowed_pubkey: Option<ssh_key::PublicKey>,
    observed: ObservedServerEvents,
}

struct RuntimeTestConn {
    cfg: RuntimeTestServer,
    channels: HashMap<ChannelId, Channel<ServerMsg>>,
}

impl server::Server for RuntimeTestServer {
    type Handler = RuntimeTestConn;

    fn new_client(&mut self, _peer_addr: Option<SocketAddr>) -> Self::Handler {
        RuntimeTestConn {
            cfg: self.clone(),
            channels: HashMap::new(),
        }
    }
}

impl server::Handler for RuntimeTestConn {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        if user == "tester" && self.cfg.expected_password.as_deref() == Some(password) {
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

    async fn env_request(
        &mut self,
        channel: ChannelId,
        _name: &str,
        _value: &str,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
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
        self.cfg
            .observed
            .pty_requests
            .fetch_add(1, Ordering::SeqCst);
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        self.cfg
            .observed
            .shell_requests
            .fetch_add(1, Ordering::SeqCst);
        session.channel_success(channel)?;
        session.data(channel, b"SHELL_READY\r\n".as_slice())?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut ServerSession,
    ) -> Result<(), Self::Error> {
        let cmd = String::from_utf8_lossy(data).to_string();
        self.cfg.observed.exec_commands.lock().push(cmd.clone());
        session.channel_success(channel)?;
        session.data(channel, format!("EXEC:{cmd}\n").into_bytes())?;
        session.exit_status_request(channel, 0)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }
}

async fn spawn_server(
    server_key: PrivateKey,
    preferred: Preferred,
    srv: RuntimeTestServer,
) -> (u16, tokio::task::JoinHandle<()>) {
    let mut methods = MethodSet::empty();
    if srv.expected_password.is_some() {
        methods.push(MethodKind::Password);
    }
    if srv.allowed_pubkey.is_some() {
        methods.push(MethodKind::PublicKey);
    }
    let mut cfg = server::Config::default();
    cfg.keys = vec![server_key];
    cfg.methods = methods;
    cfg.preferred = preferred;
    cfg.auth_rejection_time = Duration::from_millis(5);
    let config = Arc::new(cfg);
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback listener");
    let port = listener.local_addr().expect("listener local addr").port();
    let handle = tokio::spawn(async move {
        let mut s = srv;
        let _ = s.run_on_socket(config, &listener).await;
    });
    (port, handle)
}

async fn store_pw(store: &InMemoryCredentialStore, host: &str, port: u16, user: &str, pw: &str) {
    store
        .store(
            &CredentialKey::password(host, port, user),
            &SecretString::new(pw.to_string()),
        )
        .await
        .expect("store test password");
}

async fn wait_for_terminal_state(
    control_rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionControlEvent>,
) -> ConnectionState {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), control_rx.recv()).await {
            Ok(Some(SessionControlEvent::StateChanged(
                state @ (ConnectionState::Connected | ConnectionState::Failed { .. }),
            ))) => return state,
            Ok(Some(_)) | Err(_) => {}
            Ok(None) => break,
        }
    }
    ConnectionState::Disconnected {
        reason: Some("timed out waiting for state".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn strict_host_key_checking_yes_accept_new_no_and_host_key_alias_end_to_end() {
        let dir = unique_temp_dir("strict-kh");
        let user_kh = dir.join("user_known_hosts");
        let global_kh = dir.join("global_known_hosts");

        let key1 =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let key2 =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        let (port1, task1) = spawn_server(
            key1.clone(),
            Preferred::default(),
            RuntimeTestServer {
                expected_password: Some("pw".into()),
                allowed_pubkey: None,
                observed: ObservedServerEvents::default(),
            },
        )
        .await;
        store_pw(&cred_store, "127.0.0.1", port1, "tester", "pw").await;

        // 1. StrictHostKeyChecking=yes refuses unknown host immediately without prompting.
        let mut p_yes = SshProfile::new("yes-box", "127.0.0.1", "tester");
        p_yes.port = port1;
        p_yes.auth = SshAuthMethod::Password;
        p_yes.strict_host_key_checking = StrictHostKeyChecking::Yes;
        p_yes.user_known_hosts_files = Some(vec![user_kh.clone()]);
        p_yes.host_key_alias = Some("my-router-alias".into());
        p_yes.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_yes = SshTransport::with_known_hosts(
            SessionId::new(),
            p_yes,
            KnownHostsStore::at_path(dir.join("unused_default")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams_yes = t_yes.start(TerminalSize::new(80, 24)).await.unwrap();
        assert!(matches!(
            wait_for_terminal_state(&mut streams_yes.control_rx).await,
            ConnectionState::Failed { .. }
        ));

        // 2. StrictHostKeyChecking=accept-new auto-accepts unknown host and saves under HostKeyAlias.
        let mut p_an = SshProfile::new("an-box", "127.0.0.1", "tester");
        p_an.port = port1;
        p_an.auth = SshAuthMethod::Password;
        p_an.strict_host_key_checking = StrictHostKeyChecking::AcceptNew;
        p_an.user_known_hosts_files = Some(vec![user_kh.clone()]);
        p_an.host_key_alias = Some("my-router-alias".into());
        p_an.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_an = SshTransport::with_known_hosts(
            SessionId::new(),
            p_an,
            KnownHostsStore::at_path(dir.join("unused_default")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams_an = t_an.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut streams_an.control_rx).await,
            ConnectionState::Connected
        );
        t_an.close().await.unwrap();

        let saved = std::fs::read_to_string(&user_kh).unwrap();
        assert!(
            saved.starts_with("my-router-alias ssh-ed25519 "),
            "expected HostKeyAlias entry in custom UserKnownHostsFile, got: {saved}"
        );

        // 3. Spin up server #2 with a DIFFERENT host key (key2) and reuse same HostKeyAlias:
        //    `accept-new` MUST refuse the changed key!
        let (port2, task2) = spawn_server(
            key2.clone(),
            Preferred::default(),
            RuntimeTestServer {
                expected_password: Some("pw".into()),
                allowed_pubkey: None,
                observed: ObservedServerEvents::default(),
            },
        )
        .await;
        store_pw(&cred_store, "127.0.0.1", port2, "tester", "pw").await;

        let mut p_mismatch = SshProfile::new("an-mismatch", "127.0.0.1", "tester");
        p_mismatch.port = port2;
        p_mismatch.auth = SshAuthMethod::Password;
        p_mismatch.strict_host_key_checking = StrictHostKeyChecking::AcceptNew;
        p_mismatch.user_known_hosts_files = Some(vec![user_kh.clone()]);
        p_mismatch.host_key_alias = Some("my-router-alias".into());
        p_mismatch.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_mm = SshTransport::with_known_hosts(
            SessionId::new(),
            p_mismatch,
            KnownHostsStore::at_path(dir.join("unused_default")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams_mm = t_mm.start(TerminalSize::new(80, 24)).await.unwrap();
        assert!(matches!(
            wait_for_terminal_state(&mut streams_mm.control_rx).await,
            ConnectionState::Failed { .. }
        ));

        // 4. `StrictHostKeyChecking=no` bypasses even the mismatched key cleanly.
        let mut p_no = SshProfile::new("no-box", "127.0.0.1", "tester");
        p_no.port = port2;
        p_no.auth = SshAuthMethod::Password;
        p_no.strict_host_key_checking = StrictHostKeyChecking::No;
        p_no.user_known_hosts_files = Some(vec![user_kh.clone()]);
        p_no.host_key_alias = Some("my-router-alias".into());
        p_no.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_no = SshTransport::with_known_hosts(
            SessionId::new(),
            p_no,
            KnownHostsStore::at_path(dir.join("unused_default")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams_no = t_no.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut streams_no.control_rx).await,
            ConnectionState::Connected
        );
        t_no.close().await.unwrap();

        // 5. GlobalKnownHostsFile trusts key2 read-only even when UserKnownHostsFile=none.
        std::fs::write(
            &global_kh,
            format!(
                "[127.0.0.1]:{port2} {}\n",
                key2.public_key().to_openssh().unwrap()
            ),
        )
        .unwrap();
        let mut p_global = SshProfile::new("global-box", "127.0.0.1", "tester");
        p_global.port = port2;
        p_global.auth = SshAuthMethod::Password;
        p_global.strict_host_key_checking = StrictHostKeyChecking::Yes;
        p_global.user_known_hosts_files = Some(Vec::new()); // UserKnownHostsFile none
        p_global.global_known_hosts_files = Some(vec![global_kh.clone()]);
        p_global.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_glob = SshTransport::with_known_hosts(
            SessionId::new(),
            p_global,
            KnownHostsStore::at_path(dir.join("unused_default")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams_glob = t_glob.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut streams_glob.control_rx).await,
            ConnectionState::Connected
        );
        t_glob.close().await.unwrap();

        task1.abort();
        task2.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_command_and_request_tty_modes_control_pty_and_exec_tokens() {
        let dir = unique_temp_dir("remote-cmd-tty");
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let observed = ObservedServerEvents::default();
        let (port, srv_task) = spawn_server(
            server_key,
            Preferred::default(),
            RuntimeTestServer {
                expected_password: Some("pw".into()),
                allowed_pubkey: None,
                observed: observed.clone(),
            },
        )
        .await;

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        store_pw(&cred_store, "127.0.0.1", port, "tester", "pw").await;

        // 1. RemoteCommand + RequestTTY=auto => skips PTY, executes expanded command!
        let mut p_auto = SshProfile::new("cmd-auto", "127.0.0.1", "tester");
        p_auto.port = port;
        p_auto.ssh_config_alias = Some("mybox".into());
        p_auto.auth = SshAuthMethod::Password;
        p_auto.strict_host_key_checking = StrictHostKeyChecking::No;
        p_auto.remote_command = Some("echo %n %h:%p %r %%".into());
        p_auto.request_tty = RequestTty::Auto;
        p_auto.reconnect = Some(ReconnectPolicy::disabled());

        let mut t1 = SshTransport::with_known_hosts(
            SessionId::new(),
            p_auto,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s1 = t1.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s1.control_rx).await,
            ConnectionState::Connected
        );
        let first_chunk = tokio::time::timeout(Duration::from_secs(2), s1.output_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let expected_cmd = format!("echo mybox 127.0.0.1:{port} tester %");
        assert_eq!(
            String::from_utf8_lossy(&first_chunk),
            format!("EXEC:{expected_cmd}\n")
        );
        assert_eq!(observed.pty_requests.load(Ordering::SeqCst), 0);
        assert_eq!(observed.shell_requests.load(Ordering::SeqCst), 0);
        assert_eq!(observed.exec_commands.lock().as_slice(), &[expected_cmd]);
        t1.close().await.unwrap();

        // 2. RemoteCommand + RequestTTY=force => allocates PTY AND executes command!
        let mut p_force = SshProfile::new("cmd-force", "127.0.0.1", "tester");
        p_force.port = port;
        p_force.auth = SshAuthMethod::Password;
        p_force.strict_host_key_checking = StrictHostKeyChecking::No;
        p_force.remote_command = Some("top -b".into());
        p_force.request_tty = RequestTty::Force;
        p_force.reconnect = Some(ReconnectPolicy::disabled());

        let mut t2 = SshTransport::with_known_hosts(
            SessionId::new(),
            p_force,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s2 = t2.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s2.control_rx).await,
            ConnectionState::Connected
        );
        assert_eq!(observed.pty_requests.load(Ordering::SeqCst), 1);
        t2.close().await.unwrap();

        // 3. Interactive shell + RequestTTY=no => skips PTY, opens shell!
        let mut p_no_tty = SshProfile::new("shell-notty", "127.0.0.1", "tester");
        p_no_tty.port = port;
        p_no_tty.auth = SshAuthMethod::Password;
        p_no_tty.strict_host_key_checking = StrictHostKeyChecking::No;
        p_no_tty.request_tty = RequestTty::No;
        p_no_tty.reconnect = Some(ReconnectPolicy::disabled());

        let mut t3 = SshTransport::with_known_hosts(
            SessionId::new(),
            p_no_tty,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s3 = t3.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s3.control_rx).await,
            ConnectionState::Connected
        );
        assert_eq!(observed.pty_requests.load(Ordering::SeqCst), 1); // unchanged!
        assert_eq!(observed.shell_requests.load(Ordering::SeqCst), 1);
        t3.close().await.unwrap();

        srv_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn connect_timeout_enforces_stalled_handshake_and_connection_attempts_retries() {
        let dir = unique_temp_dir("timeout-retries");

        // 1. ConnectTimeout=1s aborts a stalled server that accepts TCP but never sends an SSH banner.
        let stall_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stall_port = stall_listener.local_addr().unwrap().port();
        let stall_task = tokio::spawn(async move {
            if let Ok((_sock, _)) = stall_listener.accept().await {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });

        let mut p_timeout = SshProfile::new("stall", "127.0.0.1", "tester");
        p_timeout.port = stall_port;
        p_timeout.connect_timeout_secs = Some(1);
        p_timeout.connection_attempts = Some(1);
        p_timeout.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_to = SshTransport::with_known_hosts(
            SessionId::new(),
            p_timeout,
            KnownHostsStore::at_path(dir.join("kh")),
        );
        let start = Instant::now();
        let mut s_to = t_to.start(TerminalSize::new(80, 24)).await.unwrap();
        let st = wait_for_terminal_state(&mut s_to.control_rx).await;
        assert!(matches!(st, ConnectionState::Failed { .. }));
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "ConnectTimeout=1 should fail promptly, took {:?}",
            start.elapsed()
        );
        stall_task.abort();

        // 2. ConnectionAttempts=4 retries a TCP listener that immediately drops the first 2 connections
        //    and hands the 3rd connection to a real russh server!
        let retry_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let retry_port = retry_listener.local_addr().unwrap().port();
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let accept_count = Arc::new(AtomicUsize::new(0));
        let accept_count_srv = Arc::clone(&accept_count);

        let retry_task = tokio::spawn(async move {
            let mut methods = MethodSet::empty();
            methods.push(MethodKind::Password);
            let mut server_cfg = server::Config::default();
            server_cfg.keys = vec![server_key];
            server_cfg.methods = methods;
            server_cfg.auth_rejection_time = Duration::from_millis(5);
            let cfg = Arc::new(server_cfg);
            while let Ok((stream, _)) = retry_listener.accept().await {
                let n = accept_count_srv.fetch_add(1, Ordering::SeqCst) + 1;
                if n < 3 {
                    // Simulate transient connection reset on attempts 1 and 2.
                    drop(stream);
                    continue;
                }
                let handler = RuntimeTestConn {
                    cfg: RuntimeTestServer {
                        expected_password: Some("pw".into()),
                        allowed_pubkey: None,
                        observed: ObservedServerEvents::default(),
                    },
                    channels: HashMap::new(),
                };
                let _ = server::run_stream(cfg.clone(), stream, handler).await;
                break;
            }
        });

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        store_pw(&cred_store, "127.0.0.1", retry_port, "tester", "pw").await;

        let mut p_retry = SshProfile::new("flaky-boot", "127.0.0.1", "tester");
        p_retry.port = retry_port;
        p_retry.auth = SshAuthMethod::Password;
        p_retry.strict_host_key_checking = StrictHostKeyChecking::No;
        p_retry.connection_attempts = Some(4);
        p_retry.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_retry = SshTransport::with_known_hosts(
            SessionId::new(),
            p_retry,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s_retry = t_retry.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s_retry.control_rx).await,
            ConnectionState::Connected
        );
        assert_eq!(accept_count.load(Ordering::SeqCst), 3);
        t_retry.close().await.unwrap();
        retry_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn legacy_compatibility_connects_to_legacy_only_server_while_modern_rejects() {
        let dir = unique_temp_dir("legacy-crypto-e2e");
        let server_rsa_key = PrivateKey::random(
            &mut russh::keys::key::safe_rng(),
            Algorithm::Rsa { hash: None },
        )
        .unwrap();

        // Legacy-only server: ONLY diffie-hellman-group14-sha1, ssh-rsa (SHA-1), aes128-cbc, hmac-sha1!
        let legacy_preferred = Preferred {
            kex: Cow::Borrowed(&[kex::DH_G14_SHA1]),
            key: Cow::Borrowed(&[Algorithm::Rsa { hash: None }]),
            host_key_certificates: Cow::Borrowed(&[]),
            cipher: Cow::Borrowed(&[cipher::AES_128_CBC]),
            mac: Cow::Borrowed(&[mac::HMAC_SHA1]),
            compression: Preferred::DEFAULT.compression,
        };

        let (port, srv_task) = spawn_server(
            server_rsa_key,
            legacy_preferred,
            RuntimeTestServer {
                expected_password: Some("legacy-pw".into()),
                allowed_pubkey: None,
                observed: ObservedServerEvents::default(),
            },
        )
        .await;

        let cred_store = Arc::new(InMemoryCredentialStore::new());
        store_pw(&cred_store, "127.0.0.1", port, "tester", "legacy-pw").await;

        // 1. Default modern profile (`legacy_compatibility == false`) MUST fail negotiation!
        let mut p_modern = SshProfile::new("modern-client", "127.0.0.1", "tester");
        p_modern.port = port;
        p_modern.auth = SshAuthMethod::Password;
        p_modern.strict_host_key_checking = StrictHostKeyChecking::No;
        p_modern.legacy_compatibility = false;
        p_modern.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_mod = SshTransport::with_known_hosts(
            SessionId::new(),
            p_modern,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s_mod = t_mod.start(TerminalSize::new(80, 24)).await.unwrap();
        assert!(
            matches!(
                wait_for_terminal_state(&mut s_mod.control_rx).await,
                ConnectionState::Failed { .. }
            ),
            "modern default profile must reject legacy SHA-1/CBC-only server"
        );

        // 2. Enabling `legacy_compatibility == true` connects cleanly!
        let mut p_legacy = SshProfile::new("legacy-client", "127.0.0.1", "tester");
        p_legacy.port = port;
        p_legacy.auth = SshAuthMethod::Password;
        p_legacy.strict_host_key_checking = StrictHostKeyChecking::No;
        p_legacy.legacy_compatibility = true;
        p_legacy.reconnect = Some(ReconnectPolicy::disabled());

        let mut t_leg = SshTransport::with_known_hosts(
            SessionId::new(),
            p_legacy,
            KnownHostsStore::at_path(dir.join("kh")),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut s_leg = t_leg.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s_leg.control_rx).await,
            ConnectionState::Connected,
            "legacy_compatibility=true must negotiate with legacy DH-SHA1/CBC/HMAC-SHA1/ssh-rsa server"
        );
        t_leg.close().await.unwrap();

        srv_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn add_keys_to_agent_loads_authenticated_key_into_unix_agent_socket() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixListener;

        let dir = unique_temp_dir("add-keys-agent");
        // macOS limits Unix domain socket paths to SUN_LEN (~104 bytes), so place the
        // ephemeral test socket directly under `/tmp` with a short filename.
        let short_tag = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let sock_path = PathBuf::from(format!(
            "/tmp/pawsh-ag-{}-{short_tag}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let key_path = dir.join("id_ed25519");

        let client_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let pem = client_key.to_openssh(LineEnding::LF).unwrap();
        std::fs::write(&key_path, pem.as_bytes()).unwrap();

        // Minimal in-process Unix-domain SSH agent listener verifying REQUEST_IDENTITIES + ADD_ID_CONSTRAINED.
        let added_flag = Arc::new(AtomicBool::new(false));
        let added_clone = Arc::clone(&added_flag);
        let listener = UnixListener::bind(&sock_path).unwrap();
        let agent_task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let added = Arc::clone(&added_clone);
                tokio::spawn(async move {
                    loop {
                        let mut len_buf = [0u8; 4];
                        if stream.read_exact(&mut len_buf).await.is_err() {
                            break;
                        }
                        let len = u32::from_be_bytes(len_buf) as usize;
                        let mut body = vec![0u8; len];
                        if stream.read_exact(&mut body).await.is_err() {
                            break;
                        }
                        let msg_type = body.first().copied().unwrap_or(0);
                        match msg_type {
                            // SSH_AGENTC_REQUEST_IDENTITIES (11) -> SSH_AGENT_IDENTITIES_ANSWER (12, count=0)
                            11 => {
                                let resp = [0u8, 0, 0, 5, 12, 0, 0, 0, 0];
                                let _ = stream.write_all(&resp).await;
                            }
                            // SSH_AGENTC_ADD_IDENTITY (17) or SSH_AGENTC_ADD_ID_CONSTRAINED (25) -> SSH_AGENT_SUCCESS (6)
                            17 | 25 => {
                                added.store(true, Ordering::SeqCst);
                                let resp = [0u8, 0, 0, 1, 6];
                                let _ = stream.write_all(&resp).await;
                            }
                            _ => {
                                let resp = [0u8, 0, 0, 1, 5]; // SSH_AGENT_FAILURE
                                let _ = stream.write_all(&resp).await;
                            }
                        }
                    }
                });
            }
        });

        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let (port, srv_task) = spawn_server(
            server_key,
            Preferred::default(),
            RuntimeTestServer {
                expected_password: None,
                allowed_pubkey: Some(client_key.public_key().clone()),
                observed: ObservedServerEvents::default(),
            },
        )
        .await;

        let mut profile = SshProfile::new("agent-add-box", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::PrivateKey {
            path: key_path.clone(),
            passphrase_protected: false,
        };
        profile.agent = SshAgentPreference::CustomPath {
            path: sock_path.clone(),
        };
        profile.add_keys_to_agent = AddKeysToAgent::Confirm {
            lifetime_secs: Some(600),
        };
        profile.strict_host_key_checking = StrictHostKeyChecking::No;
        profile.reconnect = Some(ReconnectPolicy::disabled());

        let mut transport = SshTransport::with_known_hosts(
            SessionId::new(),
            profile,
            KnownHostsStore::at_path(dir.join("kh")),
        );
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut streams.control_rx).await,
            ConnectionState::Connected
        );
        assert!(
            added_flag.load(Ordering::SeqCst),
            "AddKeysToAgent should send ADD_ID_CONSTRAINED to the reachable SSH agent"
        );
        transport.close().await.unwrap();

        // Also verify missing agent socket logs cleanly and does NOT break authentication!
        let mut p_no_agent = SshProfile::new("no-agent-box", "127.0.0.1", "tester");
        p_no_agent.port = port;
        p_no_agent.auth = SshAuthMethod::PrivateKey {
            path: key_path,
            passphrase_protected: false,
        };
        p_no_agent.agent = SshAgentPreference::CustomPath {
            path: dir.join("does-not-exist.sock"),
        };
        p_no_agent.add_keys_to_agent = AddKeysToAgent::Yes;
        p_no_agent.strict_host_key_checking = StrictHostKeyChecking::No;
        p_no_agent.reconnect = Some(ReconnectPolicy::disabled());

        let mut t2 = SshTransport::with_known_hosts(
            SessionId::new(),
            p_no_agent,
            KnownHostsStore::at_path(dir.join("kh")),
        );
        let mut s2 = t2.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut s2.control_rx).await,
            ConnectionState::Connected
        );
        t2.close().await.unwrap();

        srv_task.abort();
        agent_task.abort();
        let _ = std::fs::remove_file(&sock_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_profile_p44_fields_and_legacy_flag_serde_backward_compatible() {
        // Old JSON lacking all P4.4 fields deserializes cleanly with safe defaults.
        let minimal = serde_json::json!({
            "id": "old-host",
            "name": "Old Host",
            "host": "10.0.0.1",
            "username": "ops"
        });
        let parsed: SshProfile = serde_json::from_value(minimal).expect("legacy json deserializes");
        assert!(!parsed.legacy_compatibility);
        assert_eq!(parsed.strict_host_key_checking, StrictHostKeyChecking::Ask);
        assert_eq!(parsed.request_tty, RequestTty::Auto);
        assert_eq!(parsed.add_keys_to_agent, AddKeysToAgent::No);
        assert_eq!(parsed.user_known_hosts_files, None);
        assert_eq!(parsed.global_known_hosts_files, None);
        assert_eq!(parsed.host_key_alias, None);
        assert_eq!(parsed.connect_timeout_secs, None);
        assert_eq!(parsed.connection_attempts, None);
        assert_eq!(parsed.remote_command, None);
        assert_eq!(parsed.ciphers, None);
        assert_eq!(parsed.kex_algorithms, None);
        assert_eq!(parsed.host_key_algorithms, None);
        assert_eq!(parsed.macs, None);
        assert_eq!(parsed.pubkey_accepted_algorithms, None);
        assert_eq!(parsed.ssh_tag, None);

        // Default fields are omitted during serialization for compactness.
        let encoded_default = serde_json::to_value(&parsed).unwrap();
        assert!(encoded_default.get("legacy_compatibility").is_none());
        assert!(encoded_default.get("strict_host_key_checking").is_none());

        // Roundtrip with all P4.4 fields populated.
        let mut full = SshProfile::new("legacy-switch", "10.1.1.1", "admin");
        full.legacy_compatibility = true;
        full.strict_host_key_checking = StrictHostKeyChecking::AcceptNew;
        full.user_known_hosts_files = Some(vec![PathBuf::from("/tmp/kh1")]);
        full.global_known_hosts_files = Some(vec![PathBuf::from("/etc/ssh/kh")]);
        full.host_key_alias = Some("core-sw-01".into());
        full.connect_timeout_secs = Some(12);
        full.connection_attempts = Some(3);
        full.remote_command = Some("show version".into());
        full.request_tty = RequestTty::Force;
        full.add_keys_to_agent = AddKeysToAgent::Timed { lifetime_secs: 900 };
        full.ciphers = Some("+aes128-cbc".into());
        full.kex_algorithms = Some("+diffie-hellman-group1-sha1".into());
        full.host_key_algorithms = Some("+ssh-rsa".into());
        full.macs = Some("+hmac-sha1".into());
        full.pubkey_accepted_algorithms = Some("+ssh-rsa".into());
        full.ssh_tag = Some("network-core".into());

        let target = full.to_session_target();
        let decoded =
            SshProfile::from_session_target(&target).expect("roundtrip through SessionTarget");
        assert_eq!(decoded, full);
    }

    #[tokio::test]
    async fn strict_host_key_ask_suspends_connect_timeout_during_interactive_prompt() {
        let dir = unique_temp_dir("ask-prompt-timeout");
        let kh_path = dir.join("known_hosts");
        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        let cred_store = Arc::new(InMemoryCredentialStore::new());
        let (port, srv_task) = spawn_server(
            server_key,
            Preferred::default(),
            RuntimeTestServer {
                expected_password: Some("pw".into()),
                allowed_pubkey: None,
                observed: ObservedServerEvents::default(),
            },
        )
        .await;
        store_pw(&cred_store, "127.0.0.1", port, "tester", "pw").await;

        let mut profile = SshProfile::new("ask-timeout-box", "127.0.0.1", "tester");
        profile.port = port;
        profile.strict_host_key_checking = StrictHostKeyChecking::Ask;
        profile.connect_timeout_secs = Some(1);
        profile.connection_attempts = Some(2);
        profile.reconnect = Some(ReconnectPolicy::disabled());

        let mut transport = SshTransport::with_known_hosts(
            SessionId::new(),
            profile,
            KnownHostsStore::at_path(&kh_path),
        )
        .with_credential_store(Arc::clone(&cred_store) as Arc<dyn CredentialStore>);
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        let transport = Arc::new(transport);

        let mut prompt_count = 0usize;
        let mut final_state = None;
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(500), streams.control_rx.recv()).await
            {
                Ok(Some(SessionControlEvent::PluginEvent(pe))) => {
                    if let Some(SshPluginEvent::HostKeyChallenge(prompt)) =
                        SshPluginEvent::from_plugin_event(&pe)
                    {
                        prompt_count += 1;
                        // Simulate user taking longer than ConnectTimeout (1.3s > 1s) to inspect
                        // the host-key fingerprint before clicking Trust & Save.
                        let t_reply = Arc::clone(&transport);
                        let req_id = prompt.request_id;
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(1300)).await;
                            let _ =
                                t_reply.respond_host_key(req_id, HostKeyDecision::AcceptAndSave);
                        });
                    }
                }
                Ok(Some(SessionControlEvent::StateChanged(
                    st @ (ConnectionState::Connected | ConnectionState::Failed { .. }),
                ))) => {
                    final_state = Some(st);
                    break;
                }
                Ok(Some(_)) | Err(_) => {}
                Ok(None) => break,
            }
        }

        assert_eq!(
            final_state,
            Some(ConnectionState::Connected),
            "interactive host-key prompt exceeding ConnectTimeout must not abort or retry handshake"
        );
        assert_eq!(
            prompt_count, 1,
            "ConnectTimeout must not trigger duplicate host-key prompts via ConnectionAttempts"
        );

        transport.close().await.unwrap();
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pubkey_accepted_algorithms_rsa_sha2_256_authenticates_against_rsa_sha2_512_server() {
        let dir = unique_temp_dir("rsa-sha2-256-pubkey");
        let key_path = dir.join("id_rsa");
        let client_rsa_key = PrivateKey::random(
            &mut russh::keys::key::safe_rng(),
            Algorithm::Rsa { hash: None },
        )
        .unwrap();
        let pem = client_rsa_key.to_openssh(LineEnding::LF).unwrap();
        std::fs::write(&key_path, pem.as_bytes()).unwrap();

        let server_key =
            PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
        // Default russh server advertises both `rsa-sha2-512` and `rsa-sha2-256` via server-sig-algs,
        // causing `best_supported_rsa_hash()` to report `Some(HashAlg::Sha512)`.
        let (port, srv_task) = spawn_server(
            server_key,
            Preferred::default(),
            RuntimeTestServer {
                expected_password: None,
                allowed_pubkey: Some(client_rsa_key.public_key().clone()),
                observed: ObservedServerEvents::default(),
            },
        )
        .await;

        let mut profile = SshProfile::new("rsa256-only-box", "127.0.0.1", "tester");
        profile.port = port;
        profile.auth = SshAuthMethod::PrivateKey {
            path: key_path,
            passphrase_protected: false,
        };
        profile.agent = SshAgentPreference::Disabled;
        profile.pubkey_accepted_algorithms = Some("rsa-sha2-256".into());
        profile.strict_host_key_checking = StrictHostKeyChecking::No;
        profile.reconnect = Some(ReconnectPolicy::disabled());

        let mut transport = SshTransport::with_known_hosts(
            SessionId::new(),
            profile,
            KnownHostsStore::at_path(dir.join("kh")),
        );
        let mut streams = transport.start(TerminalSize::new(80, 24)).await.unwrap();
        assert_eq!(
            wait_for_terminal_state(&mut streams.control_rx).await,
            ConnectionState::Connected,
            "PubkeyAcceptedAlgorithms=rsa-sha2-256 must authenticate cleanly against a server advertising rsa-sha2-512,rsa-sha2-256"
        );
        transport.close().await.unwrap();

        srv_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
