//! End-to-end tests for the optional opt-in Pawsh MCP Server over local IPC:
//! disabled-by-default rejection, explicit approval (`list_sessions`, P1.5-redacted
//! `read_scrollback`, `send_text`), explicit deny, and approval timeout -> Deny.

use crate::ipc::{
    IpcClient, IpcDispatchFuture, IpcError, IpcErrorCode, IpcRequest, IpcRequestHandler,
    IpcResponse, IpcResponseData, IpcServer, McpServerToolRequest, SessionSummary,
};
use crate::mcp_server::{
    IpcClientMcpDispatcher, PawshMcpServerConfig, build_pawsh_mcp_redactor, read_mcp_server_config,
    serve_mcp_stdio_loop, write_mcp_server_config,
};
use crate::workbench::mcp_approval::{
    McpApprovalHazard, PendingMcpApproval, classify_mcp_tool_hazard, format_mcp_tool_params_preview,
};
use parking_lot::Mutex;
use pawsh_config::AppConfig;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

fn temp_mcp_ipc_dir(tag: &str) -> PathBuf {
    let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
    #[cfg(unix)]
    let base = {
        let tmp = PathBuf::from("/tmp");
        if tmp.is_dir() {
            tmp
        } else {
            std::env::temp_dir()
        }
    };
    #[cfg(not(unix))]
    let base = std::env::temp_dir();
    let dir = base.join(format!("pw-mcp-{tag}-{}-{short_id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp mcp ipc dir");
    dir
}

#[derive(Clone, Copy)]
enum MockApprovalBehavior {
    Approve,
    Deny,
    TimeoutToDeny,
}

struct MockMcpWorkbenchHandler {
    enabled: AtomicBool,
    behavior: Mutex<MockApprovalBehavior>,
    sent_texts: Mutex<Vec<(Option<String>, String, bool)>>,
}

impl MockMcpWorkbenchHandler {
    fn new(enabled: bool, behavior: MockApprovalBehavior) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            behavior: Mutex::new(behavior),
            sent_texts: Mutex::new(Vec::new()),
        })
    }
}

impl IpcRequestHandler for MockMcpWorkbenchHandler {
    fn handle(&self, request: IpcRequest) -> IpcDispatchFuture {
        let enabled = self.enabled.load(Ordering::Acquire);
        let behavior = *self.behavior.lock();
        let sent_ref = self.sent_texts.lock().clone();
        let _ = sent_ref;

        match request {
            IpcRequest::McpToolCall { tool } => {
                if !enabled {
                    return Box::pin(async move {
                        IpcResponse::err(IpcError::disabled(
                            "Pawsh MCP Server is disabled by default",
                        ))
                    });
                }
                match behavior {
                    MockApprovalBehavior::Deny => Box::pin(async move {
                        IpcResponse::err(IpcError::denied("MCP tool request denied by user"))
                    }),
                    MockApprovalBehavior::TimeoutToDeny => Box::pin(async move {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        IpcResponse::err(IpcError::timed_out(
                            "MCP tool request timed out (defaulted to Deny)",
                        ))
                    }),
                    MockApprovalBehavior::Approve => {
                        let resp = match tool {
                            McpServerToolRequest::ListSessions => {
                                let sessions = vec![SessionSummary {
                                    session_id: "11111111-1111-4111-8111-111111111111".to_string(),
                                    window_id: "w1".to_string(),
                                    tab_id: "t1".to_string(),
                                    pane_id: "p1".to_string(),
                                    title: "zsh".to_string(),
                                    tab_title: "zsh".to_string(),
                                    transport_id: "local".to_string(),
                                    cwd: Some("/workspace/pawsh".to_string()),
                                    env_tag: Some("dev".to_string()),
                                    connected: true,
                                    focused: true,
                                    cols: 120,
                                    rows: 40,
                                }];
                                IpcResponse::ok(IpcResponseData::McpToolResult {
                                    payload: json!({ "sessions": sessions }),
                                    redacted_count: 0,
                                })
                            }
                            McpServerToolRequest::ReadScrollback { session_id, lines } => {
                                let raw = "cmd output ok\nAWS_ACCESS_KEY_ID=AKIA9999888877776666\nAuthorization: Bearer secret_mcp_tok_123456\n";
                                let redactor = build_pawsh_mcp_redactor(&AppConfig::default());
                                let res = redactor.redact_detailed(raw);
                                IpcResponse::ok(IpcResponseData::McpToolResult {
                                    payload: json!({
                                        "session_id": session_id.unwrap_or_else(|| "11111111-1111-4111-8111-111111111111".to_string()),
                                        "lines": lines.unwrap_or(100),
                                        "text": res.text,
                                    }),
                                    redacted_count: res.redacted_count,
                                })
                            }
                            McpServerToolRequest::SendText {
                                session_id,
                                text,
                                append_newline,
                            } => {
                                let bytes = text.len() + usize::from(append_newline);
                                self.sent_texts.lock().push((
                                    session_id.clone(),
                                    text,
                                    append_newline,
                                ));
                                IpcResponse::ok(IpcResponseData::McpToolResult {
                                    payload: json!({
                                        "session_id": session_id.unwrap_or_else(|| "11111111-1111-4111-8111-111111111111".to_string()),
                                        "bytes_written": bytes,
                                        "append_newline": append_newline,
                                    }),
                                    redacted_count: 0,
                                })
                            }
                        };
                        Box::pin(async move { resp })
                    }
                }
            }
            _ => Box::pin(async move {
                IpcResponse::err(IpcError::invalid_request("unexpected test IPC request"))
            }),
        }
    }
}

async fn run_mcp_session(ipc_client: IpcClient, requests: &[Value]) -> Vec<Value> {
    let (client_to_srv_r, mut client_to_srv_w) = tokio::io::duplex(64 * 1024);
    let (srv_to_client_r, srv_to_client_w) = tokio::io::duplex(64 * 1024);

    let dispatcher = Arc::new(IpcClientMcpDispatcher::with_client(ipc_client));
    let server_task = tokio::spawn(async move {
        serve_mcp_stdio_loop(BufReader::new(client_to_srv_r), srv_to_client_w, dispatcher)
            .await
            .expect("mcp stdio loop");
    });

    for req in requests {
        let line = format!("{req}\n");
        client_to_srv_w
            .write_all(line.as_bytes())
            .await
            .expect("write req");
    }
    client_to_srv_w.flush().await.expect("flush");
    drop(client_to_srv_w);

    let mut responses = Vec::new();
    let mut reader = BufReader::new(srv_to_client_r).lines();
    while let Ok(Some(line)) = reader.next_line().await {
        if !line.trim().is_empty() {
            responses.push(serde_json::from_str(&line).expect("valid JSON-RPC response"));
        }
    }
    server_task.await.expect("join stdio server");
    responses
}

#[test]
fn pawsh_mcp_config_defaults_disabled_and_roundtrips_cleanly() {
    let mut cfg = AppConfig::default();
    let default_mcp = read_mcp_server_config(&cfg);
    assert!(!default_mcp.enabled);
    assert_eq!(default_mcp.approval_timeout_secs, 60);

    write_mcp_server_config(
        &mut cfg,
        PawshMcpServerConfig {
            enabled: true,
            approval_timeout_secs: 999,
        },
    );
    let loaded = read_mcp_server_config(&cfg);
    assert!(loaded.enabled);
    assert_eq!(loaded.approval_timeout_secs, 300);
}

#[test]
fn pawsh_mcp_server_ipc_disabled_approve_redacted_deny_and_timeout_end_to_end() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("build runtime");
    let dir = temp_mcp_ipc_dir("e2e");
    let handler = MockMcpWorkbenchHandler::new(false, MockApprovalBehavior::Approve);
    let ipc_server = IpcServer::start_loopback_in_dir(rt.handle(), &dir, handler.clone())
        .expect("start loopback IPC");
    let client = IpcClient::discover_in_dir(&dir).expect("discover IPC");

    // 1. Disabled by default: tools/list works for discovery, tools/call is REJECTED with Disabled!
    let disabled_resps = rt.block_on(run_mcp_session(
        client.clone(),
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}}),
        ],
    ));
    assert_eq!(disabled_resps.len(), 3);
    let tools_arr = disabled_resps[1]
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array");
    let tool_names: Vec<&str> = tools_arr
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert_eq!(
        tool_names,
        vec!["list_sessions", "read_scrollback", "send_text"]
    );
    assert_eq!(
        disabled_resps[2].pointer("/result/isError"),
        Some(&json!(true))
    );
    assert!(
        disabled_resps[2]
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("Disabled")
    );

    // 2. Opt-in enabled + Explicit Approve: all 3 tools succeed AND read_scrollback is P1.5-redacted!
    handler.enabled.store(true, Ordering::Release);
    let approved_resps = rt.block_on(run_mcp_session(
        client.clone(),
        &[
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"read_scrollback","arguments":{"lines":50}}}),
            json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"send_text","arguments":{"text":"echo hi","append_newline":false}}}),
        ],
    ));
    assert_eq!(approved_resps.len(), 3);
    assert_eq!(
        approved_resps[0].pointer("/result/isError"),
        Some(&json!(false))
    );
    assert!(
        approved_resps[0]
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("/workspace/pawsh")
    );

    let scrollback_text = approved_resps[1]
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("scrollback text");
    assert_eq!(
        approved_resps[1].pointer("/result/isError"),
        Some(&json!(false))
    );
    assert!(scrollback_text.contains("cmd output ok"));
    assert!(
        !scrollback_text.contains("AKIA9999888877776666"),
        "AWS key MUST be P1.5-redacted in read_scrollback"
    );
    assert!(
        !scrollback_text.contains("secret_mcp_tok_123456"),
        "Bearer token MUST be P1.5-redacted in read_scrollback"
    );

    assert_eq!(
        approved_resps[2].pointer("/result/isError"),
        Some(&json!(false))
    );
    assert_eq!(handler.sent_texts.lock().len(), 1);
    assert_eq!(handler.sent_texts.lock()[0].1, "echo hi");
    assert!(!handler.sent_texts.lock()[0].2);

    // 3. Explicit Deny returns isError=true and never writes to session!
    *handler.behavior.lock() = MockApprovalBehavior::Deny;
    let deny_resps = rt.block_on(run_mcp_session(
        client.clone(),
        &[json!({"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"send_text","arguments":{"text":"rm -rf /"}}})],
    ));
    assert_eq!(deny_resps[0].pointer("/result/isError"), Some(&json!(true)));
    assert!(
        deny_resps[0]
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("Denied")
    );
    assert_eq!(handler.sent_texts.lock().len(), 1);

    // 4. Approval Timeout defaults strictly to Deny!
    *handler.behavior.lock() = MockApprovalBehavior::TimeoutToDeny;
    let timeout_resps = rt.block_on(run_mcp_session(
        client,
        &[json!({"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"read_scrollback","arguments":{}}})],
    ));
    assert_eq!(
        timeout_resps[0].pointer("/result/isError"),
        Some(&json!(true))
    );
    assert!(
        timeout_resps[0]
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("TimedOut")
    );

    ipc_server.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pending_mcp_approval_hazard_classification_checkbox_gate_and_drop_defaults_to_deny() {
    let (h_list, chk_list) = classify_mcp_tool_hazard(&McpServerToolRequest::ListSessions, None);
    assert_eq!(h_list, McpApprovalHazard::Low);
    assert!(!chk_list);

    let (h_send_prod, chk_send_prod) = classify_mcp_tool_hazard(
        &McpServerToolRequest::SendText {
            session_id: None,
            text: "systemctl restart app".to_string(),
            append_newline: false,
        },
        Some("prod"),
    );
    assert_eq!(h_send_prod, McpApprovalHazard::Critical);
    assert!(chk_send_prod);

    let (tx, mut rx) = oneshot::channel::<IpcResponse>();
    let tool = McpServerToolRequest::SendText {
        session_id: None,
        text: "echo test".to_string(),
        append_newline: true,
    };
    let i18n = crate::i18n::test_snapshot_for_locale(pawsh_core::Locale::En);
    let preview = format_mcp_tool_params_preview(&tool, &i18n);
    assert!(preview.contains("echo test"));
    assert!(preview.contains("Enter"));

    let mut pending = PendingMcpApproval {
        request_id: 1,
        tool,
        pinned_session_id: None,
        target_session_label: "prod — bash".to_string(),
        target_cwd: Some("/srv".to_string()),
        target_env_tag: Some("prod".to_string()),
        hazard: McpApprovalHazard::Critical,
        params_preview: preview,
        requires_explicit_checkbox: true,
        confirmed_checkbox: false,
        remaining_secs: 60,
        total_timeout_secs: 60,
        reply_tx: Some(tx),
    };
    assert!(!pending.can_approve());
    pending.confirmed_checkbox = true;
    assert!(pending.can_approve());

    // Dropping without calling resolve_with MUST default to Denied!
    drop(pending);
    let dropped_resp = rx.try_recv().expect("drop must send Denied response");
    assert!(matches!(
        dropped_resp,
        IpcResponse::Err {
            error: IpcError {
                code: IpcErrorCode::Denied,
                ..
            }
        }
    ));

    // Embedded CR or LF with append_newline=false MUST still classify as Critical + checkbox!
    for payload in ["echo a\n", "echo b\r", "echo c\r\n"] {
        let req = McpServerToolRequest::SendText {
            session_id: None,
            text: payload.to_string(),
            append_newline: false,
        };
        let (h, req_chk) = classify_mcp_tool_hazard(&req, None);
        assert_eq!(h, McpApprovalHazard::Critical);
        assert!(req_chk);
        let prev = format_mcp_tool_params_preview(&req, &i18n);
        assert!(prev.contains("embedded newline"));
    }
}

#[test]
fn read_scrollback_redacts_multiline_pem_secret_before_tail_truncation() {
    let redactor = build_pawsh_mcp_redactor(&AppConfig::default());
    // PEM header sits 6 lines from the end; requesting only the last 3 lines MUST NOT leak
    // the private key body lines!
    let raw = [
        "line 1 ok",
        "-----BEGIN RSA PRIVATE KEY-----",
        "MIIEowIBAAKCAQEAtokenSecretBodyLine1111111111111111111111111111",
        "MIIEowIBAAKCAQEAtokenSecretBodyLine2222222222222222222222222222",
        "-----END RSA PRIVATE KEY-----",
        "tail line A",
        "tail line B",
    ]
    .join("\n");

    let (tailed, line_count, redacted_count) =
        crate::workbench::ipc_handler::redact_and_tail_scrollback(raw, 4, &redactor);
    assert!(redacted_count >= 1);
    assert!(line_count <= 4);
    assert!(
        !tailed.contains("tokenSecretBodyLine1111111111111111111111111111"),
        "PEM body line 1 must not leak across tail boundary: {tailed}"
    );
    assert!(
        !tailed.contains("tokenSecretBodyLine2222222222222222222222222222"),
        "PEM body line 2 must not leak across tail boundary: {tailed}"
    );
    assert!(tailed.contains("tail line B"));
}
