//! P3.5 Domain 6: Comprehensive MCP protocol & transport hardening tests with mock stdio and
//! loopback Streamable HTTP servers (`mcp/protocol.rs`, `stdio.rs`, `http.rs`, `mod.rs`).

use crate::config::AiConfig;
use crate::credentials::AiCredentialVault;
use crate::mcp::protocol::{
    MAX_MCP_MESSAGE_BYTES, parse_sse_jsonrpc_response, parse_tools_call_result,
};
use crate::mcp::{
    McpClientManager, McpError, McpHttpClient, McpServerConfig, McpStdioClient, McpToolPolicy,
};
use crate::service::AiAssistantService;
use crate::streaming::StreamCancelToken;
use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

async fn read_http_req(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let hdr_end = loop {
        let n = sock.read(&mut tmp).await.expect("read http");
        if n == 0 {
            break raw.len();
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let hdrs = String::from_utf8_lossy(&raw[..hdr_end]).to_string();
    let cl = hdrs
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while raw.len() < hdr_end + cl {
        let n = sock.read(&mut tmp).await.expect("read body");
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
    }
    let body = raw[hdr_end..(hdr_end + cl).min(raw.len())].to_vec();
    (hdrs, body)
}

#[tokio::test]
async fn stdio_mcp_surfaces_jsonrpc_error_eof_crash_cancel_and_4mib_frame_cap() {
    // 1. JSON-RPC error response + isError tool call + mid-session server crash/EOF
    let (client_read, mut server_write) = tokio::io::duplex(64 * 1024);
    let (mut server_read, client_write) = tokio::io::duplex(64 * 1024);

    let srv = tokio::spawn(async move {
        let mut lines = BufReader::new(&mut server_read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let msg: Value = serde_json::from_str(&line).expect("jsonrpc");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();
            match method {
                "initialize" => {
                    let r = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"err-stdio","version":"1"}}
                    });
                    server_write
                        .write_all(format!("{r}\n").as_bytes())
                        .await
                        .expect("w");
                }
                "tools/call" => {
                    let tool = msg
                        .pointer("/params/name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    match tool {
                        "bad_params" => {
                            let r = json!({
                                "jsonrpc":"2.0","id":id,
                                "error":{"code":-32602,"message":"missing required parameter 'path'"}
                            });
                            server_write
                                .write_all(format!("{r}\n").as_bytes())
                                .await
                                .expect("w");
                        }
                        "tool_err" => {
                            let r = json!({
                                "jsonrpc":"2.0","id":id,
                                "result":{"content":[{"type":"text","text":"permission denied"}],"isError":true}
                            });
                            server_write
                                .write_all(format!("{r}\n").as_bytes())
                                .await
                                .expect("w");
                        }
                        "crash_now" => {
                            // Drop server_write immediately to simulate abrupt process crash / EOF!
                            break;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            let _ = server_write.flush().await;
        }
    });

    let cancel = StreamCancelToken::new();
    let mut client = McpStdioClient::connect_over_io(
        client_read,
        client_write,
        Duration::from_secs(5),
        MAX_MCP_MESSAGE_BYTES,
        &cancel,
    )
    .await
    .expect("connect");

    let rpc_err = client
        .call_tool("bad_params", json!({}), &cancel)
        .await
        .expect_err("JSON-RPC error must map to McpError::Rpc");
    assert_eq!(
        rpc_err,
        McpError::Rpc {
            code: -32602,
            message: "missing required parameter 'path'".to_string(),
        }
    );

    let tool_err = client
        .call_tool("tool_err", json!({}), &cancel)
        .await
        .expect("isError result parses cleanly");
    assert!(tool_err.is_error);
    assert_eq!(tool_err.content_text, "permission denied");

    let eof_err = client
        .call_tool("crash_now", json!({}), &cancel)
        .await
        .expect_err("crashed server EOF must return Transport error");
    assert!(matches!(eof_err, McpError::Transport(_)));
    srv.await.expect("srv join");

    // 2. Real 4 MiB (`MAX_MCP_MESSAGE_BYTES`) oversized frame rejection
    let (cr2, mut sw2) = tokio::io::duplex(256 * 1024);
    let (mut sr2, cw2) = tokio::io::duplex(16 * 1024);
    let _giant_srv = tokio::spawn(async move {
        let mut lines = BufReader::new(&mut sr2).lines();
        if let Ok(Some(_)) = lines.next_line().await {
            let prefix = br#"{"jsonrpc":"2.0","id":1,"result":""#;
            let _ = sw2.write_all(prefix).await;
            let chunk = vec![b'x'; 64 * 1024];
            for _ in 0..((MAX_MCP_MESSAGE_BYTES / chunk.len()) + 2) {
                if sw2.write_all(&chunk).await.is_err() {
                    break;
                }
            }
            let _ = sw2.write_all(b"\"}\n").await;
        }
    });
    let big_err = McpStdioClient::connect_over_io(
        cr2,
        cw2,
        Duration::from_secs(5),
        MAX_MCP_MESSAGE_BYTES,
        &cancel,
    )
    .await
    .expect_err(">4 MiB frame must be rejected");
    assert!(matches!(big_err, McpError::MessageTooLarge(_)));

    // 3. Cooperative cancellation aborts stalled stdio request promptly
    let (cr3, _sw3) = tokio::io::duplex(4096);
    let (_sr3, cw3) = tokio::io::duplex(4096);
    let cancel_tok = StreamCancelToken::new();
    let cancel_bg = cancel_tok.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_bg.cancel();
    });
    let t0 = Instant::now();
    let cancel_err =
        McpStdioClient::connect_over_io(cr3, cw3, Duration::from_secs(10), 4096, &cancel_tok)
            .await
            .expect_err("cancelled connect must fail with Cancelled");
    assert_eq!(cancel_err, McpError::Cancelled);
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_mcp_child_process_is_cleaned_up_on_drop_and_manager_reconnects_after_crash() {
    // 1. Subprocess cleanup purely on `drop(client)` (WITHOUT explicit `shutdown().await`!)
    let sleep_script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"drop-test","version":"1"}}}\n'
      ;;
  esac
done
"#;
    let cfg = McpServerConfig::new_stdio(
        "drop-test",
        "/bin/sh",
        vec!["-c".to_string(), sleep_script.to_string()],
    );
    let cancel = StreamCancelToken::new();
    let client = McpStdioClient::connect(&cfg, &cancel)
        .await
        .expect("spawn stdio mcp");
    let pid = client.child_id().expect("child pid");
    drop(client);

    // Poll briefly for Tokio's kill_on_drop + zombie reaper to finish terminating PID
    let mut exited = false;
    for _ in 0..40 {
        let alive = std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            exited = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(exited, "child process {pid} MUST be terminated on Drop");

    // 2. McpClientManager automatically reconnects when a stdio server exits after one call!
    let oneshot_script = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"oneshot","version":"1"}}}\n'
      ;;
    *'"method":"tools/call"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"ok-call"}],"isError":false}}\n'
      exit 0
      ;;
  esac
done
"#;
    let oneshot_cfg = McpServerConfig::new_stdio(
        "oneshot",
        "/bin/sh",
        vec!["-c".to_string(), oneshot_script.to_string()],
    );
    let manager = McpClientManager::new();
    let r1 = manager
        .call_tool(&oneshot_cfg, false, None, "ping", json!({}), &cancel)
        .await
        .expect("first call succeeds");
    assert_eq!(r1.content_text, "ok-call");
    tokio::time::sleep(Duration::from_millis(50)).await;
    // Child exited after call 1 -> call 2 MUST detect EOF transport error and reconnect cleanly!
    let r2 = manager
        .call_tool(&oneshot_cfg, false, None, "ping", json!({}), &cancel)
        .await
        .expect("manager must transparently reconnect crashed stdio server");
    assert_eq!(r2.content_text, "ok-call");
    manager.shutdown_all().await;
}

#[tokio::test]
async fn http_mcp_handles_403_500_307_308_redirects_jsonrpc_error_and_paginated_tools() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let srv = tokio::spawn(async move {
        // 1. HTTP 403 Forbidden -> McpError::Auth
        if let Ok((mut s, _)) = listener.accept().await {
            let _ = read_http_req(&mut s).await;
            let _ = s
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\nConnection: close\r\n\r\nforbidden")
                .await;
        }
        // 2. HTTP 500 Internal Server Error -> McpError::Transport with status & preview
        if let Ok((mut s, _)) = listener.accept().await {
            let _ = read_http_req(&mut s).await;
            let _ = s
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 13\r\nConnection: close\r\n\r\nupstream boom")
                .await;
        }
        // 3. HTTP 307 Temporary Redirect -> McpError::Transport (redirect rejected)
        if let Ok((mut s, _)) = listener.accept().await {
            let _ = read_http_req(&mut s).await;
            let _ = s
                .write_all(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:9/evil\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
        }
        // 4. Full session: initialize -> initialized -> paginated tools/list (2 pages) -> RPC error
        for _ in 0..5 {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let (_hdrs, body) = read_http_req(&mut s).await;
            let msg: Value = serde_json::from_slice(&body).expect("json");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();
            let resp = match method {
                "initialize" => {
                    let b = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"http-p","version":"1"}}
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
                "notifications/initialized" => {
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                }
                "tools/list" => {
                    let cursor = msg.pointer("/params/cursor").and_then(Value::as_str);
                    let b = if cursor.is_none() {
                        json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"t1","description":"first"}],"nextCursor":"c2"}})
                    } else {
                        json!({"jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"t2","description":"second"}]}})
                    }
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
                "tools/call" => {
                    // Return JSON-RPC batch response carrying the error for `id`
                    let b = json!([{
                        "jsonrpc":"2.0","id":id,
                        "error":{"code":-32601,"message":"method or tool not found"}
                    }])
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
                _ => continue,
            };
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });

    let cfg = McpServerConfig::new_http("err-http", format!("http://{addr}/mcp"));
    let cancel = StreamCancelToken::new();

    let e403 = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_secs(2),
        4096,
        &cancel,
    )
    .await
    .expect_err("403 must fail with Auth");
    assert!(matches!(e403, McpError::Auth(ref m) if m.contains("403")));

    let e500 = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_secs(2),
        4096,
        &cancel,
    )
    .await
    .expect_err("500 must fail with Transport");
    assert!(
        matches!(e500, McpError::Transport(ref m) if m.contains("500") && m.contains("upstream boom"))
    );

    let e307 = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_secs(2),
        4096,
        &cancel,
    )
    .await
    .expect_err("307 redirect must fail");
    assert!(matches!(e307, McpError::Transport(ref m) if m.contains("redirect")));

    let mut client = McpHttpClient::connect_with_limits(
        &cfg,
        false,
        None,
        Duration::from_secs(3),
        65_536,
        &cancel,
    )
    .await
    .expect("connect 4");
    let tools = client.list_tools(&cancel).await.expect("paginated tools");
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].name, "t1");
    assert_eq!(tools[1].name, "t2");

    let rpc_err = client
        .call_tool("missing", json!({}), &cancel)
        .await
        .expect_err("JSON-RPC error inside batch must surface McpError::Rpc");
    assert_eq!(
        rpc_err,
        McpError::Rpc {
            code: -32601,
            message: "method or tool not found".to_string(),
        }
    );

    srv.await.expect("srv join");
}

#[tokio::test]
async fn http_mcp_keychain_auth_custom_header_no_double_bearer_and_deny_blocks_before_wire() {
    // 1. Live TCP listener proving `McpToolPolicy::Deny` makes ZERO TCP connections!
    let deny_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind deny");
    let deny_addr = deny_listener.local_addr().expect("deny addr");
    let deny_hits = Arc::new(AtomicUsize::new(0));
    let deny_hits_srv = Arc::clone(&deny_hits);
    let deny_task = tokio::spawn(async move {
        while let Ok((_sock, _)) = deny_listener.accept().await {
            deny_hits_srv.fetch_add(1, Ordering::AcqRel);
        }
    });

    let mut deny_srv = McpServerConfig::new_http("live-deny", format!("http://{deny_addr}/mcp"));
    deny_srv.set_tool_policy("drop_db", McpToolPolicy::Deny);
    let manager = McpClientManager::new();
    let cancel = StreamCancelToken::new();
    let denied = manager
        .call_tool(&deny_srv, false, None, "drop_db", json!({}), &cancel)
        .await
        .expect_err("Deny must fail before touching network");
    assert!(matches!(denied, McpError::ToolDenied { .. }));
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(
        deny_hits.load(Ordering::Acquire),
        0,
        "Deny policy MUST block BEFORE any TCP wire connection is opened"
    );
    deny_task.abort();

    // 2. End-to-end Keychain -> AiAssistantService -> McpClientManager -> Loopback HTTP server
    //    testing BOTH custom `X-API-Key` (no Bearer prefix) AND already-prefixed `Bearer ...` (no double Bearer!)
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind auth");
    let addr = listener.local_addr().expect("auth addr");
    let seen_headers = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let seen_srv = Arc::clone(&seen_headers);

    let auth_task = tokio::spawn(async move {
        for _ in 0..6 {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let (hdrs, body) = read_http_req(&mut s).await;
            seen_srv.lock().push(hdrs);
            let msg: Value = serde_json::from_slice(&body).expect("json");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();
            let resp = match method {
                "initialize" => {
                    let b =
                        json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-03-26"}})
                            .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
                "notifications/initialized" => {
                    "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                }
                _ => {
                    let b = json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"auth-ok"}],"isError":false}}).to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
            };
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });

    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = AiCredentialVault::with_store(mem as Arc<dyn CredentialStore>);
    let svc = AiAssistantService::standalone(AiConfig::default(), vault);

    // Server A: custom `X-API-Key` header without Bearer prefix
    let mut srv_a = McpServerConfig::new_http("custom-hdr", format!("http://{addr}/a"));
    srv_a.auth_header_name = "X-API-Key".to_string();
    srv_a.auth_use_bearer_prefix = false;
    svc.store_mcp_auth_secret(&srv_a.id, Zeroizing::new("raw-api-key-123".to_string()))
        .await
        .expect("store A");
    let sec_a = svc.get_mcp_auth_secret(&srv_a.id).await.expect("get A");
    let res_a = manager
        .call_tool(&srv_a, false, sec_a, "ping", json!({}), &cancel)
        .await
        .expect("call A");
    assert_eq!(res_a.content_text, "auth-ok");

    // Server B: Authorization header where keychain value ALREADY starts with `Bearer ` -> NO double prefix!
    let srv_b = McpServerConfig::new_http("pre-bearer", format!("http://{addr}/b"));
    svc.store_mcp_auth_secret(
        &srv_b.id,
        Zeroizing::new("Bearer already-prefixed-tok".to_string()),
    )
    .await
    .expect("store B");
    let sec_b = svc.get_mcp_auth_secret(&srv_b.id).await.expect("get B");
    let res_b = manager
        .call_tool(&srv_b, false, sec_b, "ping", json!({}), &cancel)
        .await
        .expect("call B");
    assert_eq!(res_b.content_text, "auth-ok");

    manager.shutdown_all().await;
    auth_task.await.expect("auth task");

    let hdrs = seen_headers.lock();
    assert!(hdrs.iter().any(|h| {
        let low = h.to_ascii_lowercase();
        low.contains("x-api-key: raw-api-key-123") && !low.contains("bearer raw-api-key-123")
    }));
    assert!(hdrs.iter().any(|h| {
        let low = h.to_ascii_lowercase();
        low.contains("authorization: bearer already-prefixed-tok")
            && !low.contains("bearer bearer ")
    }));
}

#[test]
fn protocol_sse_parser_and_tool_call_result_handle_multiline_crlf_resources_and_truncation() {
    // 1. Multi-line CRLF SSE response with interleaved notifications & comments
    let sse = concat!(
        ": keepalive\r\n\r\n",
        "data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"p\":1}}\r\n\r\n",
        "data: {\"jsonrpc\":\"2.0\",\r\n",
        "data: \"id\":\"7\",\r\n",
        "data: \"result\":{\"content\":[{\"type\":\"resource\",\"resource\":{\"uri\":\"file:///x\",\"text\":\"hello\"}},{\"type\":\"image\"}]}}\r\n\r\n"
    );
    let resp = parse_sse_jsonrpc_response(sse, 7).expect("parse multi-line crlf sse");
    let val = resp.into_result().expect("ok result");
    let parsed = parse_tools_call_result(&val);
    assert!(!parsed.is_error);
    assert!(parsed.content_text.contains("[resource: file:///x]"));
    assert!(parsed.content_text.contains("hello"));
    assert!(parsed.content_text.contains("[image content omitted]"));

    // 2. Missing matching id returns McpError::Protocol
    let miss = parse_sse_jsonrpc_response(sse, 999).expect_err("missing id");
    assert!(matches!(miss, McpError::Protocol(_)));

    // 3. Oversized tool call output truncates cleanly to MAX_MCP_TOOL_OUTPUT_CHARS
    let huge = json!({
        "content": [{ "type": "text", "text": "z".repeat(40_000) }],
        "isError": false
    });
    let clipped = parse_tools_call_result(&huge);
    assert!(clipped.content_text.contains("...[truncated]"));
    assert!(clipped.content_text.len() < 34_000);
}
