use super::parser::parse_ssh_time_format;
use super::*;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
#[cfg(unix)]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ssh-config-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn parses_multiple_hosts_and_wildcard_inheritance() {
    let cfg = r"
# Top-level comment
Host prod-api
    HostName 10.0.1.50
    User deploy

Host prod-db
    HostName 10.0.1.51

Host prod-*
    Port 2222
    IdentityFile ~/.ssh/id_prod
    ProxyJump bastion.corp.internal

Host staging-box
    HostName=staging.example.com
    User = qa
    Port = 2200
    ForwardAgent yes
    ServerAliveInterval 0

Host *
    User ubuntu
    Port 22
    IdentityFile ~/.ssh/id_default
    ServerAliveInterval 45
    ForwardAgent no
";
    let fake_home = Path::new("/Users/tester");
    let profiles = SshConfigLoader::parse_str_with_home(cfg, Some(fake_home));

    assert_eq!(profiles.len(), 3);

    let api = &profiles[0];
    assert_eq!(api.name, "prod-api");
    assert_eq!(api.host, "10.0.1.50");
    assert_eq!(api.username, "deploy");
    assert_eq!(api.port, 2222);
    assert_eq!(
        api.identity_file.as_deref(),
        Some(Path::new("/Users/tester/.ssh/id_prod"))
    );
    assert_eq!(api.jump_host.as_deref(), Some("bastion.corp.internal"));
    assert_eq!(api.keepalive_interval_secs, Some(45));
    assert!(!api.forward_agent);
    assert_eq!(api.source, SshProfileSource::ImportedSshConfig);

    let db = &profiles[1];
    assert_eq!(db.name, "prod-db");
    assert_eq!(db.host, "10.0.1.51");
    assert_eq!(db.username, "ubuntu");
    assert_eq!(db.port, 2222);
    assert_eq!(
        db.identity_file.as_deref(),
        Some(Path::new("/Users/tester/.ssh/id_prod"))
    );

    let staging = &profiles[2];
    assert_eq!(staging.name, "staging-box");
    assert_eq!(staging.host, "staging.example.com");
    assert_eq!(staging.username, "qa");
    assert_eq!(staging.port, 2200);
    assert!(staging.forward_agent);
    assert_eq!(staging.keepalive_interval_secs, None);
    assert_eq!(
        staging.identity_file.as_deref(),
        Some(Path::new("/Users/tester/.ssh/id_default"))
    );
}

#[test]
fn handles_multi_alias_host_line_negation_comments_and_tokens() {
    let cfg = r#"
Host web1 web2 # two web nodes
    HostName %h.internal.example
    User www-data
    IdentitiesOnly yes
    IdentityFile "~/.ssh/My Keys/%n_ed25519"

Host * !web2
    ForwardAgent yes
    ProxyJump jump1

Host web2
    ProxyJump none
"#;
    let fake_home = Path::new("/home/alice");
    let profiles = SshConfigLoader::parse_str_with_home(cfg, Some(fake_home));
    assert_eq!(profiles.len(), 2);

    let web1 = &profiles[0];
    assert_eq!(web1.name, "web1");
    assert_eq!(web1.host, "web1.internal.example");
    assert!(web1.forward_agent);
    assert_eq!(web1.jump_host.as_deref(), Some("jump1"));
    assert_eq!(
        web1.identity_file.as_deref(),
        Some(Path::new("/home/alice/.ssh/My Keys/web1_ed25519"))
    );
    assert_eq!(
        web1.auth,
        SshAuthMethod::PrivateKey {
            path: PathBuf::from("/home/alice/.ssh/My Keys/web1_ed25519"),
            passphrase_protected: false,
        }
    );

    let web2 = &profiles[1];
    assert_eq!(web2.name, "web2");
    assert_eq!(web2.host, "web2.internal.example");
    assert!(!web2.forward_agent);
    assert_eq!(web2.jump_host, None);
}

#[test]
fn resolves_include_directives_with_glob_and_cycle_guard() {
    let dir = unique_temp_dir("includes");
    let sub = dir.join("config.d");
    fs::create_dir_all(&sub).unwrap();

    let main_cfg = dir.join("config");
    let extra_a = sub.join("01-prod.conf");
    let extra_b = sub.join("02-cycle.conf");

    fs::write(
        &extra_a,
        "Host included-host\n    HostName 192.168.10.20\n    User ops\n",
    )
    .unwrap();
    fs::write(
        &extra_b,
        format!(
            "Include {}\nInclude does-not-exist.conf\nHost second-host\n    Port 2202\n",
            main_cfg.display()
        ),
    )
    .unwrap();
    fs::write(
        &main_cfg,
        "Include config.d/*.conf\n\nHost *\n    User fallback\n    ServerAliveInterval 15\n",
    )
    .unwrap();

    let profiles = SshConfigLoader::load_from_path(&main_cfg).unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].name, "included-host");
    assert_eq!(profiles[0].host, "192.168.10.20");
    assert_eq!(profiles[0].username, "ops");
    assert_eq!(profiles[0].keepalive_interval_secs, Some(15));

    assert_eq!(profiles[1].name, "second-host");
    assert_eq!(profiles[1].host, "second-host");
    assert_eq!(profiles[1].port, 2202);
    assert_eq!(profiles[1].username, "fallback");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn match_block_does_not_leak_into_previous_host_and_disabled_exec_does_not_run() {
    let cfg = r#"
Host app
    HostName app.local
    User dev

Match exec "true"
    Port 9999
    User wrong

Match !exec "false"
    Port 8888

Host *
    Port 2222
"#;
    // Default parse_str disables Match exec (including !exec) for safe static parsing!
    let profiles = SshConfigLoader::parse_str(cfg);
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].port, 2222);
    assert_eq!(profiles[0].username, "dev");
}

#[test]
fn evaluates_conditional_match_criteria_and_openssh_directives() {
    let cfg = r"
Host prod-web
    HostName web01.prod.internal
    User deploy

Host prod-db
    HostName db01.prod.internal
    User postgres

Host dev-box
    HostName dev01.lab.local
    User alice

Match host *.prod.internal,!db01.prod.internal user deploy
    Port 2222
    ProxyCommand cloudflared access ssh --hostname %h --port %p
    CertificateFile ~/.ssh/%n-cert.pub
    ForwardX11 yes
    ForwardX11Trusted yes
    SetEnv FOO=bar APP_ENV=production
    SendEnv LANG LC_*

Match originalhost prod-db localuser alice
    Port 5432
    GSSAPIAuthentication yes
    GSSAPIDelegateCredentials yes

Match canonical host *.lab.local !user root
    Port 2201
    SetEnv LAB=1

Match all
    SendEnv COLORTERM
    Port 2299
";
    let ctx =
        SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/home/alice")), "alice");
    let profiles = SshConfigLoader::parse_str_with_context(cfg, &ctx);
    assert_eq!(profiles.len(), 3);

    let web = &profiles[0];
    assert_eq!(web.name, "prod-web");
    assert_eq!(web.port, 2222);
    assert_eq!(
        web.proxy_command.as_deref(),
        Some("cloudflared access ssh --hostname %h --port %p")
    );
    assert_eq!(
        web.certificate_files,
        vec![PathBuf::from("/home/alice/.ssh/prod-web-cert.pub")]
    );
    assert!(web.forward_x11);
    assert!(web.forward_x11_trusted);
    assert_eq!(
        web.set_env,
        vec![
            ("FOO".into(), "bar".into()),
            ("APP_ENV".into(), "production".into())
        ]
    );
    assert_eq!(web.send_env, vec!["LANG", "LC_*", "COLORTERM"]);
    assert!(!web.gssapi_authentication);

    let db = &profiles[1];
    assert_eq!(db.name, "prod-db");
    assert_eq!(db.port, 5432);
    assert_eq!(db.proxy_command, None);
    assert!(db.gssapi_authentication);
    assert!(db.gssapi_delegate_credentials);

    let dev = &profiles[2];
    assert_eq!(dev.name, "dev-box");
    assert_eq!(dev.port, 2299);
    assert_eq!(dev.set_env, vec![("LAB".into(), "1".into())]);
}

#[test]
fn match_localuser_respects_context_and_proxy_command_none_clears() {
    let cfg = r"
Host ssm-box
    HostName i-012345
    ProxyCommand none

Match host i-* localuser ops
    ProxyCommand aws ssm start-session --target %h

Match host i-* localuser !ops
    Port 2200
";
    let ctx_ops = SshConfigContext::with_home_and_local_user(None, "ops");
    let p_ops = SshConfigLoader::parse_str_with_context(cfg, &ctx_ops);
    assert_eq!(p_ops[0].proxy_command, None);
    assert_eq!(p_ops[0].port, 22);

    let ctx_bob = SshConfigContext::with_home_and_local_user(None, "bob");
    let p_bob = SshConfigLoader::parse_str_with_context(cfg, &ctx_bob);
    assert_eq!(p_bob[0].port, 2200);
}

#[test]
fn parses_forward_x11_timeout_formats_including_zero_and_units() {
    let cfg = r"
Host x11-mins
    HostName 10.0.0.10
    ForwardX11 yes
    ForwardX11Timeout 20m

Host x11-compound
    HostName 10.0.0.11
    ForwardX11 yes
    ForwardX11Timeout 1h30m15s

Host x11-disabled
    HostName 10.0.0.12
    ForwardX11 yes
    ForwardX11Timeout 0

Host x11-invalid
    HostName 10.0.0.13
    ForwardX11 yes
    ForwardX11Timeout not-a-time
";
    let profiles = SshConfigLoader::parse_str_with_context(cfg, &SshConfigContext::default());
    assert_eq!(profiles.len(), 4);
    assert_eq!(profiles[0].forward_x11_timeout, Some(1200));
    assert_eq!(profiles[1].forward_x11_timeout, Some(5415));
    assert_eq!(profiles[2].forward_x11_timeout, Some(0));
    assert_eq!(profiles[3].forward_x11_timeout, None);

    assert_eq!(parse_ssh_time_format("2d"), Some(172_800));
    assert_eq!(parse_ssh_time_format("1w"), Some(604_800));
    assert_eq!(parse_ssh_time_format("1m30"), Some(90));
    assert_eq!(parse_ssh_time_format(""), None);
    assert_eq!(parse_ssh_time_format("-5"), None);
    assert_eq!(parse_ssh_time_format("99999999999999999999w"), None);
}

#[test]
fn parses_all_p44_openssh_directives_with_first_match_wins() {
    let cfg = r#"
Host legacy-router
    HostName 192.168.100.1
    User netadmin
    Port 2222
    StrictHostKeyChecking accept-new
    UserKnownHostsFile "~/.ssh/kh_%n" ~/.ssh/kh_extra
    GlobalKnownHostsFile /etc/ssh/ssh_known_hosts /etc/ssh/extra_known_hosts
    HostKeyAlias core-router-alias
    ConnectTimeout 8
    ConnectionAttempts 4
    RemoteCommand tmux attach -t %n || echo "%h:%p:%r %%"
    RequestTTY force
    AddKeysToAgent confirm 30m
    Ciphers +aes128-cbc,aes256-cbc
    KexAlgorithms +diffie-hellman-group14-sha1,diffie-hellman-group1-sha1
    HostKeyAlgorithms +ssh-rsa
    MACs +hmac-sha1
    PubkeyAcceptedKeyTypes +ssh-rsa
    ServerAliveInterval 20
    ServerAliveCountMax 5
    ForwardX11 yes
    ForwardX11Timeout 15m

Host strict-yes
    HostName 10.0.0.10
    StrictHostKeyChecking yes
    UserKnownHostsFile none
    GlobalKnownHostsFile none
    ConnectTimeout none
    ConnectionAttempts 99
    RemoteCommand none
    RequestTTY no
    AddKeysToAgent 2h
    PubkeyAcceptedAlgorithms ^ssh-ed25519

Host strict-off
    HostName 10.0.0.11
    StrictHostKeyChecking off
    RequestTTY yes
    AddKeysToAgent ask 10m

Host strict-ask
    HostName 10.0.0.12
    StrictHostKeyChecking ask
    AddKeysToAgent yes

Host *
    StrictHostKeyChecking no
    ConnectTimeout 60
    ConnectionAttempts 9
    RemoteCommand fallback-cmd
    RequestTTY no
    AddKeysToAgent no
    Ciphers aes256-ctr
    KexAlgorithms curve25519-sha256
    HostKeyAlgorithms ssh-ed25519
    MACs hmac-sha2-256
    PubkeyAcceptedAlgorithms ssh-ed25519
    ServerAliveInterval 90
    ServerAliveCountMax 12
"#;
    let ctx = SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/home/ops")), "ops");
    let profiles = SshConfigLoader::parse_str_with_context(cfg, &ctx);
    assert_eq!(profiles.len(), 4);

    // 1. legacy-router: first-match-wins over `Host *`
    let r = &profiles[0];
    assert_eq!(r.strict_host_key_checking, StrictHostKeyChecking::AcceptNew);
    assert_eq!(
        r.user_known_hosts_files,
        Some(vec![
            PathBuf::from("/home/ops/.ssh/kh_legacy-router"),
            PathBuf::from("/home/ops/.ssh/kh_extra"),
        ])
    );
    assert_eq!(
        r.global_known_hosts_files,
        Some(vec![
            PathBuf::from("/etc/ssh/ssh_known_hosts"),
            PathBuf::from("/etc/ssh/extra_known_hosts"),
        ])
    );
    assert_eq!(r.host_key_alias.as_deref(), Some("core-router-alias"));
    assert_eq!(r.connect_timeout_secs, Some(8));
    assert_eq!(r.connection_attempts, Some(4));
    assert_eq!(r.effective_connection_attempts(), 4);
    assert_eq!(
        r.remote_command.as_deref(),
        Some(r#"tmux attach -t %n || echo "%h:%p:%r %%""#)
    );
    assert_eq!(
        r.resolved_remote_command().as_deref(),
        Some(r#"tmux attach -t legacy-router || echo "192.168.100.1:2222:netadmin %""#)
    );
    assert_eq!(r.request_tty, RequestTty::Force);
    assert!(r.request_tty.should_request_pty(true));
    assert_eq!(
        r.add_keys_to_agent,
        AddKeysToAgent::Confirm {
            lifetime_secs: Some(1800)
        }
    );
    assert_eq!(r.ciphers.as_deref(), Some("+aes128-cbc,aes256-cbc"));
    assert_eq!(
        r.kex_algorithms.as_deref(),
        Some("+diffie-hellman-group14-sha1,diffie-hellman-group1-sha1")
    );
    assert_eq!(r.host_key_algorithms.as_deref(), Some("+ssh-rsa"));
    assert_eq!(r.macs.as_deref(), Some("+hmac-sha1"));
    assert_eq!(r.pubkey_accepted_algorithms.as_deref(), Some("+ssh-rsa"));
    assert_eq!(r.keepalive_interval_secs, Some(20));
    assert_eq!(r.keepalive_max, Some(5));
    assert_eq!(r.forward_x11_timeout, Some(900));

    // 2. strict-yes: `none` clears inherited directives, ConnectionAttempts clamped to 10
    let sy = &profiles[1];
    assert_eq!(sy.strict_host_key_checking, StrictHostKeyChecking::Yes);
    assert_eq!(sy.user_known_hosts_files, Some(Vec::new()));
    assert_eq!(sy.global_known_hosts_files, Some(Vec::new()));
    assert_eq!(sy.connect_timeout_secs, None); // ConnectTimeout none won over Host * 60
    assert_eq!(sy.connection_attempts, Some(10)); // clamped from 99 -> 10
    assert_eq!(sy.remote_command, None); // RemoteCommand none won over Host * fallback-cmd
    assert_eq!(sy.request_tty, RequestTty::No);
    assert!(!sy.request_tty.should_request_pty(false));
    assert_eq!(
        sy.add_keys_to_agent,
        AddKeysToAgent::Timed {
            lifetime_secs: 7200
        }
    );
    assert_eq!(
        sy.pubkey_accepted_algorithms.as_deref(),
        Some("^ssh-ed25519")
    );

    // 3. strict-off: `off` alias for `no`
    let so = &profiles[2];
    assert_eq!(so.strict_host_key_checking, StrictHostKeyChecking::No);
    assert_eq!(so.request_tty, RequestTty::Yes);
    assert_eq!(
        so.add_keys_to_agent,
        AddKeysToAgent::Ask {
            lifetime_secs: Some(600)
        }
    );

    // 4. strict-ask
    let sa = &profiles[3];
    assert_eq!(sa.strict_host_key_checking, StrictHostKeyChecking::Ask);
    assert_eq!(sa.add_keys_to_agent, AddKeysToAgent::Yes);
}

#[test]
fn match_tagged_evaluates_tag_directive_wildcards_negation_and_untagged_hosts() {
    let cfg = r"
Host prod-web-01
    HostName 10.1.0.10
    Tag prod-web

Host prod-db-01
    HostName 10.1.0.20
    Tag prod-db

Host dev-box
    HostName 10.2.0.10
    Tag dev-local

Host untagged-box
    HostName 10.3.0.10

Match tagged prod-*,!prod-db
    Port 2222
    ForwardAgent yes

Match tagged prod-db
    Port 5432

Match !tagged prod-*
    User nonprod

Match tagged *
    ConnectTimeout 5

Match !tagged *
    ConnectTimeout 30
";
    let profiles = SshConfigLoader::parse_str_with_context(cfg, &SshConfigContext::default());
    assert_eq!(profiles.len(), 4);

    assert_eq!(profiles[0].ssh_tag.as_deref(), Some("prod-web"));
    assert_eq!(profiles[0].port, 2222);
    assert!(profiles[0].forward_agent);
    assert_eq!(profiles[0].connect_timeout_secs, Some(5));

    assert_eq!(profiles[1].ssh_tag.as_deref(), Some("prod-db"));
    assert_eq!(profiles[1].port, 5432);
    assert!(!profiles[1].forward_agent);
    assert_eq!(profiles[1].connect_timeout_secs, Some(5));

    assert_eq!(profiles[2].ssh_tag.as_deref(), Some("dev-local"));
    assert_eq!(profiles[2].username, "nonprod");
    assert_eq!(profiles[2].connect_timeout_secs, Some(5));

    // Untagged host must NOT match `Match tagged *`, and MUST match `Match !tagged *` and `!tagged prod-*`.
    assert_eq!(profiles[3].ssh_tag, None);
    assert_eq!(profiles[3].username, "nonprod");
    assert_eq!(profiles[3].connect_timeout_secs, Some(30));
}

#[test]
fn match_localnetwork_evaluates_ipv4_ipv6_cidrs_and_negations() {
    let cfg = r"
Host corp-app
    HostName app.corp.internal

Match localnetwork 10.0.0.0/8,!10.99.0.0/16
    ProxyJump none
    Port 2200

Match localnetwork 2001:db8:cafe::/48
    User ipv6-ops
    Port 2206

Match !localnetwork 10.0.0.0/8,2001:db8:cafe::/48
    ProxyJump bastion.public.example
    Port 2222
";
    // On corporate IPv4 network (10.1.2.3) -> direct port 2200, ProxyJump none
    let ctx_corp =
        SshConfigContext::default().with_local_ips(vec![IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))]);
    let p_corp = SshConfigLoader::parse_str_with_context(cfg, &ctx_corp);
    assert_eq!(p_corp[0].port, 2200);
    assert_eq!(p_corp[0].jump_host, None);

    // On excluded guest VLAN (10.99.5.5) -> negated CIDR blocks first Match!
    let ctx_guest =
        SshConfigContext::default().with_local_ips(vec![IpAddr::V4(Ipv4Addr::new(10, 99, 5, 5))]);
    let p_guest = SshConfigLoader::parse_str_with_context(cfg, &ctx_guest);
    assert_eq!(p_guest[0].port, 22);
    assert_eq!(p_guest[0].jump_host, None);

    // On IPv6 corporate prefix -> matches second Match block
    let ctx_v6 = SshConfigContext::default().with_local_ips(vec![IpAddr::V6(
        "2001:db8:cafe:1::42".parse::<Ipv6Addr>().unwrap(),
    )]);
    let p_v6 = SshConfigLoader::parse_str_with_context(cfg, &ctx_v6);
    assert_eq!(p_v6[0].port, 2206);
    assert_eq!(p_v6[0].username, "ipv6-ops");

    // Off-network (192.168.1.50) -> matches `!localnetwork`
    let ctx_home = SshConfigContext::default()
        .with_local_ips(vec![IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50))]);
    let p_home = SshConfigLoader::parse_str_with_context(cfg, &ctx_home);
    assert_eq!(p_home[0].port, 2222);
    assert_eq!(
        p_home[0].jump_host.as_deref(),
        Some("bastion.public.example")
    );

    // Pure-Rust CIDR edge cases & OS interface enumeration sanity check
    assert!(
        CidrNet::parse("0.0.0.0/0")
            .unwrap()
            .contains(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)))
    );
    assert!(
        CidrNet::parse("::/0")
            .unwrap()
            .contains(IpAddr::V6(Ipv6Addr::LOCALHOST))
    );
    assert!(CidrNet::parse("192.168.1.1/33").is_none());
    assert!(CidrNet::parse("::1/129").is_none());
    assert!(CidrNet::parse("not-an-ip/24").is_none());

    let host_ips = enumerate_local_interface_ips();
    assert!(
        !host_ips.is_empty(),
        "enumerate_local_interface_ips should discover at least loopback on host OS"
    );
}

#[cfg(unix)]
#[test]
fn match_exec_evaluates_exit_codes_negation_token_expansion_and_timeout() {
    let cfg = r#"
Host alpha
    HostName alpha.corp.test
    User alice
    Port 2201

Host beta
    HostName beta.corp.test
    User bob
    Port 2202

Match exec "test %h = alpha.corp.test && test %r = alice && test %p = 2201 && test %n = alpha"
    HostKeyAlias alpha-matched
    ConnectTimeout 7

Match !exec "test %h = alpha.corp.test"
    HostKeyAlias not-alpha-matched
    ConnectTimeout 14

Match exec "sleep 10"
    ConnectTimeout 99
    HostKeyAlias should-never-match

Match !exec "sleep 10"
    HostKeyAlias timeout-must-not-activate-negated
"#;
    let ctx = SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/tmp")), "tester")
        .with_match_exec_timeout(Duration::from_millis(120));

    let start = Instant::now();
    let profiles = SshConfigLoader::parse_str_with_context(cfg, &ctx);
    let elapsed = start.elapsed();

    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].host_key_alias.as_deref(), Some("alpha-matched"));
    assert_eq!(profiles[0].connect_timeout_secs, Some(7));

    assert_eq!(
        profiles[1].host_key_alias.as_deref(),
        Some("not-alpha-matched")
    );
    assert_eq!(profiles[1].connect_timeout_secs, Some(14));

    // Must complete promptly thanks to 120ms timeout + per-load exec caching (far less than 10s!)
    assert!(
        elapsed < Duration::from_secs(3),
        "Match exec timeout enforcement took too long: {elapsed:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn match_exec_async_enforces_exit_code_tokens_and_timeout() {
    let base_ctx = MatchExecContext {
        original_host: "box",
        effective_host: "box.local",
        port: 2222,
        remote_user: "deploy",
        local_user: "local",
        home_dir: None,
    };

    let ok = SshConfigLoader::evaluate_match_exec_async(
        "test %h = box.local && test %r = deploy && test %p = 2222 && test %n = box",
        &base_ctx,
        Duration::from_secs(2),
    )
    .await;
    assert!(ok);

    let fail =
        SshConfigLoader::evaluate_match_exec_async("exit 1", &base_ctx, Duration::from_secs(2))
            .await;
    assert!(!fail);

    // Unsafe metacharacter in hostname token must be rejected without running shell
    let evil_ctx = MatchExecContext {
        effective_host: "evil;true",
        ..base_ctx
    };
    let unsafe_tok =
        SshConfigLoader::evaluate_match_exec_async("echo %h", &evil_ctx, Duration::from_secs(2))
            .await;
    assert!(!unsafe_tok);

    // Timeout enforcement kills child promptly and returns false
    let start = Instant::now();
    let timed_out = SshConfigLoader::evaluate_match_exec_async(
        "sleep 10",
        &base_ctx,
        Duration::from_millis(120),
    )
    .await;
    assert!(!timed_out);
    assert!(start.elapsed() < Duration::from_secs(2));
}
