//! Comprehensive unit and mock-server integration tests for the pure-Rust MCP client
//! (stdio JSON-RPC 2.0 + Streamable HTTP JSON & SSE + OS Keychain auth + policy enforcement).

use crate::config::AiConfig;
use crate::credentials::AiCredentialVault;
use crate::mcp::{
    McpClientManager, McpError, McpHttpClient, McpServerConfig, McpStdioClient, McpToolPolicy,
    McpTransportKind, format_env_pairs, parse_env_pairs, split_shell_args,
};
use crate::streaming::StreamCancelToken;
use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

#[tokio::test]
async fn stdio_mcp_client_handshake_paginated_list_tools_notifications_and_call_tool() {
    let (client_read, mut server_write) = tokio::io::duplex(64 * 1024);
    let (mut server_read, client_write) = tokio::io::duplex(64 * 1024);

    let server_task = tokio::spawn(async move {
        let mut lines = BufReader::new(&mut server_read).lines();
        let mut saw_initialized = false;
        while let Ok(Some(line)) = lines.next_line().await {
            let msg: Value = serde_json::from_str(&line).expect("valid JSON-RPC request");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();

            match method {
                "initialize" => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "mock-stdio", "version": "1.2.3" }
                        }
                    });
                    server_write
                        .write_all(format!("{resp}\n").as_bytes())
                        .await
                        .expect("write init");
                }
                "notifications/initialized" => {
                    saw_initialized = true;
                }
                "tools/list" => {
                    // Emit an interleaved server notification before the actual response.
                    let notif = json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/progress",
                        "params": { "progress": 50 }
                    });
                    server_write
                        .write_all(format!("{notif}\n").as_bytes())
                        .await
                        .expect("write notif");

                    let cursor = msg.pointer("/params/cursor").and_then(Value::as_str);
                    let resp = if cursor.is_none() {
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "tools": [{
                                    "name": "list_files",
                                    "description": "List files in directory",
                                    "inputSchema": { "type": "object", "properties": { "dir": { "type": "string" } } }
                                }],
                                "nextCursor": "page-2"
                            }
                        })
                    } else {
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "tools": [{
                                    "name": "echo_text",
                                    "description": "Echo input text",
                                    "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } }
                                }]
                            }
                        })
                    };
                    server_write
                        .write_all(format!("{resp}\n").as_bytes())
                        .await
                        .expect("write tools");
                }
                "tools/call" => {
                    let name = msg
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let text = msg
                        .pointer("/params/arguments/text")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("{name}:{text}") }],
                            "isError": false
                        }
                    });
                    server_write
                        .write_all(format!("{resp}\n").as_bytes())
                        .await
                        .expect("write call");
                }
                _ => {}
            }
            let _ = server_write.flush().await;
        }
        saw_initialized
    });

    let cancel = StreamCancelToken::new();
    let mut client = McpStdioClient::connect_over_io(
        client_read,
        client_write,
        Duration::from_secs(5),
        4 * 1024 * 1024,
        &cancel,
    )
    .await
    .expect("connect stdio over duplex");

    assert_eq!(
        client
            .initialize_result()
            .and_then(|r| r.server_info.as_ref())
            .map(|i| i.name.as_str()),
        Some("mock-stdio")
    );

    let tools = client.list_tools(&cancel).await.expect("list tools");
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "list_files");
    assert_eq!(tools[1].name, "echo_text");

    let call_res = client
        .call_tool("echo_text", json!({ "text": "hello mcp" }), &cancel)
        .await
        .expect("call tool");
    assert!(!call_res.is_error);
    assert_eq!(call_res.content_text, "echo_text:hello mcp");

    client.shutdown().await;
    assert!(server_task.await.expect("server join"));
}

#[tokio::test]
async fn stdio_mcp_client_rejects_oversized_frame_and_enforces_timeout() {
    // 1. Oversized frame rejection
    let (client_read, mut server_write) = tokio::io::duplex(64 * 1024);
    let (mut server_read, client_write) = tokio::io::duplex(64 * 1024);
    let _oversize_srv = tokio::spawn(async move {
        let mut lines = BufReader::new(&mut server_read).lines();
        if let Ok(Some(_)) = lines.next_line().await {
            let huge = "x".repeat(4096);
            let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"{huge}\"}}\n");
            let _ = server_write.write_all(line.as_bytes()).await;
            let _ = server_write.flush().await;
        }
    });

    let cancel = StreamCancelToken::new();
    let err = McpStdioClient::connect_over_io(
        client_read,
        client_write,
        Duration::from_secs(5),
        1024,
        &cancel,
    )
    .await
    .expect_err("oversized frame must fail");
    assert!(matches!(err, McpError::MessageTooLarge(_)));

    // 2. Per-request timeout enforcement
    let (client_read2, _server_write2) = tokio::io::duplex(4096);
    let (_server_read2, client_write2) = tokio::io::duplex(4096);
    let err_timeout = McpStdioClient::connect_over_io(
        client_read2,
        client_write2,
        Duration::from_millis(80),
        4096,
        &cancel,
    )
    .await
    .expect_err("stalled server must time out");
    assert!(matches!(err_timeout, McpError::Timeout(_)));
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_mcp_real_subprocess_handles_calls_and_kills_cleanly_on_drop() {
    let script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"sh-mock","version":"0.1"}}}\n'
      ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping","description":"Ping tool","inputSchema":{"type":"object"}}]}}\n'
      ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"pong-from-process"}],"isError":false}}\n'
      ;;
  esac
done
"#;
    let cfg = McpServerConfig::new_stdio(
        "sh-mock",
        "/bin/sh",
        vec!["-c".to_string(), script.to_string()],
    );
    let cancel = StreamCancelToken::new();
    let mut client = McpStdioClient::connect(&cfg, &cancel)
        .await
        .expect("spawn real sh mock MCP server");
    let pid = client.child_id().expect("child pid present");
    assert!(pid > 0);

    let tools = client.list_tools(&cancel).await.expect("list_tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "ping");

    let out = client
        .call_tool("ping", json!({}), &cancel)
        .await
        .expect("call_tool");
    assert_eq!(out.content_text, "pong-from-process");

    // Dropping/shutting down terminates the spawned process cleanly.
    client.shutdown().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let still_alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|s| s.success());
    assert!(
        !still_alive,
        "spawned stdio MCP child must exit on shutdown"
    );
}

#[tokio::test]
async fn http_mcp_client_supports_json_sse_session_id_and_keychain_auth_header() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let server_task = tokio::spawn(async move {
        let mut saw_auth = false;
        let mut saw_session_on_list = false;
        let mut saw_session_on_call = false;
        let mut saw_delete = false;

        for _ in 0..5 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut raw = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                let n = sock.read(&mut tmp).await.expect("read req");
                if n == 0 {
                    break None;
                }
                raw.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break Some(pos + 4);
                }
            };
            let Some(hdr_end) = header_end else {
                continue;
            };
            let header_text = String::from_utf8_lossy(&raw[..hdr_end]).to_string();
            let content_len = header_text
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while raw.len() < hdr_end + content_len {
                let n = sock.read(&mut tmp).await.expect("read body");
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&tmp[..n]);
            }

            let headers_lower = header_text.to_ascii_lowercase();
            if headers_lower.contains("authorization: bearer mcp-secret-tok-999") {
                saw_auth = true;
            }
            if header_text.starts_with("DELETE ") {
                if headers_lower.contains("mcp-session-id: sess-xyz-42") {
                    saw_delete = true;
                }
                let resp =
                    "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(resp.as_bytes()).await;
                break;
            }

            let body_slice = &raw[hdr_end..(hdr_end + content_len).min(raw.len())];
            let msg: Value = serde_json::from_slice(body_slice).expect("valid JSON-RPC body");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();

            match method {
                "initialize" => {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "http-mock", "version": "2.0" }
                        }
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-xyz-42\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    sock.write_all(resp.as_bytes()).await.expect("write init");
                }
                "notifications/initialized" => {
                    let resp =
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.expect("write notif");
                }
                "tools/list" => {
                    if headers_lower.contains("mcp-session-id: sess-xyz-42") {
                        saw_session_on_list = true;
                    }
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "tools": [{
                                "name": "sse_query",
                                "description": "Returns SSE response",
                                "inputSchema": { "type": "object" }
                            }]
                        }
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    sock.write_all(resp.as_bytes()).await.expect("write list");
                }
                "tools/call" => {
                    if headers_lower.contains("mcp-session-id: sess-xyz-42") {
                        saw_session_on_call = true;
                    }
                    let sse = format!(
                        ": keepalive\n\nevent: message\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{{\"p\":1}}}}\n\nevent: message\ndata: {}\n\n",
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": "sse-payload-ok" }],
                                "isError": false
                            }
                        })
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        sse.len(),
                        sse
                    );
                    sock.write_all(resp.as_bytes()).await.expect("write sse");
                }
                _ => {}
            }
        }
        (
            saw_auth,
            saw_session_on_list,
            saw_session_on_call,
            saw_delete,
        )
    });

    let cfg = McpServerConfig::new_http("http-mock", format!("http://{addr}/mcp"));
    let cancel = StreamCancelToken::new();
    let secret = Zeroizing::new("mcp-secret-tok-999".to_string());

    let mut client = McpHttpClient::connect(&cfg, false, Some(secret), &cancel)
        .await
        .expect("connect Streamable HTTP MCP");
    assert_eq!(client.session_id(), Some("sess-xyz-42"));
    // Debug formatting must NEVER expose auth secret!
    let debug_str = format!("{client:?}");
    assert!(!debug_str.contains("mcp-secret-tok-999"));
    assert!(debug_str.contains("[REDACTED]"));

    let tools = client.list_tools(&cancel).await.expect("list_tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "sse_query");

    let res = client
        .call_tool("sse_query", json!({}), &cancel)
        .await
        .expect("SSE call_tool");
    assert_eq!(res.content_text, "sse-payload-ok");
    assert!(!res.is_error);

    client.shutdown().await;
    let (saw_auth, saw_list, saw_call, saw_del) = server_task.await.expect("join http mock");
    assert!(saw_auth, "Bearer auth header must be transmitted");
    assert!(saw_list, "Mcp-Session-Id must be echoed on tools/list");
    assert!(saw_call, "Mcp-Session-Id must be echoed on tools/call");
    assert!(saw_del, "Mcp-Session-Id must be sent on DELETE shutdown");
}

#[tokio::test]
async fn http_mcp_client_enforces_timeout_oversized_body_and_auth_rejection() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let _srv = tokio::spawn(async move {
        // Connection 1: HTTP 401 Unauthorized
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp =
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 6\r\nConnection: close\r\n\r\ndenied";
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Connection 2: oversized JSON body (> 512 byte test cap)
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = "a".repeat(2048);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        // Connection 3: stalled server for timeout test
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });

    let cfg = McpServerConfig::new_http("test-http", format!("http://{addr}/mcp"));
    let cancel = StreamCancelToken::new();

    let err_401 = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_secs(2),
        4096,
        &cancel,
    )
    .await
    .expect_err("401 must return Auth error");
    assert!(matches!(err_401, McpError::Auth(_)));

    let err_large =
        McpHttpClient::connect_with_limits(&cfg, false, None, Duration::from_secs(2), 512, &cancel)
            .await
            .expect_err("oversized body must return MessageTooLarge");
    assert!(matches!(err_large, McpError::MessageTooLarge(_)));

    let err_timeout = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_millis(100),
        4096,
        &cancel,
    )
    .await
    .expect_err("stalled HTTP server must time out");
    assert!(matches!(err_timeout, McpError::Timeout(_)));
}

#[tokio::test]
async fn mcp_manager_enforces_deny_policy_and_config_never_serializes_auth_secrets() {
    let mut srv = McpServerConfig::new_http("secure-srv", "https://mcp.example.com/rpc");
    assert_eq!(srv.policy_for_tool("read_docs"), McpToolPolicy::Ask);
    srv.set_tool_policy("dangerous_drop", McpToolPolicy::Deny);
    assert_eq!(srv.policy_for_tool("dangerous_drop"), McpToolPolicy::Deny);

    let manager = McpClientManager::new();
    let cancel = StreamCancelToken::new();
    let denied = manager
        .call_tool(&srv, false, None, "dangerous_drop", json!({}), &cancel)
        .await
        .expect_err("Deny policy must block unconditionally");
    assert!(matches!(denied, McpError::ToolDenied { .. }));

    // Disabled server is also rejected before network I/O
    let mut disabled = srv.clone();
    disabled.enabled = false;
    let err_disabled = manager
        .call_tool(&disabled, false, None, "read_docs", json!({}), &cancel)
        .await
        .expect_err("disabled server must be rejected");
    assert!(matches!(err_disabled, McpError::ServerDisabled(_)));

    // OS Keychain vault isolates MCP auth secrets completely from AiConfig
    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = AiCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);
    vault
        .store_mcp_auth_secret(
            &srv.id,
            Zeroizing::new("super-secret-mcp-token".to_string()),
        )
        .await
        .expect("store mcp secret");
    assert!(
        vault
            .has_mcp_auth_secret(&srv.id)
            .await
            .expect("has secret")
    );
    let loaded = vault
        .get_mcp_auth_secret(&srv.id, false)
        .await
        .expect("get secret")
        .expect("present");
    assert_eq!(loaded.as_str(), "super-secret-mcp-token");

    let mut cfg = AiConfig::default();
    cfg.mcp_servers.push(srv.clone());
    cfg.mcp_servers.push(McpServerConfig::new_stdio(
        "local-mcp",
        "pawsh",
        vec!["mcp".to_string()],
    ));
    let toml_str = toml::to_string(&cfg).expect("serialize toml");
    assert!(!toml_str.contains("super-secret-mcp-token"));
    let rt = AiConfig::from_toml(Some(&cfg.to_toml()));
    assert_eq!(rt.mcp_servers.len(), 2);
    assert_eq!(
        rt.mcp_servers[0].transport,
        McpTransportKind::StreamableHttp
    );
    assert_eq!(
        rt.mcp_servers[0].policy_for_tool("dangerous_drop"),
        McpToolPolicy::Deny
    );

    // Arg and env helper checks
    assert_eq!(
        split_shell_args(r#"-y "@scope/pkg name" --flag='a b'"#),
        vec!["-y", "@scope/pkg name", "--flag=a b"]
    );
    let env_map = parse_env_pairs("LOG_LEVEL=debug, NO_COLOR=1");
    assert_eq!(env_map.get("LOG_LEVEL").map(String::as_str), Some("debug"));
    assert!(format_env_pairs(&env_map).contains("NO_COLOR=1"));
}

#[tokio::test]
async fn http_mcp_client_rejects_redirects_and_returns_immediately_on_keep_open_sse() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    // 1. Secondary listener that MUST NEVER receive any redirected request or auth token!
    let target_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind redirect target");
    let target_addr = target_listener.local_addr().expect("target addr");
    let target_hit = Arc::new(AtomicBool::new(false));
    let target_hit_clone = Arc::clone(&target_hit);
    let target_task = tokio::spawn(async move {
        if let Ok((_sock, _)) = target_listener.accept().await {
            target_hit_clone.store(true, Ordering::Release);
        }
    });

    // Redirecting server sends 302 Location -> target_addr
    let redir_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind redir");
    let redir_addr = redir_listener.local_addr().expect("redir addr");
    let redir_task = tokio::spawn(async move {
        let (mut sock, _) = redir_listener.accept().await.expect("accept redir");
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{target_addr}/stolen\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });

    let redir_cfg = McpServerConfig::new_http("redir-srv", format!("http://{redir_addr}/mcp"));
    let cancel = StreamCancelToken::new();
    let redir_err = McpHttpClient::connect_with_limits(
        &redir_cfg,
        false,
        Some(Zeroizing::new("secret-token-never-redirect".to_string())),
        Duration::from_secs(2),
        4096,
        &cancel,
    )
    .await
    .expect_err("302 redirect must be rejected");
    assert!(
        matches!(redir_err, McpError::Transport(ref m) if m.contains("redirect")),
        "expected redirect rejection error, got: {redir_err:?}"
    );
    redir_task.await.expect("join redir");
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(
        !target_hit.load(Ordering::Acquire),
        "redirect target must NEVER be contacted or receive auth headers"
    );
    target_task.abort();

    // 2. Keep-open SSE server: responds to `initialize` + `notifications/initialized` + `tools/call`
    //    where `tools/call` emits a chunked `text/event-stream` event and intentionally keeps the
    //    TCP connection open for 10s — client MUST return immediately without waiting for EOF!
    let sse_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind keep-open sse");
    let sse_addr = sse_listener.local_addr().expect("sse addr");
    let sse_task = tokio::spawn(async move {
        // Req 1: initialize
        let (mut s1, _) = sse_listener.accept().await.expect("accept init");
        let mut buf = [0u8; 4096];
        let _ = s1.read(&mut buf).await;
        let init_body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "protocolVersion": "2025-03-26", "serverInfo": { "name": "keepopen", "version": "1.0" } }
        })
        .to_string();
        let init_resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            init_body.len(),
            init_body
        );
        let _ = s1.write_all(init_resp.as_bytes()).await;

        // Req 2: notifications/initialized
        let (mut s2, _) = sse_listener.accept().await.expect("accept notif");
        let _ = s2.read(&mut buf).await;
        let _ = s2
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;

        // Req 3: tools/call -> chunked text/event-stream that STAYS OPEN after emitting response!
        let (mut s3, _) = sse_listener.accept().await.expect("accept call");
        let _ = s3.read(&mut buf).await;
        let notif_ev =
            "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{}}\n\n";
        let resp_ev = format!(
            "data: {}\n\n",
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": { "content": [{ "type": "text", "text": "streamed-immediately" }], "isError": false }
            })
        );
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = s3.write_all(headers.as_bytes()).await;
        let chunk1 = format!("{:x}\r\n{notif_ev}\r\n", notif_ev.len());
        let chunk2 = format!("{:x}\r\n{resp_ev}\r\n", resp_ev.len());
        let _ = s3.write_all(chunk1.as_bytes()).await;
        let _ = s3.write_all(chunk2.as_bytes()).await;
        let _ = s3.flush().await;
        // Intentionally hold socket open far longer than test assertion window!
        tokio::time::sleep(Duration::from_secs(10)).await;
    });

    let sse_cfg = McpServerConfig::new_http("keepopen-sse", format!("http://{sse_addr}/mcp"));
    let mut client = McpHttpClient::connect_with_limits(
        &sse_cfg,
        false,
        None,
        Duration::from_secs(4),
        64 * 1024,
        &cancel,
    )
    .await
    .expect("connect keepopen");

    let t0 = Instant::now();
    let call_res = client
        .call_tool("live_query", json!({}), &cancel)
        .await
        .expect("keep-open SSE must return immediately once matching id arrives");
    assert_eq!(call_res.content_text, "streamed-immediately");
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "keep-open SSE should not wait for EOF/timeout, elapsed={:?}",
        t0.elapsed()
    );
    sse_task.abort();
}
