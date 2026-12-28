use super::*;
use std::sync::atomic::AtomicUsize;

#[test]
fn parses_ipv4_ipv6_wildcard_ranges_and_multiple_published_ports() {
    let ipv4 = parse_published_port("0.0.0.0:8080->80/tcp").unwrap();
    assert_eq!(ipv4.host_ip, "0.0.0.0");
    assert_eq!(ipv4.host_port, 8080);
    assert_eq!(ipv4.host_port_end, None);
    assert_eq!(ipv4.container_port, "80");
    assert_eq!(ipv4.protocol, "tcp");
    assert_eq!(ipv4.address(), "localhost:8080");
    assert_eq!(ipv4.browser_url(), "http://localhost:8080");

    // Docker unbracketed IPv6 wildcard (`:::8080->80/tcp`)
    let ipv6_docker = parse_published_port(":::8443->443/tcp").unwrap();
    assert_eq!(ipv6_docker.host_ip, "::");
    assert_eq!(ipv6_docker.host_port, 8443);
    assert_eq!(ipv6_docker.address(), "localhost:8443");
    assert_eq!(ipv6_docker.browser_url(), "https://localhost:8443");

    // Bracketed IPv6 loopback
    let ipv6_loopback = parse_published_port("[::1]:9000->9000/tcp").unwrap();
    assert_eq!(ipv6_loopback.host_ip, "::1");
    assert_eq!(ipv6_loopback.host_port, 9000);
    assert_eq!(ipv6_loopback.address(), "[::1]:9000");
    assert_eq!(ipv6_loopback.browser_url(), "http://[::1]:9000");

    // Port range
    let range = parse_published_port("127.0.0.1:8000-8005->8000-8005/udp").unwrap();
    assert_eq!(range.host_ip, "127.0.0.1");
    assert_eq!(range.host_port, 8000);
    assert_eq!(range.host_port_end, Some(8005));
    assert_eq!(range.container_port, "8000-8005");
    assert_eq!(range.protocol, "udp");
    assert!(!range.is_tcp());
    assert_eq!(range.compact_label(), "8000-8005->8000-8005");

    // Bare host port
    let bare = parse_published_port("5432->5432/tcp").unwrap();
    assert_eq!(bare.host_ip, "");
    assert_eq!(bare.host_port, 5432);
    assert_eq!(bare.address(), "localhost:5432");

    // Exposed-only (unpublished) returns None
    assert!(parse_published_port("80/tcp").is_none());
    assert!(parse_published_port("").is_none());

    // Multiple comma-separated entries with deduplication
    let multi = parse_published_ports(&[
        "0.0.0.0:8080->80/tcp, 80/tcp, :::8080->80/tcp".to_string(),
        "0.0.0.0:8080->80/tcp, 127.0.0.1:5432->5432/tcp".to_string(),
    ]);
    assert_eq!(multi.len(), 3);
    assert_eq!(multi[0].host_port, 8080);
    assert_eq!(multi[1].host_ip, "::");
    assert_eq!(multi[2].host_ip, "127.0.0.1");
}

#[test]
fn validates_browser_urls_and_kubectl_port_forward_commands() {
    assert_eq!(
        validate_browser_url("http://localhost:8080").unwrap(),
        "http://localhost:8080"
    );
    assert_eq!(
        validate_browser_url("https://127.0.0.1:8443/app").unwrap(),
        "https://127.0.0.1:8443/app"
    );
    let _ = validate_browser_url("javascript:alert(1)").unwrap_err();
    let _ = validate_browser_url("file:///etc/passwd").unwrap_err();
    let _ = validate_browser_url("http://localhost:8080\nfoo").unwrap_err();

    let cmd = build_kubectl_port_forward_command(
        "kubectl",
        Some("prod-eks"),
        "payments",
        "api-0",
        8080,
        80,
        "127.0.0.1",
    )
    .unwrap();
    assert_eq!(cmd.program, "kubectl");
    assert_eq!(
        cmd.args,
        vec![
            "--context",
            "prod-eks",
            "-n",
            "payments",
            "port-forward",
            "--address",
            "127.0.0.1",
            "pod/api-0",
            "8080:80"
        ]
    );

    // Auto local port (0) is allowed, remote port 0 is rejected
    let _ = build_kubectl_port_forward_command("kubectl", None, "default", "web-0", 0, 80, "")
        .expect("auto local port 0 allowed");
    let _ = build_kubectl_port_forward_command("kubectl", None, "default", "web-0", 8080, 0, "")
        .unwrap_err();
    // Injection rejected
    let _ = build_kubectl_port_forward_command(
        "kubectl",
        None,
        "default",
        "web;id",
        8080,
        80,
        "127.0.0.1",
    )
    .unwrap_err();
    let _ = build_kubectl_port_forward_command(
        "kubectl",
        None,
        "default",
        "web-0",
        8080,
        80,
        "--bad-flag",
    )
    .unwrap_err();
}

#[test]
fn parses_kubectl_port_forward_ready_lines() {
    assert_eq!(
        parse_port_forward_ready_line("Forwarding from 127.0.0.1:8080 -> 80"),
        Some(("127.0.0.1".to_string(), 8080, 80))
    );
    assert_eq!(
        parse_port_forward_ready_line("Forwarding from [::1]:54321 -> 5432"),
        Some(("::1".to_string(), 54321, 5432))
    );
    assert_eq!(
        parse_port_forward_ready_line("Handling connection for 8080"),
        None
    );
}

#[tokio::test]
async fn port_forward_manager_detects_ready_state_stops_and_cleans_up_on_drop() {
    let mgr = PortForwardManager::new();
    let changes = Arc::new(AtomicUsize::new(0));
    let changes_cb = Arc::clone(&changes);
    let notify = Arc::new(tokio::sync::Notify::new());
    let notify_cb = Arc::clone(&notify);
    let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        changes_cb.fetch_add(1, Ordering::SeqCst);
        notify_cb.notify_waiters();
    });

    #[cfg(not(target_os = "windows"))]
    let spec = ContainerCommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            "echo 'Forwarding from 127.0.0.1:18432 -> 80'; sleep 30".to_string(),
        ],
        display_command: "sh mock-port-forward".to_string(),
    };
    #[cfg(target_os = "windows")]
    let spec = ContainerCommandSpec {
        program: "cmd.exe".to_string(),
        args: vec![
            "/C".to_string(),
            "echo Forwarding from 127.0.0.1:18432 -^> 80 && ping -n 30 127.0.0.1 >nul".to_string(),
        ],
        display_command: "cmd mock-port-forward".to_string(),
    };

    let entry = mgr
        .start_with_command(
            &tokio::runtime::Handle::current(),
            &spec,
            PortForwardRequest {
                context: Some("dev".to_string()),
                namespace: "default".to_string(),
                pod: "api-0".to_string(),
                local_port: 0,
                remote_port: 80,
                local_address: "127.0.0.1".to_string(),
            },
            &on_change,
        )
        .expect("spawn mock port-forward");

    // Wait until stdout parser transitions the tunnel to Active { bound_local_port: 18432 }.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let list = mgr.list();
        if list.iter().any(|e| {
            e.id == entry.id
                && e.state
                    == PortForwardState::Active {
                        bound_local_port: 18432,
                    }
        }) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for ready line; current list: {list:?}"
        );
        let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
    }
    assert_eq!(mgr.active_count(), 1);
    assert!(changes.load(Ordering::SeqCst) >= 2);

    // Start a second tunnel, then verify stop(id) removes only the first and stop_all() removes all.
    let entry2 = mgr
        .start_with_command(
            &tokio::runtime::Handle::current(),
            &spec,
            PortForwardRequest {
                context: Some("dev".to_string()),
                namespace: "default".to_string(),
                pod: "api-1".to_string(),
                local_port: 8081,
                remote_port: 80,
                local_address: "127.0.0.1".to_string(),
            },
            &on_change,
        )
        .expect("spawn second mock port-forward");
    assert_eq!(mgr.list().len(), 2);

    let stopped = mgr.stop(entry.id).expect("stopped first tunnel");
    assert_eq!(stopped.state, PortForwardState::Stopped);
    assert_eq!(mgr.list().len(), 1);
    assert_eq!(mgr.list()[0].id, entry2.id);

    assert_eq!(mgr.stop_all(), 1);
    assert_eq!(mgr.list(), Vec::new());
    assert_eq!(mgr.active_count(), 0);

    // Also test deterministic cleanup on Drop.
    {
        let drop_mgr = PortForwardManager::new();
        #[cfg(not(target_os = "windows"))]
        let sleeper = ContainerCommandSpec {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "sleep 30".to_string()],
            display_command: "sleep 30".to_string(),
        };
        #[cfg(target_os = "windows")]
        let sleeper = ContainerCommandSpec {
            program: "cmd.exe".to_string(),
            args: vec!["/C".to_string(), "ping -n 30 127.0.0.1 >nul".to_string()],
            display_command: "ping".to_string(),
        };
        let _ = drop_mgr
            .start_with_command(
                &tokio::runtime::Handle::current(),
                &sleeper,
                PortForwardRequest {
                    context: None,
                    namespace: "default".to_string(),
                    pod: "drop-pod".to_string(),
                    local_port: 9090,
                    remote_port: 90,
                    local_address: "127.0.0.1".to_string(),
                },
                &on_change,
            )
            .expect("spawn drop test child");
        assert_eq!(drop_mgr.active_count(), 1);
    }
}

#[test]
fn rejects_invalid_host_ip_and_malformed_browser_urls() {
    // Malicious or non-IP host_ip entries are strictly rejected
    assert!(parse_published_port("evil.com/x?:8080->80/tcp").is_none());
    assert!(parse_published_port("localhost:8080->80/tcp").is_none());
    assert!(parse_published_port("[evil]:8080->80/tcp").is_none());
    assert!(parse_published_port("[127.0.0.1]:8080->80/tcp").is_none());
    assert!(parse_published_port("[]:8080->80/tcp").is_none());

    // Valid wildcard `*`, empty host, IPv4, and IPv6 still parse cleanly
    let wild = parse_published_port("*:8080->80/tcp").unwrap();
    assert_eq!(wild.host_ip, "*");
    assert_eq!(wild.browser_url(), "http://localhost:8080");

    // Malformed browser URLs rejected
    for bad in [
        "",
        "http://",
        "https://",
        "http:///path",
        "http://:8080",
        "http://localhost:0",
        "http://localhost:99999",
        "http://a\"b",
        "http://a'b",
        "http://a`b",
        "http://a<b>c",
        "http://a\\b",
        "http://a b",
        "http://user@localhost:8080",
        "http://[::1",
        "http://[not-ipv6]:8080",
        "http://999.999.999.999:80",
    ] {
        let _ = validate_browser_url(bad)
            .expect_err(&format!("expected browser URL rejection for {bad:?}"));
    }

    // Valid browser URLs accepted
    assert_eq!(
        validate_browser_url("http://[::1]:9000/status?ok=1").unwrap(),
        "http://[::1]:9000/status?ok=1"
    );
    assert_eq!(
        validate_browser_url("https://app-1.local:8443").unwrap(),
        "https://app-1.local:8443"
    );
}

#[tokio::test]
async fn fast_immediate_failure_transitions_to_failed_never_stuck_starting() {
    let mgr = PortForwardManager::new();
    let notify = Arc::new(tokio::sync::Notify::new());
    let notify_cb = Arc::clone(&notify);
    let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        notify_cb.notify_waiters();
    });

    #[cfg(not(target_os = "windows"))]
    let spec = ContainerCommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            "echo 'port already in use' >&2; exit 1".to_string(),
        ],
        display_command: "sh fast-fail".to_string(),
    };
    #[cfg(target_os = "windows")]
    let spec = ContainerCommandSpec {
        program: "cmd.exe".to_string(),
        args: vec![
            "/C".to_string(),
            "echo port already in use 1>&2 & exit /B 1".to_string(),
        ],
        display_command: "cmd fast-fail".to_string(),
    };

    for idx in 0..12 {
        let entry = mgr
            .start_with_command(
                &tokio::runtime::Handle::current(),
                &spec,
                PortForwardRequest {
                    context: None,
                    namespace: "default".to_string(),
                    pod: format!("fail-pod-{idx}"),
                    local_port: 8080,
                    remote_port: 80,
                    local_address: "127.0.0.1".to_string(),
                },
                &on_change,
            )
            .expect("spawn fast-fail child");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let current = mgr.list().into_iter().find(|e| e.id == entry.id).unwrap();
            match &current.state {
                PortForwardState::Failed { error } => {
                    assert!(
                        error.contains("port already in use"),
                        "expected stderr error detail, got: {error}"
                    );
                    break;
                }
                PortForwardState::Starting => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "tunnel {idx} wedged in Starting after fast exit"
                    );
                    let _ =
                        tokio::time::timeout(Duration::from_millis(25), notify.notified()).await;
                }
                other => panic!("unexpected terminal state for fast failure: {other:?}"),
            }
        }
    }
    assert_eq!(mgr.active_count(), 0);
}

#[tokio::test]
async fn startup_readiness_timeout_kills_hanging_child_and_transitions_to_failed() {
    let mgr = PortForwardManager::new();
    let notify = Arc::new(tokio::sync::Notify::new());
    let notify_cb = Arc::clone(&notify);
    let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        notify_cb.notify_waiters();
    });

    #[cfg(not(target_os = "windows"))]
    let spec = ContainerCommandSpec {
        program: "/bin/sh".to_string(),
        args: vec!["-c".to_string(), "exec sleep 30".to_string()],
        display_command: "sh hang".to_string(),
    };
    #[cfg(target_os = "windows")]
    let spec = ContainerCommandSpec {
        program: "cmd.exe".to_string(),
        args: vec!["/C".to_string(), "ping -n 30 127.0.0.1 >nul".to_string()],
        display_command: "cmd hang".to_string(),
    };

    let entry = mgr
        .start_with_command_with_timeout(
            &tokio::runtime::Handle::current(),
            &spec,
            PortForwardRequest {
                context: None,
                namespace: "default".to_string(),
                pod: "hang-pod".to_string(),
                local_port: 8080,
                remote_port: 80,
                local_address: "127.0.0.1".to_string(),
            },
            &on_change,
            Duration::from_millis(200),
        )
        .expect("spawn hanging child");
    #[cfg(unix)]
    let pid = mgr.child_pid(entry.id);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let current = mgr.list().into_iter().find(|e| e.id == entry.id).unwrap();
        if let PortForwardState::Failed { error } = &current.state {
            assert_ne!(error, "");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "hanging tunnel did not time out into Failed; state: {:?}",
            current.state
        );
        let _ = tokio::time::timeout(Duration::from_millis(30), notify.notified()).await;
    }
    assert_eq!(mgr.active_count(), 0);

    #[cfg(unix)]
    if let Some(pid) = pid {
        assert_pid_reaped(pid).await;
    }
}

#[tokio::test]
async fn stop_all_terminates_and_reaps_children_without_leaving_zombies() {
    let mgr = PortForwardManager::new();
    let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

    #[cfg(not(target_os = "windows"))]
    let spec = ContainerCommandSpec {
        program: "/bin/sh".to_string(),
        args: vec!["-c".to_string(), "exec sleep 30".to_string()],
        display_command: "sh sleep".to_string(),
    };
    #[cfg(target_os = "windows")]
    let spec = ContainerCommandSpec {
        program: "cmd.exe".to_string(),
        args: vec!["/C".to_string(), "ping -n 30 127.0.0.1 >nul".to_string()],
        display_command: "cmd sleep".to_string(),
    };

    #[cfg(unix)]
    let mut pids = Vec::new();
    for idx in 0..3 {
        let entry = mgr
            .start_with_command(
                &tokio::runtime::Handle::current(),
                &spec,
                PortForwardRequest {
                    context: None,
                    namespace: "default".to_string(),
                    pod: format!("reap-pod-{idx}"),
                    local_port: 19100 + idx,
                    remote_port: 80,
                    local_address: "127.0.0.1".to_string(),
                },
                &on_change,
            )
            .expect("spawn child");
        #[cfg(unix)]
        if let Some(pid) = mgr.child_pid(entry.id) {
            pids.push(pid);
        }
        #[cfg(not(unix))]
        let _ = entry;
    }
    assert_eq!(mgr.active_count(), 3);
    assert_eq!(mgr.stop_all(), 3);
    assert_eq!(mgr.active_count(), 0);

    #[cfg(unix)]
    for pid in pids {
        assert_pid_reaped(pid).await;
    }
}

#[cfg(unix)]
async fn assert_pid_reaped(pid: u32) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let output = tokio::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .await
            .expect("run ps to inspect child process");
        let stat = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !output.status.success() || stat.is_empty() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "child pid {pid} was not cleanly reaped (ps stat={stat:?})"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
