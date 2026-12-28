//! Unit and mock-LLM integration tests for AI Agent Mode state machine, safety/hazard
//! double-confirm gates, bounded `ReadFile`, MCP policy enforcement, JSONL audit log, and
//! plugin hot-disable cleanup.

use crate::agent::audit::{
    AgentAuditEntry, AgentAuditEntrySpec, AgentStepKind, AgentUserDecision, agent_audit_log_path,
    append_audit_entry, clear_audit_log, read_recent_audit_entries, rotated_audit_log_path,
};
use crate::agent::executor::{
    execute_read_file_bounded, execute_run_command_bounded, resolve_and_validate_read_file_path,
};
use crate::agent::state_machine::{
    AgentApprovalError, AgentApprovalInput, AgentProposedAction, AgentRunState, AgentRunStatus,
    AgentStepOutcome, MAX_READ_FILE_BYTES, PreparedAgentStep, parse_agent_model_response,
    prepare_mcp_tool_step, prepare_run_command_step, validate_step_approval,
};
use crate::config::{AiConfig, AiProviderKind, EnvironmentTier};
use crate::credentials::AiCredentialVault;
use crate::mcp::{McpServerConfig, McpToolPolicy};
use crate::safety::{CommandHazardLevel, classify_command_hazard};
use crate::service::AiAssistantService;
use crate::state::{AiCoordinator, AiMessage, AiOverlayMode};
use crate::streaming::StreamCancelToken;
use crate::{AiPlugin, AiUiPlugin, PLUGIN_ID};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SecretRedactor};
use pawsh_plugin_api::{PawshPlugin, PluginDeactivateContext};
use pawsh_ssh::credentials::InMemoryCredentialStore;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ai-agent-{tag}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_agent_harness(cfg: AiConfig, root: PathBuf) -> (Arc<AiCoordinator>, AiPlugin, AiUiPlugin) {
    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(Arc::clone(&service), active, config));
    coordinator.set_config_root(root);
    let domain = AiPlugin {
        coordinator: Arc::clone(&coordinator),
        service,
    };
    let ui = AiUiPlugin::new(Arc::clone(&coordinator));
    (coordinator, domain, ui)
}

#[test]
fn parser_strictly_parses_structured_steps_strips_think_and_rejects_invalid_output() {
    let raw = "<think>internal thought rm -rf /</think>\n```json\n{\"plan\":[\"Inspect Cargo.toml\",\"Run check\"],\"action\":\"read_file\",\"path\":\"Cargo.toml\",\"max_lines\":50,\"rationale\":\"Inspect dependencies\"}\n```";
    let parsed = parse_agent_model_response(raw).expect("parse valid read_file");
    assert_eq!(parsed.plan.len(), 2);
    assert_eq!(
        parsed.step,
        AgentProposedAction::ReadFile {
            path: "Cargo.toml".to_string(),
            max_lines: 50,
            rationale: "Inspect dependencies".to_string(),
        }
    );

    // Unstructured prose MUST be rejected (never silently executed!).
    let _ = parse_agent_model_response("Sure, just run rm -rf /tmp/foo!").unwrap_err();
    // Empty command MUST be rejected.
    let _ =
        parse_agent_model_response(r#"{"action":"run_command","command":"   ","rationale":"x"}"#)
            .unwrap_err();
    // Oversized command MUST be rejected.
    let huge = "a".repeat(5000);
    let _ = parse_agent_model_response(&format!(
        "{{\"action\":\"run_command\",\"command\":\"{huge}\",\"rationale\":\"x\"}}"
    ))
    .unwrap_err();
}

#[test]
fn hazard_classification_zero_auto_execute_and_prod_staging_double_confirm_enforcement() {
    assert_eq!(
        classify_command_hazard("ls -la", EnvironmentTier::Local).level,
        CommandHazardLevel::Safe
    );
    assert_eq!(
        classify_command_hazard("mkdir build", EnvironmentTier::Local).level,
        CommandHazardLevel::Caution
    );
    assert_eq!(
        classify_command_hazard("kubectl delete pod api-0", EnvironmentTier::Local).level,
        CommandHazardLevel::Dangerous
    );
    assert_eq!(
        classify_command_hazard("rm -rf /", EnvironmentTier::Local).level,
        CommandHazardLevel::Critical
    );

    // PROD escalates Safe -> Caution and Dangerous -> Critical, requiring checkbox + typed "PROD".
    let prod_step = prepare_run_command_step(
        "kubectl delete pod api-0",
        "Restart stuck pod",
        EnvironmentTier::Prod,
        Some("/srv".to_string()),
        true,
        true,
    );
    assert_eq!(prod_step.hazard_level(), CommandHazardLevel::Critical);
    assert!(prod_step.requires_double_confirm());
    assert_eq!(prod_step.required_typed_confirmation(), Some("PROD"));

    // 1. Zero auto-execution: explicit_approved=false ALWAYS fails!
    assert_eq!(
        validate_step_approval(
            &prod_step,
            &AgentApprovalInput {
                explicit_approved: false,
                elevated_confirmed: true,
                typed_confirmation: "PROD".to_string(),
            }
        ),
        Err(AgentApprovalError::ExplicitApprovalRequired)
    );

    // 2. Missing checkbox fails even if typed phrase matches!
    assert_eq!(
        validate_step_approval(
            &prod_step,
            &AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: false,
                typed_confirmation: "PROD".to_string(),
            }
        ),
        Err(AgentApprovalError::ElevatedConfirmationRequired)
    );

    // 3. Wrong typed phrase fails even if checkbox is checked!
    assert_eq!(
        validate_step_approval(
            &prod_step,
            &AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: true,
                typed_confirmation: "yes".to_string(),
            }
        ),
        Err(AgentApprovalError::TypedConfirmationRequired {
            expected: "PROD".to_string()
        })
    );

    // 4. Succeeds ONLY when explicit_approved + elevated_confirmed + typed "PROD" are ALL present!
    validate_step_approval(
        &prod_step,
        &AgentApprovalInput {
            explicit_approved: true,
            elevated_confirmed: true,
            typed_confirmation: "PROD".to_string(),
        },
    )
    .expect("PROD approval with checkbox + typed PROD");

    // STAGING requires checkbox + typed "STAGING".
    let staging_step = prepare_run_command_step(
        "ls -la",
        "Inspect staging",
        EnvironmentTier::Staging,
        None,
        true,
        true,
    );
    assert_eq!(staging_step.required_typed_confirmation(), Some("STAGING"));
    validate_step_approval(
        &staging_step,
        &AgentApprovalInput {
            explicit_approved: true,
            elevated_confirmed: true,
            typed_confirmation: "STAGING".to_string(),
        },
    )
    .expect("STAGING approval with checkbox + typed STAGING");

    // Remote session blocks local execution unconditionally.
    let remote_step = prepare_run_command_step(
        "ls -la",
        "List remote",
        EnvironmentTier::Dev,
        None,
        false,
        false,
    );
    assert_eq!(
        validate_step_approval(
            &remote_step,
            &AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: true,
                typed_confirmation: String::new(),
            }
        ),
        Err(AgentApprovalError::RemoteSessionLocalExecBlocked)
    );
}

#[test]
fn state_machine_stops_immediately_on_failure_reject_cancel_max_steps_and_mcp_deny() {
    let redactor = SecretRedactor::new(true, &[]);

    // 1. Stop immediately on non-zero exit code
    let mut run = AgentRunState::start("check build", 5, EnvironmentTier::Local, &redactor);
    let step1 = prepare_run_command_step(
        "false",
        "Test fail",
        EnvironmentTier::Local,
        None,
        true,
        false,
    );
    assert!(
        run.apply_model_proposal("{}", vec!["Check".to_string()], Ok(step1), &redactor)
            .is_none()
    );
    assert_eq!(run.status, AgentRunStatus::AwaitingApproval);

    let (_idx, _approved) = run
        .approve_pending_step(&AgentApprovalInput {
            explicit_approved: true,
            elevated_confirmed: false,
            typed_confirmation: String::new(),
        })
        .expect("approve safe command");
    assert_eq!(run.status, AgentRunStatus::ExecutingStep);

    let (rec, should_continue) = run
        .finish_executing_step(
            &AgentStepOutcome {
                succeeded: false,
                exit_code: Some(1),
                redacted_output: "build failed".to_string(),
                redacted_secrets_count: 0,
                error: Some("command exited with non-zero status 1".to_string()),
                timed_out: false,
                duration_ms: 12,
            },
            &redactor,
        )
        .expect("finish executing");
    assert!(!should_continue);
    assert_eq!(rec.decision, AgentUserDecision::Approved);
    assert!(matches!(
        run.status,
        AgentRunStatus::StoppedOnFailure { .. }
    ));

    // 2. Stop immediately on user Reject
    let mut run2 = AgentRunState::start("inspect", 5, EnvironmentTier::Local, &redactor);
    let step2 = prepare_run_command_step("ls", "List", EnvironmentTier::Local, None, true, false);
    run2.apply_model_proposal("{}", Vec::new(), Ok(step2), &redactor);
    let rej_rec = run2.reject_pending_step(&redactor).expect("rejected");
    assert_eq!(rej_rec.decision, AgentUserDecision::Rejected);
    assert_eq!(run2.status, AgentRunStatus::StoppedByUser);

    // 3. Stop immediately on max_steps cap (max_steps = 1)
    let mut run3 = AgentRunState::start("one step cap", 1, EnvironmentTier::Local, &redactor);
    let step3 =
        prepare_run_command_step("echo ok", "Echo", EnvironmentTier::Local, None, true, false);
    run3.apply_model_proposal("{}", Vec::new(), Ok(step3), &redactor);
    run3.approve_pending_step(&AgentApprovalInput {
        explicit_approved: true,
        elevated_confirmed: false,
        typed_confirmation: String::new(),
    })
    .expect("approve");
    let (_, cont3) = run3
        .finish_executing_step(
            &AgentStepOutcome {
                succeeded: true,
                exit_code: Some(0),
                redacted_output: "ok".to_string(),
                redacted_secrets_count: 0,
                error: None,
                timed_out: false,
                duration_ms: 5,
            },
            &redactor,
        )
        .expect("finish");
    assert!(!cont3);
    assert_eq!(
        run3.status,
        AgentRunStatus::StoppedMaxSteps { max_steps: 1 }
    );

    // 4. Denied MCP tool blocks immediately and records Blocked decision
    let mut srv = McpServerConfig::new_stdio("fs", "echo", Vec::new());
    srv.set_tool_policy("delete_all", McpToolPolicy::Deny);
    let mcp_step = prepare_mcp_tool_step(
        &[srv],
        "fs",
        "delete_all",
        json!({ "token": "AKIAIOSFODNN7EXAMPLE" }),
        "Attempt denied tool",
        &redactor,
    )
    .expect("prepare mcp step");
    if let PreparedAgentStep::McpTool {
        ref redacted_arguments_preview,
        ..
    } = mcp_step
    {
        assert!(!redacted_arguments_preview.contains("AKIAIOSFODNN7EXAMPLE"));
    } else {
        panic!("expected McpTool");
    }

    let mut run4 = AgentRunState::start("mcp deny test", 5, EnvironmentTier::Local, &redactor);
    let blocked_rec = run4
        .apply_model_proposal("{}", Vec::new(), Ok(mcp_step), &redactor)
        .expect("blocked record emitted");
    assert_eq!(blocked_rec.decision, AgentUserDecision::Blocked);
    assert!(matches!(
        run4.status,
        AgentRunStatus::StoppedOnFailure { .. }
    ));
    assert!(run4.pending_step.is_none());
}

#[test]
fn read_file_enforces_regular_file_symlink_nofollow_64kib_binary_and_secret_redaction() {
    let dir = temp_test_dir("readfile");
    let redactor = SecretRedactor::new(true, &[]);

    // 1. Regular text file containing secrets -> strictly redacted!
    let secret_file = dir.join("config.env");
    std::fs::write(
        &secret_file,
        "LINE1=hello\nAWS_ACCESS_KEY_ID=AKIA9999888877776666\npassword=TopSecretPass42!\nLINE4=ok\n",
    )
    .expect("write secret file");

    let (resolved, size) =
        resolve_and_validate_read_file_path("config.env", Some(dir.to_string_lossy().as_ref()))
            .expect("resolve regular file");
    assert!(resolved.ends_with("config.env"));
    assert!(size > 0);

    let out = execute_read_file_bounded(&resolved, 100, &redactor).expect("read regular file");
    assert!(out.succeeded);
    assert!(out.redacted_output.contains("LINE1=hello"));
    assert!(!out.redacted_output.contains("AKIA9999888877776666"));
    assert!(!out.redacted_output.contains("TopSecretPass42!"));
    assert!(out.redacted_secrets_count >= 2);

    // 2. Oversized file (> 64 KiB) is strictly truncated without loading unbounded memory
    let big_file = dir.join("big.log");
    let big_data = "log-entry-line\n".repeat((MAX_READ_FILE_BYTES / 10) + 100);
    std::fs::write(&big_file, big_data).expect("write big file");
    let big_out = execute_read_file_bounded(&big_file, 1000, &redactor).expect("read big file");
    assert!(big_out.redacted_output.len() <= MAX_READ_FILE_BYTES + 128);
    assert!(big_out.redacted_output.contains("truncated"));

    // 3. Binary file (NUL bytes) is rejected
    let bin_file = dir.join("blob.bin");
    std::fs::write(&bin_file, b"\x7fELF\x00\x01\x02\x03").expect("write binary file");
    let _ = execute_read_file_bounded(&bin_file, 50, &redactor).unwrap_err();

    // 4. Directory is rejected
    let _ = resolve_and_validate_read_file_path(dir.to_string_lossy().as_ref(), None).unwrap_err();

    // 5. Symlink is rejected (lstat + O_NOFOLLOW)
    #[cfg(unix)]
    {
        let link = dir.join("symlink.env");
        std::os::unix::fs::symlink(&secret_file, &link).expect("create symlink");
        let _ =
            resolve_and_validate_read_file_path(link.to_string_lossy().as_ref(), None).unwrap_err();
        let _ = execute_read_file_bounded(&link, 50, &redactor).unwrap_err();
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audit_log_persists_redacted_jsonl_private_permissions_and_rotates() {
    let dir = temp_test_dir("audit");
    let path = agent_audit_log_path(&dir);
    let redactor = SecretRedactor::new(true, &[]);

    let entry = AgentAuditEntry::new_redacted(
        AgentAuditEntrySpec {
            run_id: "run-1",
            step_index: 1,
            step_kind: AgentStepKind::RunCommand,
            target: "curl -H 'Authorization: Bearer live_secret_9876543210' https://api.test",
            rationale: "password=AuditSecret99",
            hazard_level: CommandHazardLevel::Caution,
            env_tag: "PROD",
            decision: AgentUserDecision::Approved,
            outcome: "ok (exit 0)",
            exit_code: Some(0),
            extra_redacted_count: 0,
        },
        &redactor,
    );

    append_audit_entry(&path, &entry, &redactor, 2048).expect("append first");
    let disk_text = std::fs::read_to_string(&path).expect("read audit log");
    assert!(!disk_text.contains("live_secret_9876543210"));
    assert!(!disk_text.contains("AuditSecret99"));
    assert!(disk_text.contains("[REDACTED"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "audit log must enforce 0o600 private permissions"
        );
    }

    // Trigger rotation with small size cap
    for idx in 2..=12 {
        let e = AgentAuditEntry::new_redacted(
            AgentAuditEntrySpec {
                run_id: "run-rot",
                step_index: idx,
                step_kind: AgentStepKind::ReadFile,
                target: &format!("/workspace/file-{idx}.rs"),
                rationale: "Inspect source file",
                hazard_level: CommandHazardLevel::Safe,
                env_tag: "LOCAL",
                decision: AgentUserDecision::Approved,
                outcome: "ok",
                exit_code: None,
                extra_redacted_count: 0,
            },
            &redactor,
        );
        append_audit_entry(&path, &e, &redactor, 1024).expect("append for rotation");
    }

    assert!(
        rotated_audit_log_path(&path).is_file(),
        "rotated .1 archive must be created once cap exceeded"
    );
    let recent = read_recent_audit_entries(&path, 5).expect("read recent");
    assert!(!recent.is_empty() && recent[0].step_index == 12);

    clear_audit_log(&path).expect("clear");
    assert!(!path.exists());
    assert!(!rotated_audit_log_path(&path).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_multi_step_approve_feedback_complete_and_hot_disable_cleanup() {
    let dir = temp_test_dir("e2e");
    let notes_file = dir.join("notes.txt");
    std::fs::write(
        &notes_file,
        "status=healthy\nAWS_ACCESS_KEY_ID=AKIA1111222233334444\n",
    )
    .expect("seed file");

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock llm");
    let addr = listener.local_addr().expect("addr");

    let llm_server = tokio::spawn(async move {
        let mut wire_bodies = Vec::new();
        let replies = [
            json!({
                "plan": ["Read notes.txt", "Echo status", "Summarize"],
                "action": "read_file",
                "path": "notes.txt",
                "max_lines": 20,
                "rationale": "Check health file"
            })
            .to_string(),
            json!({
                "plan": ["Read notes.txt", "Echo status", "Summarize"],
                "action": "run_command",
                "command": "echo agent-verified-ok",
                "rationale": "Verify command execution"
            })
            .to_string(),
            json!({
                "action": "complete",
                "summary": "Health file is healthy and echo command succeeded."
            })
            .to_string(),
        ];

        for reply in replies {
            let (mut sock, _) = listener.accept().await.expect("accept llm");
            let mut raw = Vec::new();
            let mut tmp = [0u8; 4096];
            let hdr_end = loop {
                let n = sock.read(&mut tmp).await.expect("read llm req");
                if n == 0 {
                    break raw.len();
                }
                raw.extend_from_slice(&tmp[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let hdrs = String::from_utf8_lossy(&raw[..hdr_end]).to_string();
            let content_len = hdrs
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
                let n = sock.read(&mut tmp).await.expect("read llm body");
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&tmp[..n]);
            }
            wire_bodies.push(String::from_utf8_lossy(&raw).into_owned());

            let payload = json!({
                "choices": [{
                    "delta": { "content": reply },
                    "finish_reason": "stop"
                }]
            })
            .to_string();
            let sse_body = format!("data: {payload}\n\ndata: [DONE]\n\n");
            let sse = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            sock.write_all(sse.as_bytes()).await.expect("write sse");
            let _ = sock.flush().await;
            let _ = sock.shutdown().await;
        }
        wire_bodies
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_agent_steps: 5,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let (coord, mut domain, ui_plugin) = make_agent_harness(cfg, dir.clone());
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
        .set_text("Verify notes.txt health".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);

    // Wait for Step 1 (`ReadFile`) to park in AwaitingApproval — NEVER auto-executed!
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::AwaitingApproval,
        "feedback={:?} stream={:?} busy={}",
        coord.ui.read().feedback,
        coord.ui.read().stream,
        coord.ui.read().busy,
    );
    assert!(matches!(
        coord.ui.read().agent.pending_step,
        Some(PreparedAgentStep::ReadFile { .. })
    ));

    // Explicitly approve Step 1 (`ReadFile`)
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    // Wait for Step 2 (`RunCommand`) to park in AwaitingApproval
    for _ in 0..80 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval
            && matches!(
                coord.ui.read().agent.pending_step,
                Some(PreparedAgentStep::RunCommand { .. })
            )
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.steps.len(),
        1,
        "status={:?} pending={:?} executing={:?} feedback={:?}",
        coord.ui.read().agent.status,
        coord.ui.read().agent.pending_step,
        coord.ui.read().agent.executing_step,
        coord.ui.read().feedback,
    );
    assert!(matches!(
        coord.ui.read().agent.pending_step,
        Some(PreparedAgentStep::RunCommand { .. })
    ));

    // Explicitly approve Step 2 (`RunCommand`)
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    // Wait for Step 3 (`Complete`)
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
        AgentRunStatus::Completed { ref summary } if summary.contains("healthy")
    ));

    let wire_bodies = llm_server.await.expect("join mock llm");
    assert_eq!(wire_bodies.len(), 3);
    // Confirm file contents were redacted BEFORE feeding back to turn 2!
    assert!(wire_bodies[1].contains("status=healthy"));
    assert!(!wire_bodies[1].contains("AKIA1111222233334444"));
    assert!(wire_bodies[2].contains("agent-verified-ok"));

    // Confirm audit entries persisted to disk
    tokio::time::sleep(Duration::from_millis(40)).await;
    let audit_entries =
        read_recent_audit_entries(&agent_audit_log_path(&dir), 10).expect("read audit");
    assert!(audit_entries.len() >= 2);

    // Verify bounded command executor directly redacts secrets in stdout
    let cancel = StreamCancelToken::new();
    let cmd_out = execute_run_command_bounded(
        "echo AWS_KEY=AKIA9999888877776666",
        None,
        Duration::from_secs(5),
        &cancel,
        &SecretRedactor::new(true, &[]),
    )
    .await
    .expect("run echo");
    assert!(cmd_out.succeeded);
    assert!(!cmd_out.redacted_output.contains("AKIA9999888877776666"));

    // Verify plugin hot-disable cleans up agent state, MCP manager, and audit view!
    let mut ctx = PluginDeactivateContext {
        plugin_id: PluginId::from(PLUGIN_ID),
    };
    domain.deactivate(&mut ctx).expect("deactivate");
    assert_eq!(coord.ui.read().agent.status, AgentRunStatus::Idle);
    assert_eq!(coord.ui.read().audit_entries.len(), 0);
    assert_eq!(coord.mcp_manager.active_connection_count(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn run_command_does_not_hang_when_background_child_inherits_stdout_stderr() {
    use std::time::Instant;

    let cancel = StreamCancelToken::new();
    let redactor = SecretRedactor::new(true, &[]);
    let t0 = Instant::now();
    // Spawn a short-lived background child inheriting stdout/stderr (`sleep 3 &`) so it would
    // outlive our 2s assertion window if post-exit pipe draining were unbounded.
    let outcome = execute_run_command_bounded(
        "echo background-inherited-ok; sleep 3 &",
        None,
        Duration::from_secs(5),
        &cancel,
        &redactor,
    )
    .await
    .expect("bounded drain must finish promptly");
    assert!(outcome.succeeded);
    assert_eq!(outcome.exit_code, Some(0));
    assert!(
        outcome.redacted_output.contains("background-inherited-ok"),
        "expected stdout output captured before drain timeout, got: {:?}",
        outcome.redacted_output
    );
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "post-exit pipe drain must not hang on backgrounded children, elapsed={:?}",
        t0.elapsed()
    );
}

#[test]
fn agent_max_timeout_messages_live_config_updates_and_search_items() {
    use crate::agent::AiAgentKey;
    use crate::commands::build_settings_search_items;
    use crate::config::{
        DEFAULT_MAX_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS, MIN_AGENT_TIMEOUT_SECS,
    };
    use crate::overlay::AiOverlaySnapshot;
    use pawsh_plugin_api::HostAction;

    let dir = temp_test_dir("timeout-ui");
    let (coord, mut domain, ui_plugin) = make_agent_harness(AiConfig::default(), dir.clone());
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        DEFAULT_MAX_AGENT_TIMEOUT_SECS
    );

    // 1. Stepping +5 / -5 updates config and persists via SavePluginConfig
    let actions = ui_plugin.process_message(AiMessage::StepMaxAgentTimeout(5));
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        DEFAULT_MAX_AGENT_TIMEOUT_SECS + 5
    );
    let saved_toml = actions
        .iter()
        .find_map(|a| match a {
            HostAction::SavePluginConfig { config, .. } => Some(config),
            _ => None,
        })
        .expect("must emit SavePluginConfig");
    assert_eq!(
        AiConfig::from_toml(Some(saved_toml)).max_agent_timeout_secs,
        DEFAULT_MAX_AGENT_TIMEOUT_SECS + 5
    );

    // 2. Clamping at min/max bounds via StepMaxAgentTimeout and SetMaxAgentTimeout
    let _ = ui_plugin.process_message(AiMessage::StepMaxAgentTimeout(-10_000));
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        MIN_AGENT_TIMEOUT_SECS
    );
    let _ = ui_plugin.process_message(AiMessage::StepMaxAgentTimeout(10_000));
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        MAX_AGENT_TIMEOUT_SECS
    );
    let _ = ui_plugin.process_message(AiMessage::SetMaxAgentTimeout(300));
    assert_eq!(coord.config.read().max_agent_timeout_secs, 300);
    let _ = ui_plugin.process_message(AiMessage::SetMaxAgentTimeout(0));
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        MIN_AGENT_TIMEOUT_SECS
    );
    let _ = ui_plugin.process_message(AiMessage::SetMaxAgentTimeout(9_999));
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        MAX_AGENT_TIMEOUT_SECS
    );

    // 3. Snapshot reflects live value
    let snap = AiOverlaySnapshot::capture(&coord.config.read(), &coord.ui.read());
    assert_eq!(snap.agent.max_timeout_secs, MAX_AGENT_TIMEOUT_SECS);

    // 4. Live config hot-reload via PawshPlugin::on_config_changed takes effect & clamps
    let updated: toml::Value = toml::from_str("max_agent_timeout_secs = 120").expect("toml");
    domain.on_config_changed(&updated);
    assert_eq!(coord.config.read().max_agent_timeout_secs, 120);
    assert_eq!(
        coord.config.read().max_agent_timeout(),
        Duration::from_secs(120)
    );

    let out_of_range: toml::Value = toml::from_str("max_agent_timeout_secs = 1").expect("toml");
    domain.on_config_changed(&out_of_range);
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        MIN_AGENT_TIMEOUT_SECS
    );

    // 5. ResetDefaults restores DEFAULT_MAX_AGENT_TIMEOUT_SECS
    let _ = ui_plugin.process_message(AiMessage::ResetDefaults);
    assert_eq!(
        coord.config.read().max_agent_timeout_secs,
        DEFAULT_MAX_AGENT_TIMEOUT_SECS
    );

    // 6. Global Settings search includes the new timeout setting
    let search_items = build_settings_search_items(Some(&coord.config.read()));
    assert!(
        search_items
            .iter()
            .any(|item| item.title == AiAgentKey::FieldMaxAgentTimeout.key()),
        "Settings search must index FieldMaxAgentTimeout"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mcp_tool_executor_enforces_agent_max_timeout_ceiling_and_disconnects_stalled_server() {
    use crate::agent::executor::{McpToolExecParams, execute_mcp_tool_bounded_with_timeout};
    use crate::mcp::McpClientManager;
    use std::time::Instant;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mcp");
    let addr = listener.local_addr().expect("mcp addr");
    let srv_task = tokio::spawn(async move {
        for _ in 0..3 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut raw = Vec::new();
            let mut tmp = [0u8; 4096];
            let hdr_end = loop {
                let n = sock.read(&mut tmp).await.unwrap_or(0);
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
                let n = sock.read(&mut tmp).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&tmp[..n]);
            }
            let body = &raw[hdr_end..(hdr_end + cl).min(raw.len())];
            let msg: serde_json::Value = match serde_json::from_slice(body) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            match method {
                "initialize" => {
                    let b = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "serverInfo": {"name": "slow-mcp", "version": "1.0"}
                        }
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                }
                "notifications/initialized" => {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                }
                "tools/call" => {
                    // Stall far longer than agent's 200ms timeout cap (while server.timeout_secs = 30)
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                _ => {}
            }
        }
    });

    let manager = McpClientManager::new();
    let mut server = McpServerConfig::new_http("slow-mcp", format!("http://{addr}/mcp"));
    server.timeout_secs = 30;
    let cancel = StreamCancelToken::new();
    let redactor = SecretRedactor::new(true, &[]);

    let t0 = Instant::now();
    let outcome = execute_mcp_tool_bounded_with_timeout(
        McpToolExecParams {
            manager: &manager,
            server: &server,
            allow_insecure_http: true,
            auth_secret: None,
            tool: "slow_query",
            arguments: json!({}),
        },
        Duration::from_millis(200),
        &cancel,
        &redactor,
    )
    .await;

    assert!(!outcome.succeeded);
    assert!(outcome.timed_out);
    assert!(
        outcome
            .error
            .as_deref()
            .is_some_and(|e| e.contains("slow_query") && e.contains("timed out")),
        "unexpected MCP timeout error: {:?}",
        outcome.error
    );
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "MCP tool must obey agent max_timeout cap rather than waiting 30s, elapsed={:?}",
        t0.elapsed()
    );
    assert_eq!(manager.active_connection_count(), 0);

    srv_task.abort();
}

#[tokio::test]
async fn agent_planning_turn_uses_live_max_agent_timeout_from_config() {
    use std::time::Instant;

    let dir = temp_test_dir("plan-timeout");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind llm");
    let addr = listener.local_addr().expect("llm addr");
    let _srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            // Hold connection open without sending headers so the agent turn timeout triggers.
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        // Keep regular HTTP timeout high so only `max_agent_timeout_secs` can trigger at 5s.
        timeout_secs: 180,
        max_agent_timeout_secs: 120,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let (coord, mut domain, ui_plugin) = make_agent_harness(cfg.clone(), dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());

    // Live-update `max_agent_timeout_secs` to 5s via on_config_changed before starting run.
    let mut updated = cfg;
    updated.max_agent_timeout_secs = 5;
    domain.on_config_changed(&updated.to_toml());
    assert_eq!(coord.config.read().max_agent_timeout_secs, 5);

    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("Wait for slow planner".to_string());
    let started = Instant::now();
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);

    for _ in 0..400 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let elapsed = started.elapsed();
    assert!(
        matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { ref reason } if reason.contains("timed out")
        ),
        "expected timeout failure, got {:?}",
        coord.ui.read().agent.status
    );
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < Duration::from_secs(9),
        "planning turn must time out at configured ~5s max_agent_timeout_secs, elapsed={elapsed:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_run_command_step_uses_live_max_agent_timeout_and_records_timed_out() {
    use std::time::Instant;

    let dir = temp_test_dir("step-timeout");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind llm");
    let addr = listener.local_addr().expect("llm addr");
    let _srv = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let slow_cmd = if cfg!(windows) {
                "ping -n 15 127.0.0.1"
            } else {
                "sleep 15"
            };
            let reply = json!({
                "action": "run_command",
                "command": slow_cmd,
                "rationale": "Test configured agent step timeout"
            })
            .to_string();
            let payload = json!({
                "choices": [{
                    "delta": { "content": reply },
                    "finish_reason": "stop"
                }]
            })
            .to_string();
            let sse = format!("data: {payload}\n\ndata: [DONE]\n\n");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse.len(),
                sse
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.flush().await;
            let _ = sock.shutdown().await;
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        // Keep regular timeout high so only `max_agent_timeout_secs` triggers at 5s.
        timeout_secs: 180,
        max_agent_timeout_secs: 120,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let (coord, _domain, ui_plugin) = make_agent_harness(cfg, dir.clone());
    *coord.runtime.write() = Some(tokio::runtime::Handle::current());
    coord.ui.write().active_context.is_local = true;

    coord
        .ui
        .write()
        .inputs
        .agent_goal
        .set_text("Run slow command".to_string());
    let _ = ui_plugin.process_message(AiMessage::StartAgentRun);

    for _ in 0..100 {
        if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        coord.ui.read().agent.status,
        AgentRunStatus::AwaitingApproval
    );

    // Adjust timeout LIVE mid-run (before clicking Approve) via Settings UI message!
    let _ = ui_plugin.process_message(AiMessage::SetMaxAgentTimeout(5));
    assert_eq!(coord.config.read().max_agent_timeout_secs, 5);

    let started = Instant::now();
    let _ = ui_plugin.process_message(AiMessage::ApproveAgentStep);

    for _ in 0..400 {
        if matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { .. }
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let elapsed = started.elapsed();
    assert!(
        matches!(
            coord.ui.read().agent.status,
            AgentRunStatus::StoppedOnFailure { ref reason }
                if reason.contains("command timed out after 5s")
        ),
        "expected 5s command timeout, got {:?}",
        coord.ui.read().agent.status
    );
    assert!(
        elapsed >= Duration::from_secs(4) && elapsed < Duration::from_secs(9),
        "approved command step must time out at live-updated 5s timeout, elapsed={elapsed:?}"
    );
    let last_step = coord
        .ui
        .read()
        .agent
        .steps
        .last()
        .cloned()
        .expect("recorded timed out step");
    assert_eq!(last_step.decision, AgentUserDecision::TimedOut);
    assert!(last_step.outcome.is_some_and(|o| o.timed_out));

    let _ = std::fs::remove_dir_all(&dir);
}
