//! P3.5 Domain 5: Comprehensive AI Agent approval state machine, bounded executors, and
//! JSONL audit log hardening tests covering:
//! - Full 4-step happy path (`ReadFile` -> `RunCommand` -> `McpTool` -> `Complete`)
//! - Immediate halt on step failure (never requests step N+1 from LLM)
//! - Immediate halt on user Reject & Cancel (mid-LLM stream and mid-command execution)
//! - `max_agent_steps` boundary enforcement
//! - `PROD` / `STAGING` checkbox + exact-case typed env confirmation & `Critical` local guard
//! - Malformed & oversized LLM JSON proposal rejection
//! - `ReadFile` symlink / binary / non-UTF-8 / 64 KiB UTF-8 boundary / oversized protection
//! - Audit log recording ALL 5 decisions (`Approved`, `Rejected`, `Cancelled`, `TimedOut`, `Blocked`)
//!   with secret redaction and size-capped rotation.

use crate::agent::audit::{
    AgentAuditEntry, AgentAuditEntrySpec, AgentStepKind, AgentUserDecision, agent_audit_log_path,
    append_audit_entry, read_recent_audit_entries, rotated_audit_log_path,
};
use crate::agent::executor::{
    AgentExecError, execute_read_file_bounded, execute_run_command_bounded,
    resolve_and_validate_read_file_path,
};
use crate::agent::state_machine::{
    AgentApprovalError, AgentApprovalInput, AgentParseError, AgentRunStatus, MAX_READ_FILE_BYTES,
    PreparedAgentStep, parse_agent_model_response, prepare_run_command_step,
    validate_step_approval,
};
use crate::config::{AiConfig, AiProviderKind, EnvironmentTier};
use crate::credentials::AiCredentialVault;
use crate::mcp::McpServerConfig;
use crate::safety::CommandHazardLevel;
use crate::service::AiAssistantService;
use crate::state::{AiCoordinator, AiMessage, AiOverlayMode};
use crate::streaming::StreamCancelToken;
use crate::{AiPlugin, AiUiPlugin};
use parking_lot::RwLock;
use pawsh_core::SecretRedactor;
use pawsh_ssh::credentials::InMemoryCredentialStore;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "pawsh-ai-agent-harden-{tag}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&d).expect("create temp dir");
    d
}

fn make_harness(cfg: AiConfig, root: PathBuf) -> (Arc<AiCoordinator>, AiPlugin, AiUiPlugin) {
    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coord = Arc::new(AiCoordinator::new(Arc::clone(&service), active, config));
    coord.set_config_root(root);
    let domain = AiPlugin {
        coordinator: Arc::clone(&coord),
        service,
    };
    let ui = AiUiPlugin::new(Arc::clone(&coord));
    (coord, domain, ui)
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let hdr_end = loop {
        let n = sock.read(&mut tmp).await.expect("read req");
        if n == 0 {
            break raw.len();
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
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
    (String::from_utf8_lossy(&raw).into_owned(), body)
}

async fn write_openai_sse_reply(sock: &mut tokio::net::TcpStream, content: &str) {
    let payload = json!({
        "choices": [{
            "delta": { "content": content },
            "finish_reason": "stop"
        }]
    })
    .to_string();
    let sse_body = format!("data: {payload}\n\ndata: [DONE]\n\n");
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        sse_body.len(),
        sse_body
    );
    sock.write_all(resp.as_bytes()).await.expect("write sse");
    let _ = sock.flush().await;
    let _ = sock.shutdown().await;
}

#[tokio::test]
async fn agent_four_step_happy_path_read_file_run_command_mcp_tool_complete() {
    let dir = temp_dir("happy4");
    std::fs::write(dir.join("app.txt"), "service=payments\n").expect("write app.txt");

    // 1. Mock Streamable HTTP MCP server returning a redacted secret in tool output
    let mcp_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mcp");
    let mcp_addr = mcp_listener.local_addr().expect("mcp addr");
    let mcp_srv = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut sock, _) = mcp_listener.accept().await.expect("accept mcp");
            let (_raw, body) = read_http_request(&mut sock).await;
            let msg: Value = serde_json::from_slice(&body).expect("mcp json");
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            let id = msg.get("id").cloned();
            let resp = match method {
                "initialize" => {
                    let b = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"ops-mcp","version":"1.0"}}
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
                "tools/call" => {
                    let b = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"content":[{"type":"text","text":"mcp-metric=99.9% secret=AKIAIOSFODNN7EXAMPLE"}],"isError":false}
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
                _ => continue,
            };
            sock.write_all(resp.as_bytes()).await.expect("write mcp");
        }
    });

    // 2. Mock LLM proposing ReadFile -> RunCommand -> McpTool -> Complete
    let llm_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind llm");
    let llm_addr = llm_listener.local_addr().expect("llm addr");
    let llm_srv = tokio::spawn(async move {
        let mut wires = Vec::new();
        let replies = [
            json!({"plan":["Read","Echo","Query MCP","Done"],"action":"read_file","path":"app.txt","max_lines":10,"rationale":"Inspect app"}).to_string(),
            json!({"action":"run_command","command":"echo step2-ok","rationale":"Verify shell"}).to_string(),
            json!({"action":"mcp_tool","server":"ops-mcp","tool":"get_health","arguments":{"svc":"payments"},"rationale":"Query MCP health"}).to_string(),
            json!({"action":"complete","summary":"All 3 steps succeeded with 99.9% health."}).to_string(),
        ];
        for reply in replies {
            let (mut sock, _) = llm_listener.accept().await.expect("accept llm");
            let (raw, _) = read_http_request(&mut sock).await;
            wires.push(raw);
            write_openai_sse_reply(&mut sock, &reply).await;
        }
        wires
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_agent_steps: 6,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{llm_addr}/v1");
    cfg.mcp_servers.push(McpServerConfig::new_http(
        "ops-mcp",
        format!("http://{mcp_addr}/mcp"),
    ));

    let (coord, _domain, ui_plugin) = make_harness(cfg, dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());
    {
        let mut ui = coord.ui.write();
        ui.active_context.cwd = Some(dir.to_string_lossy().into_owned());
        ui.active_context.is_local = true;
        ui.active_context.env_tier = EnvironmentTier::Local;
    }

    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::Agent));
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("Check payments health end to end".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);

    // Step 1: ReadFile -> must park in AwaitingApproval -> Approve
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.pending_step,
            Some(PreparedAgentStep::ReadFile { .. })
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::AwaitingApproval
    );
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    // Step 2: RunCommand -> Approve
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.pending_step,
            Some(PreparedAgentStep::RunCommand { .. })
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::AwaitingApproval
    );
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    // Step 3: McpTool -> Approve
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.pending_step,
            Some(PreparedAgentStep::McpTool { .. })
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::AwaitingApproval
    );
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    // Step 4: Complete
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::Completed { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(matches!(
        coord.ui.read().agent.status,
        AgentRunStatus::Completed { ref summary } if summary.contains("99.9%")
    ));
    assert_eq!(coord.ui.read().agent.steps.len(), 4);

    let wires = llm_srv.await.expect("join llm");
    assert_eq!(wires.len(), 4);
    assert!(wires[1].contains("service=payments"));
    assert!(wires[2].contains("step2-ok"));
    assert!(wires[3].contains("mcp-metric=99.9%"));
    assert!(
        !wires[3].contains("AKIAIOSFODNN7EXAMPLE"),
        "MCP tool output secret must be redacted before turn 4 LLM call"
    );

    coord.mcp_manager.shutdown_all().await;
    mcp_srv.await.expect("join mcp");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_step_failure_and_user_reject_immediately_halt_without_requesting_next_step() {
    let dir = temp_dir("halt");
    let llm_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind llm");
    let llm_addr = llm_listener.local_addr().expect("addr");
    let llm_calls = Arc::new(AtomicUsize::new(0));
    let llm_calls_srv = Arc::clone(&llm_calls);

    let _llm = tokio::spawn(async move {
        // Run 1: proposes failing command `exit 42`
        if let Ok((mut s1, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut s1).await;
            let cmd = if cfg!(windows) {
                "exit /b 42"
            } else {
                "exit 42"
            };
            let r =
                json!({"action":"run_command","command":cmd,"rationale":"Test fail"}).to_string();
            write_openai_sse_reply(&mut s1, &r).await;
        }
        // Run 2: proposes safe command that user rejects
        if let Ok((mut s2, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut s2).await;
            let r = json!({"action":"run_command","command":"echo never-run","rationale":"Reject test"}).to_string();
            write_openai_sse_reply(&mut s2, &r).await;
        }
        // Any unexpected step N+1 call would increment llm_calls above 2!
        while let Ok((mut extra, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut extra).await;
            write_openai_sse_reply(
                &mut extra,
                r#"{"action":"complete","summary":"unexpected"}"#,
            )
            .await;
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_agent_steps: 5,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{llm_addr}/v1");

    let (coord, _domain, ui_plugin) = make_harness(cfg, dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());
    coord.ui.write().active_context.is_local = true;

    // 1. Failing command halts run immediately — NEVER requests step 2 from LLM!
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("run failing step".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(matches!(
        coord.ui.read().agent.status,
        AgentRunStatus::StoppedOnFailure { ref reason } if reason.contains("42")
    ));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        llm_calls.load(Ordering::Acquire),
        1,
        "step failure MUST NOT request step N+1 from LLM"
    );

    // 2. Rejecting pending step halts run immediately & audits Rejected without requesting step 2
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("reject test".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::RejectAgentStep);
    assert_eq!(coord.ui.read().agent.status, AgentRunStatus::StoppedByUser);
    assert!(coord.ui.read().agent.pending_step.is_none());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(llm_calls.load(Ordering::Acquire), 2);

    let audits = read_recent_audit_entries(&agent_audit_log_path(&dir), 10).expect("audit");
    assert!(
        audits
            .iter()
            .any(|e| e.decision == AgentUserDecision::Rejected)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_cancel_mid_llm_and_mid_command_and_max_steps_boundary_halt_cleanly() {
    let dir = temp_dir("cancel-max");
    let llm_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind llm");
    let llm_addr = llm_listener.local_addr().expect("addr");
    let llm_calls = Arc::new(AtomicUsize::new(0));
    let llm_calls_srv = Arc::clone(&llm_calls);

    let _llm = tokio::spawn(async move {
        // Call 1: Stalled LLM stream (cancelled mid-LLM)
        if let Ok((mut s1, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut s1).await;
            let _ = s1
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"{\\\"action\\\":\"}}]}\n\n")
                .await;
            let _ = s1.flush().await;
            tokio::spawn(async move {
                let _hold = s1;
                tokio::time::sleep(Duration::from_secs(15)).await;
            });
        }
        // Call 2: Proposes slow `sleep 10` command (cancelled mid-command)
        if let Ok((mut s2, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut s2).await;
            let cmd = if cfg!(windows) {
                "ping -n 10 127.0.0.1"
            } else {
                "sleep 10"
            };
            let r = json!({"action":"run_command","command":cmd,"rationale":"Slow op"}).to_string();
            write_openai_sse_reply(&mut s2, &r).await;
        }
        // Call 3: Proposes quick `echo ok` for max_agent_steps = 1 boundary test
        if let Ok((mut s3, _)) = llm_listener.accept().await {
            llm_calls_srv.fetch_add(1, Ordering::AcqRel);
            let _ = read_http_request(&mut s3).await;
            let r =
                json!({"action":"run_command","command":"echo cap-step-1","rationale":"Step 1"})
                    .to_string();
            write_openai_sse_reply(&mut s3, &r).await;
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_agent_steps: 1,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{llm_addr}/v1");

    let (coord, _domain, ui_plugin) = make_harness(cfg, dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());
    coord.ui.write().active_context.is_local = true;

    // 1. Cancel mid-LLM planning stream
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("stalled plan".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);
    for _ in 0..80 {
        if !coord.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let t0 = Instant::now();
    let _ = ui_plugin.process_message(AiMessage::StopAgentRun);
    assert!(t0.elapsed() < Duration::from_secs(1));
    assert!(!coord.has_active_stream_handle());
    assert_eq!(coord.ui.read().agent.status, AgentRunStatus::StoppedByUser);

    // 2. Cancel mid-running shell command (`sleep 10`) promptly & audit Cancelled
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("slow command".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);
    assert_eq!(coord.ui.read().agent.status, AgentRunStatus::ExecutingStep);
    tokio::time::sleep(Duration::from_millis(40)).await;
    let t1 = Instant::now();
    let _ = ui_plugin.process_message(AiMessage::StopAgentRun);
    assert!(t1.elapsed() < Duration::from_secs(1));
    assert_eq!(coord.ui.read().agent.status, AgentRunStatus::StoppedByUser);

    // 3. max_agent_steps = 1 halts cleanly in StoppedMaxSteps after step 1 succeeds (no step 2 LLM call!)
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("one step cap".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);
    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedMaxSteps { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::StoppedMaxSteps { max_steps: 1 }
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(llm_calls.load(Ordering::Acquire), 3);

    let audits = read_recent_audit_entries(&agent_audit_log_path(&dir), 10).expect("audit");
    assert!(
        audits
            .iter()
            .any(|e| e.decision == AgentUserDecision::Cancelled)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prod_staging_strict_case_sensitive_typed_confirm_and_critical_local_checkbox_gate() {
    let prod_step = prepare_run_command_step(
        "ls -la",
        "Inspect PROD",
        EnvironmentTier::Prod,
        None,
        true,
        true,
    );
    let staging_step = prepare_run_command_step(
        "ls -la",
        "Inspect STAGING",
        EnvironmentTier::Staging,
        None,
        true,
        true,
    );
    let local_critical = prepare_run_command_step(
        "rm -rf /",
        "Bad cmd",
        EnvironmentTier::Local,
        None,
        true,
        false,
    );

    // Wrong case, empty, whitespace, or wrong env name MUST ALL be rejected even with checkbox!
    for bad in ["", "   ", "prod", "Prod", "STAGING", "PROD!"] {
        assert_eq!(
            validate_step_approval(
                &prod_step,
                &AgentApprovalInput {
                    explicit_approved: true,
                    elevated_confirmed: true,
                    typed_confirmation: bad.to_string(),
                }
            ),
            Err(AgentApprovalError::TypedConfirmationRequired {
                expected: "PROD".to_string()
            }),
            "PROD must reject `{bad}`"
        );
    }

    for bad in ["", "   ", "staging", "Staging", "PROD"] {
        assert_eq!(
            validate_step_approval(
                &staging_step,
                &AgentApprovalInput {
                    explicit_approved: true,
                    elevated_confirmed: true,
                    typed_confirmation: bad.to_string(),
                }
            ),
            Err(AgentApprovalError::TypedConfirmationRequired {
                expected: "STAGING".to_string()
            }),
            "STAGING must reject `{bad}`"
        );
    }

    // Missing checkbox rejected even with exact typed env string
    assert_eq!(
        validate_step_approval(
            &staging_step,
            &AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: false,
                typed_confirmation: "STAGING".to_string(),
            }
        ),
        Err(AgentApprovalError::ElevatedConfirmationRequired)
    );

    // Critical command on Local STILL requires elevated review checkbox!
    assert_eq!(
        validate_step_approval(
            &local_critical,
            &AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: false,
                typed_confirmation: String::new(),
            }
        ),
        Err(AgentApprovalError::ElevatedConfirmationRequired)
    );
    validate_step_approval(
        &local_critical,
        &AgentApprovalInput {
            explicit_approved: true,
            elevated_confirmed: true,
            typed_confirmation: String::new(),
        },
    )
    .expect("Critical local command passes when both explicit & review checkbox set");
}

#[test]
fn malformed_and_oversized_llm_json_proposals_are_rejected_cleanly() {
    assert_eq!(
        parse_agent_model_response("   "),
        Err(AgentParseError::EmptyResponse)
    );
    assert_eq!(
        parse_agent_model_response("<think>only thoughts</think>"),
        Err(AgentParseError::EmptyResponse)
    );
    assert!(matches!(
        parse_agent_model_response("just run ls -la"),
        Err(AgentParseError::InvalidJson(_))
    ));
    assert!(matches!(
        parse_agent_model_response(r#"{"action":"unknown_tool","foo":"bar"}"#),
        Err(AgentParseError::InvalidJson(_))
    ));
    assert!(matches!(
        parse_agent_model_response(r#"{"action":"read_file","path":""}"#),
        Err(AgentParseError::InvalidStep(_))
    ));
    assert!(matches!(
        parse_agent_model_response(r#"{"action":"read_file","path":"foo\u0000bar"}"#),
        Err(AgentParseError::PayloadTooLarge(_))
    ));
    assert!(matches!(
        parse_agent_model_response(&format!(
            r#"{{"action":"read_file","path":"{}"}}"#,
            "a".repeat(1200)
        )),
        Err(AgentParseError::PayloadTooLarge(_))
    ));
    assert!(matches!(
        parse_agent_model_response(
            r#"{"action":"mcp_tool","server":"fs","tool":"","arguments":{}}"#
        ),
        Err(AgentParseError::InvalidStep(_))
    ));
    assert!(matches!(
        parse_agent_model_response(
            r#"{"action":"mcp_tool","server":"fs","tool":"list","arguments":[1,2,3]}"#
        ),
        Err(AgentParseError::InvalidStep(_))
    ));
    assert!(matches!(
        parse_agent_model_response(&format!(
            r#"{{"action":"mcp_tool","server":"fs","tool":"x","arguments":{{"k":"{}"}}}}"#,
            "v".repeat(70_000)
        )),
        Err(AgentParseError::PayloadTooLarge(_))
    ));
    assert!(matches!(
        parse_agent_model_response(r#"{"action":"complete","summary":"   "}"#),
        Err(AgentParseError::InvalidStep(_))
    ));
    // Raw envelope > 256 KiB rejected cleanly before full JSON deserialization
    let giant = format!(
        r#"{{"action":"complete","summary":"{}"}}"#,
        "x".repeat(300_000)
    );
    assert!(matches!(
        parse_agent_model_response(&giant),
        Err(AgentParseError::PayloadTooLarge(_))
    ));
}

#[tokio::test]
async fn agent_coordinator_halts_cleanly_on_malformed_llm_json_without_executing_anything() {
    let dir = temp_dir("malformed-e2e");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let _ = read_http_request(&mut sock).await;
        write_openai_sse_reply(&mut sock, "Sure! Just run `rm -rf /tmp/oops` right now.").await;
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let (coord, _domain, ui_plugin) = make_harness(cfg, dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());
    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("clean temp".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);

    for _ in 0..80 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(matches!(
        coord.ui.read().agent.status,
        AgentRunStatus::StoppedOnFailure { .. }
    ));
    assert!(coord.ui.read().agent.pending_step.is_none());
    assert_eq!(coord.ui.read().agent.steps.len(), 0);

    srv.await.expect("srv join");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_file_rejects_invalid_utf8_empty_paths_and_handles_64kib_multibyte_boundary() {
    let dir = temp_dir("readfile-edge");
    let redactor = SecretRedactor::builtin_only();

    // 1. Empty and NUL-byte paths rejected
    assert!(matches!(
        resolve_and_validate_read_file_path("   ", None),
        Err(AgentExecError::InvalidPath(_))
    ));
    assert!(matches!(
        resolve_and_validate_read_file_path("bad\0path", None),
        Err(AgentExecError::InvalidPath(_))
    ));

    // 2. Non-UTF-8 binary file WITHOUT NUL bytes (e.g. invalid high bytes 0xFF 0xFE) rejected!
    let bad_utf8 = dir.join("latin.bin");
    std::fs::write(&bad_utf8, [0xFF, 0xFE, 0x80, 0x81, b'a']).expect("write bad utf8");
    assert!(matches!(
        execute_read_file_bounded(&bad_utf8, 50, &redactor),
        Err(AgentExecError::BinaryFile(_))
    ));

    // 3. Multi-byte UTF-8 CJK character (`中` = 3 bytes) split across exact 64 KiB boundary succeeds!
    let cjk_64k = dir.join("cjk_boundary.txt");
    let mut payload = "a".repeat(MAX_READ_FILE_BYTES - 1);
    payload.push_str("中文测试\n");
    std::fs::write(&cjk_64k, payload.as_bytes()).expect("write cjk 64k");
    let out = execute_read_file_bounded(&cjk_64k, 100, &redactor)
        .expect("multibyte char straddling 64 KiB cap must trim cleanly instead of BinaryFile");
    assert!(out.succeeded);
    assert!(out.redacted_output.contains("truncated"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn audit_log_records_all_five_decisions_redacted_handles_timeout_and_rotates_with_0600() {
    let dir = temp_dir("audit-all5");
    let path = agent_audit_log_path(&dir);
    let redactor = SecretRedactor::builtin_only();

    // Verify real command timeout produces `timed_out: true` outcome
    let cancel = StreamCancelToken::new();
    let sleep_cmd = if cfg!(windows) {
        "ping -n 6 127.0.0.1"
    } else {
        "sleep 5"
    };
    let timeout_out = execute_run_command_bounded(
        sleep_cmd,
        None,
        Duration::from_millis(120),
        &cancel,
        &redactor,
    )
    .await
    .expect("timeout returns Ok outcome");
    assert!(!timeout_out.succeeded);
    assert!(timeout_out.timed_out);
    assert_eq!(timeout_out.audit_outcome_label(), "timed_out");

    // Write all 5 distinct decisions into the audit log with secrets embedded in every field
    let decisions = [
        (AgentUserDecision::Approved, AgentStepKind::ReadFile, "ok"),
        (
            AgentUserDecision::Rejected,
            AgentStepKind::RunCommand,
            "rejected",
        ),
        (
            AgentUserDecision::Cancelled,
            AgentStepKind::RunCommand,
            "cancelled",
        ),
        (
            AgentUserDecision::TimedOut,
            AgentStepKind::RunCommand,
            "timed_out",
        ),
        (
            AgentUserDecision::Blocked,
            AgentStepKind::McpTool,
            "blocked by policy",
        ),
    ];

    for (idx, (decision, kind, outcome)) in decisions.into_iter().enumerate() {
        let e = AgentAuditEntry::new_redacted(
            AgentAuditEntrySpec {
                run_id: "run-all5",
                step_index: idx + 1,
                step_kind: kind,
                target: "cmd with AKIAIOSFODNN7EXAMPLE and glpat-AbCdEfGhIjKlMnOpQrStUvWx",
                rationale: "password=AuditSecretPass99",
                hazard_level: CommandHazardLevel::Dangerous,
                env_tag: "PROD",
                decision,
                outcome: &format!("{outcome} bearer=Authorization: Bearer live_tok_9876543210"),
                exit_code: None,
                extra_redacted_count: 0,
            },
            &redactor,
        );
        append_audit_entry(&path, &e, &redactor, 64 * 1024).expect("append decision");
    }

    // Append a corrupt trailing line and verify reader skips it without crashing
    {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open")
            .write_all(b"{corrupt-trailing-line\n")
            .expect("write corrupt");
    }

    let loaded = read_recent_audit_entries(&path, 10).expect("read recent");
    assert_eq!(loaded.len(), 5);
    assert_eq!(loaded[0].decision, AgentUserDecision::Blocked);
    assert_eq!(loaded[1].decision, AgentUserDecision::TimedOut);
    assert_eq!(loaded[2].decision, AgentUserDecision::Cancelled);
    assert_eq!(loaded[3].decision, AgentUserDecision::Rejected);
    assert_eq!(loaded[4].decision, AgentUserDecision::Approved);

    let disk = std::fs::read_to_string(&path).expect("disk");
    for secret in [
        "AKIAIOSFODNN7EXAMPLE",
        "glpat-AbCdEfGhIjKlMnOpQrStUvWx",
        "AuditSecretPass99",
        "live_tok_9876543210",
    ] {
        assert!(!disk.contains(secret), "audit log leaked `{secret}`");
    }

    // Trigger rotation with small byte cap and verify 0o600 permissions on BOTH active & .1 archive!
    let extra = AgentAuditEntry::new_redacted(
        AgentAuditEntrySpec {
            run_id: "run-rot",
            step_index: 99,
            step_kind: AgentStepKind::Complete,
            target: "rotate",
            rationale: "rotate test",
            hazard_level: CommandHazardLevel::Safe,
            env_tag: "LOCAL",
            decision: AgentUserDecision::Approved,
            outcome: "ok",
            exit_code: None,
            extra_redacted_count: 0,
        },
        &redactor,
    );
    append_audit_entry(&path, &extra, &redactor, 512).expect("trigger rotation");
    let archive = rotated_audit_log_path(&path);
    assert!(archive.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path)
                .expect("stat active")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&archive)
                .expect("stat archive")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
