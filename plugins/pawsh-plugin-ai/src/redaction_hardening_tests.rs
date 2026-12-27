//! P3.5 Domain 2: Exhaustive P1.5 secret redaction hardening tests across EVERY required
//! secret class and ALL 5 AI flows (Generate, ExplainFailed, Summarize, Chat + context chips,
//! and Agent proposals + ReadFile + RunCommand + McpTool + JSONL audit log).

use crate::agent::{
    AgentAuditEntry, AgentAuditEntrySpec, AgentRunState, AgentStepKind, AgentStepOutcome,
    AgentUserDecision, McpToolExecParams, agent_audit_log_path, append_audit_entry,
    execute_mcp_tool_bounded, execute_read_file_bounded, execute_run_command_bounded,
    prepare_mcp_tool_step, prepare_run_command_step,
};
use crate::chat::preview_chat_outbound_payload;
use crate::config::{AiConfig, EnvironmentTier, ShellKind, TargetOs};
use crate::context_chips::{
    CommandBlockRecord, ContextChipKind, ContextChipSelection, ContextSnapshot, GitStatusInfo,
    GitStatusState, assemble_redacted_context,
};
use crate::credentials::AiCredentialVault;
use crate::mcp::{McpClientManager, McpServerConfig};
use crate::safety::CommandHazardLevel;
use crate::service::{
    AiAssistantService, CommandSynthesisRequest, ExplainFailedRequest, MultiTurnChatRequest,
    prepare_explain_failed_payload, prepare_multi_turn_chat_payload, prepare_summarize_payload,
    prepare_synthesis_payload,
};
use crate::state::{AiCoordinator, AiOverlayMode, FailedCommandRecord};
use crate::streaming::StreamCancelToken;
use parking_lot::RwLock;
use pawsh_core::{RedactionCategory, SecretRedactor, SessionId};
use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
use pawsh_ui::TextEditState;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Full corpus covering EVERY single required P3.5 secret class:
/// - AWS `AKIA` + `ASIA` + `aws_secret_access_key`
/// - Standalone JWT
/// - `password=...` CLI, JSON `"password": "..."`, YAML `password: ...`
/// - PEM RSA, EC, and ED25519 private key blocks
/// - GitHub `ghp_` and `github_pat_`
/// - GitLab `glpat-`
/// - Slack `xoxb-` and `xoxp-`
/// - OpenAI `sk-` and `sk-proj-`
/// - Anthropic `sk-ant-`
/// - Google Gemini `AIza...`
/// - HTTP `Authorization: Bearer` and `Authorization: Basic`
/// - `postgres://user:pass@host` connection string
const FULL_SECRET_CORPUS: &str = concat!(
    "AWS_ID=AKIAIOSFODNN7EXAMPLE AWS_TEMP=ASIA1234567890ABCDEF\n",
    "aws_secret_access_key=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\n",
    "JWT=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U\n",
    "password=CliPassword99!\n",
    "{\"password\": \"JsonPassword88!\"}\n",
    "password: YamlPassword77!\n",
    "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA_RSA_SECRET_BODY_111\n-----END RSA PRIVATE KEY-----\n",
    "-----BEGIN EC PRIVATE KEY-----\nMHcCAQEEI_EC_SECRET_BODY_222\n-----END EC PRIVATE KEY-----\n",
    "-----BEGIN ED25519 PRIVATE KEY-----\nMC4CAQAwBQYDK2Vw_ED25519_SECRET_BODY_333\n-----END ED25519 PRIVATE KEY-----\n",
    "GH_CLASSIC=ghp_1234567890abcdefghij1234567890\n",
    "GH_FINE=github_pat_11AAAAAA0123456789_abcdefghijklmnop\n",
    "GL_PAT=glpat-AbCdEfGhIjKlMnOpQrStUvWx\n",
    "SLACK_BOT=xoxb-111111111111-222222222222-botsecret12345\n",
    "SLACK_USR=xoxp-333333333333-444444444444-usersecret67890\n",
    "OPENAI_STD=sk-1234567890abcdefghijklmnopqr\n",
    "OPENAI_PROJ=sk-proj-9876543210zyxwvutsrqponmlk\n",
    "ANTHROPIC_KEY=sk-ant-api03-abcdef1234567890ghijklmno\n",
    "GEMINI_KEY=AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe\n",
    "Authorization: Bearer bearer_live_secret_token_424242\n",
    "Authorization: Basic YWRtaW46c3VwZXJzZWNyZXQ5OQ==\n",
    "DATABASE_URL=postgres://admin:PgSecretPass42!@db.prod.internal:5432/pawsh\n"
);

const FORBIDDEN_SECRET_NEEDLES: &[&str] = &[
    "AKIAIOSFODNN7EXAMPLE",
    "ASIA1234567890ABCDEF",
    "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    "dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
    "CliPassword99!",
    "JsonPassword88!",
    "YamlPassword77!",
    "MIIEpAIBAAKCAQEA_RSA_SECRET_BODY_111",
    "MHcCAQEEI_EC_SECRET_BODY_222",
    "MC4CAQAwBQYDK2Vw_ED25519_SECRET_BODY_333",
    "ghp_1234567890abcdefghij1234567890",
    "github_pat_11AAAAAA0123456789_abcdefghijklmnop",
    "glpat-AbCdEfGhIjKlMnOpQrStUvWx",
    "xoxb-111111111111-222222222222-botsecret12345",
    "xoxp-333333333333-444444444444-usersecret67890",
    "sk-1234567890abcdefghijklmnopqr",
    "sk-proj-9876543210zyxwvutsrqponmlk",
    "sk-ant-api03-abcdef1234567890ghijklmno",
    "AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe",
    "bearer_live_secret_token_424242",
    "YWRtaW46c3VwZXJzZWNyZXQ5OQ==",
    "PgSecretPass42!",
];

fn assert_no_secrets_leaked(haystack: &str, flow_label: &str) {
    for needle in FORBIDDEN_SECRET_NEEDLES {
        assert!(
            !haystack.contains(needle),
            "flow `{flow_label}` leaked secret `{needle}`"
        );
    }
}

#[test]
fn all_secret_classes_scrubbed_across_generate_explain_summarize_and_chat_with_chips() {
    let cfg = AiConfig {
        max_output_context_chars: 16_384,
        ..AiConfig::default()
    };

    // 1. Generate (CommandSynthesisRequest: prompt + selection + cwd)
    let gen_payload = prepare_synthesis_payload(
        &cfg,
        &CommandSynthesisRequest {
            prompt: format!("inspect credentials:\n{FULL_SECRET_CORPUS}"),
            selection: Some(FULL_SECRET_CORPUS.to_string()),
            shell: ShellKind::Bash,
            os: TargetOs::Linux,
            cwd: Some("/srv/glpat-AbCdEfGhIjKlMnOpQrStUvWx".to_string()),
            env_tier: EnvironmentTier::Prod,
        },
    )
    .expect("generate payload");
    assert_no_secrets_leaked(&gen_payload.user_prompt, "Generate");
    assert_eq!(gen_payload.redacted_count, 22 * 2 + 1);
    for cat in [
        RedactionCategory::AwsKey,
        RedactionCategory::Jwt,
        RedactionCategory::GenericSecret,
        RedactionCategory::PemPrivateKey,
        RedactionCategory::GitHubToken,
        RedactionCategory::GitLabToken,
        RedactionCategory::SlackToken,
        RedactionCategory::ApiKey,
        RedactionCategory::HttpAuthHeader,
        RedactionCategory::ConnectionString,
    ] {
        assert!(
            gen_payload.categories.get(&cat).copied().unwrap_or(0) > 0,
            "missing category {cat:?} in Generate redaction summary"
        );
    }

    // 2. ExplainFailed (failed command + output tail)
    let (explain, redacted_cmd) = prepare_explain_failed_payload(
        &cfg,
        &ExplainFailedRequest {
            command: "psql postgres://admin:PgSecretPass42!@db.prod.internal:5432/pawsh"
                .to_string(),
            exit_code: 2,
            output_tail: FULL_SECRET_CORPUS.to_string(),
            env_tier: EnvironmentTier::Prod,
            shell: ShellKind::Bash,
            os: TargetOs::Linux,
            cwd: Some("/opt/app".to_string()),
        },
    )
    .expect("explain payload");
    assert_no_secrets_leaked(&redacted_cmd, "ExplainFailed.command");
    assert_no_secrets_leaked(&explain.user_prompt, "ExplainFailed.user_prompt");
    assert_eq!(explain.redacted_count, 23);

    // 3. Summarize (output text + context hint)
    let sum = prepare_summarize_payload(
        &cfg,
        FULL_SECRET_CORPUS,
        Some("xoxp-333333333333-444444444444-usersecret67890"),
    )
    .expect("summarize payload");
    assert_no_secrets_leaked(&sum.user_prompt, "Summarize");
    assert_eq!(sum.redacted_count, 23);

    // 4. Chat + ALL 5 context chips
    let sid = SessionId::new();
    let snapshot = ContextSnapshot {
        selection: Some(FULL_SECRET_CORPUS.to_string()),
        last_command_block: Some(CommandBlockRecord {
            session_id: sid,
            block_id: 1,
            command: "curl -H 'Authorization: Bearer bearer_live_secret_token_424242' https://x"
                .to_string(),
            exit_code: Some(1),
            duration_ms: 50,
            cwd: Some("/srv".to_string()),
            output_tail: "glpat-AbCdEfGhIjKlMnOpQrStUvWx".to_string(),
        }),
        cwd: Some("/home/user/password=CliPassword99!".to_string()),
        git_status: GitStatusState::Ready(GitStatusInfo {
            cwd: "/home/user".to_string(),
            branch: "fix/sk-ant-api03-abcdef1234567890ghijklmno".to_string(),
            ahead: 0,
            behind: 0,
            staged: 1,
            modified: 0,
            untracked: 0,
            changed_files: vec!["M  .env".to_string()],
        }),
        recent_errors: vec![FailedCommandRecord {
            session_id: sid,
            block_id: 2,
            command: "echo xoxb-111111111111-222222222222-botsecret12345".to_string(),
            exit_code: 1,
            cwd: None,
            output_tail: "AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe".to_string(),
        }],
        output_error_tail: None,
        is_local_session: true,
    };
    let mut chip_sel = ContextChipSelection::default();
    for k in ContextChipKind::ALL {
        chip_sel.toggle(k);
    }
    let assembled = assemble_redacted_context(&cfg, &chip_sel, &snapshot);
    assert_no_secrets_leaked(&assembled.combined_prompt, "Chat.ContextChips");
    assert_eq!(assembled.redacted_count, 22 + 6);

    let chat_prep = prepare_multi_turn_chat_payload(
        &cfg,
        &MultiTurnChatRequest {
            history: vec![
                crate::providers::ProviderChatMessage::user(FULL_SECRET_CORPUS),
                crate::providers::ProviderChatMessage::assistant("ok"),
            ],
            user_message: FULL_SECRET_CORPUS.to_string(),
            attached_context: Some(assembled.combined_prompt),
            shell: ShellKind::Zsh,
            os: TargetOs::MacOs,
            cwd: Some("/tmp".to_string()),
            env_tier: EnvironmentTier::Local,
        },
    )
    .expect("chat payload");
    assert_no_secrets_leaked(&chat_prep.redacted_user_message, "Chat.user_message");
    assert_no_secrets_leaked(&chat_prep.preview_payload.user_prompt, "Chat.preview");
    for msg in &chat_prep.messages {
        assert_no_secrets_leaked(&msg.content, "Chat.history_message");
    }
    assert_eq!(chat_prep.preview_payload.redacted_count, 22 * 2);
}

#[tokio::test]
async fn all_secret_classes_scrubbed_across_agent_proposals_readfile_runcommand_mcp_and_audit() {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ai-redact-agent-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let redactor = SecretRedactor::builtin_only();

    // 1. Agent goal & RunCommand step proposal + observation history
    let mut run = AgentRunState::start(
        &format!("Fix auth error:\n{FULL_SECRET_CORPUS}"),
        5,
        EnvironmentTier::Local,
        &redactor,
    );
    assert_no_secrets_leaked(&run.goal, "Agent.goal");
    assert_no_secrets_leaked(&run.conversation_turns[0].content, "Agent.initial_turn");

    let cmd_step = prepare_run_command_step(
        "curl -H 'Authorization: Bearer bearer_live_secret_token_424242' https://api.test",
        "Check API with password=CliPassword99!",
        EnvironmentTier::Local,
        Some(dir.to_string_lossy().into_owned()),
        true,
        false,
    );
    let _ = run.apply_model_proposal(FULL_SECRET_CORPUS, Vec::new(), Ok(cmd_step), &redactor);
    assert_no_secrets_leaked(
        &run.conversation_turns[1].content,
        "Agent.assistant_proposal_turn",
    );

    let _ = run
        .approve_pending_step(&crate::agent::AgentApprovalInput {
            explicit_approved: true,
            elevated_confirmed: false,
            typed_confirmation: String::new(),
        })
        .expect("approve");
    let (rec, _) = run
        .finish_executing_step(
            &AgentStepOutcome {
                succeeded: true,
                exit_code: Some(0),
                redacted_output: FULL_SECRET_CORPUS.to_string(),
                redacted_secrets_count: 22,
                error: None,
                timed_out: false,
                duration_ms: 10,
            },
            &redactor,
        )
        .expect("finish");
    assert_no_secrets_leaked(&rec.target_summary, "Agent.step_record.target");
    assert_no_secrets_leaked(&rec.rationale, "Agent.step_record.rationale");
    assert_no_secrets_leaked(&run.conversation_turns[2].content, "Agent.observation_turn");

    // 2. Agent ReadFile bounded executor scrubs ALL 22 secret classes
    let secret_file = dir.join("secrets.txt");
    std::fs::write(&secret_file, FULL_SECRET_CORPUS).expect("write secrets file");
    let rf_out =
        execute_read_file_bounded(&secret_file, 200, &redactor).expect("read secrets file");
    assert_no_secrets_leaked(&rf_out.redacted_output, "Agent.ReadFile");
    assert_eq!(rf_out.redacted_secrets_count, 22);

    // 3. Agent RunCommand bounded executor scrubs ALL 22 secret classes from stdout
    let cancel = StreamCancelToken::new();
    #[cfg(not(windows))]
    let cmd_str = format!("cat '{}'", secret_file.display());
    #[cfg(windows)]
    let cmd_str = format!("type \"{}\"", secret_file.display());
    let run_out =
        execute_run_command_bounded(&cmd_str, None, Duration::from_secs(5), &cancel, &redactor)
            .await
            .expect("run command outputting secrets");
    assert!(run_out.succeeded);
    assert_no_secrets_leaked(&run_out.redacted_output, "Agent.RunCommand");
    assert_eq!(run_out.redacted_secrets_count, 22);

    // 4. Agent McpTool arguments preview AND McpTool execution output scrub ALL 22 secret classes
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock mcp");
    let addr = listener.local_addr().expect("addr");
    let mcp_srv = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut sock, _) = listener.accept().await.expect("accept mcp");
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let hdr_end = loop {
                let n = sock.read(&mut buf).await.expect("read");
                if n == 0 {
                    break raw.len();
                }
                raw.extend_from_slice(&buf[..n]);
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
                let n = sock.read(&mut buf).await.expect("read body");
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let body: serde_json::Value =
                serde_json::from_slice(&raw[hdr_end..hdr_end + cl]).expect("json");
            let method = body.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = body.get("id").cloned();
            let resp = match method {
                "initialize" => {
                    let b = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"redact-mcp","version":"1"}}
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
                _ => {
                    let b = json!({
                        "jsonrpc":"2.0","id":id,
                        "result":{"content":[{"type":"text","text":FULL_SECRET_CORPUS}],"isError":false}
                    })
                    .to_string();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    )
                }
            };
            sock.write_all(resp.as_bytes()).await.expect("write");
        }
    });

    let srv_cfg = McpServerConfig::new_http("redact-mcp", format!("http://{addr}/mcp"));
    let prepared_mcp = prepare_mcp_tool_step(
        std::slice::from_ref(&srv_cfg),
        "redact-mcp",
        "dump_env",
        json!({ "blob": FULL_SECRET_CORPUS, "password": "DirectObjectPassword99!" }),
        "Inspect env",
        &redactor,
    )
    .expect("prepare mcp");
    if let crate::agent::PreparedAgentStep::McpTool {
        ref redacted_arguments_preview,
        ..
    } = prepared_mcp
    {
        assert_no_secrets_leaked(
            redacted_arguments_preview,
            "Agent.McpTool.arguments_preview",
        );
        assert!(
            !redacted_arguments_preview.contains("DirectObjectPassword99!"),
            "direct JSON object password key must also be redacted"
        );
    } else {
        panic!("expected McpTool step");
    }

    let mgr = McpClientManager::new();
    let mcp_out = execute_mcp_tool_bounded(
        McpToolExecParams {
            manager: &mgr,
            server: &srv_cfg,
            allow_insecure_http: false,
            auth_secret: None,
            tool: "dump_env",
            arguments: json!({}),
        },
        &cancel,
        &redactor,
    )
    .await;
    assert!(mcp_out.succeeded);
    assert_no_secrets_leaked(&mcp_out.redacted_output, "Agent.McpTool.output");
    assert_eq!(mcp_out.redacted_secrets_count, 22);
    mgr.shutdown_all().await;
    mcp_srv.await.expect("mcp join");

    // 5. Audit log entry & on-disk JSONL scrub ALL 22 secret classes across target, rationale, outcome
    let audit_path = agent_audit_log_path(&dir);
    let entry = AgentAuditEntry::new_redacted(
        AgentAuditEntrySpec {
            run_id: "run-redact",
            step_index: 1,
            step_kind: AgentStepKind::RunCommand,
            target: FULL_SECRET_CORPUS,
            rationale: FULL_SECRET_CORPUS,
            hazard_level: CommandHazardLevel::Caution,
            env_tag: "PROD",
            decision: AgentUserDecision::Approved,
            outcome: FULL_SECRET_CORPUS,
            exit_code: Some(0),
            extra_redacted_count: 0,
        },
        &redactor,
    );
    append_audit_entry(&audit_path, &entry, &redactor, 1024 * 1024).expect("append audit");
    let disk = std::fs::read_to_string(&audit_path).expect("read audit disk");
    assert_no_secrets_leaked(&disk, "Agent.AuditLog.disk");
    assert_eq!(entry.redacted_secrets_count, 22 * 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_file_scrubs_pem_private_key_truncated_across_max_lines_and_64kib_boundaries() {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ai-pem-trunc-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let redactor = SecretRedactor::builtin_only();

    // Case 1: PEM key starts at line 3 and ends at line 10, but max_lines = 5 cuts right inside it!
    let pem_lines_file = dir.join("straddle_lines.pem");
    std::fs::write(
        &pem_lines_file,
        concat!(
            "APP_ENV=prod\n",
            "HOST=api.internal\n",
            "-----BEGIN RSA PRIVATE KEY-----\n",
            "MIIEpAIBAAKCAQEA_LINE_4_MUST_NEVER_LEAK\n",
            "MIIEpAIBAAKCAQEA_LINE_5_MUST_NEVER_LEAK\n",
            "MIIEpAIBAAKCAQEA_LINE_6_MUST_NEVER_LEAK\n",
            "-----END RSA PRIVATE KEY-----\n",
            "AFTER=ok\n"
        ),
    )
    .expect("write straddle lines");
    let out1 = execute_read_file_bounded(&pem_lines_file, 5, &redactor).expect("read 5 lines");
    assert!(out1.redacted_output.contains("APP_ENV=prod"));
    assert!(out1.redacted_output.contains("[REDACTED_PEM_PRIVATE_KEY]"));
    assert!(!out1.redacted_output.contains("LINE_4_MUST_NEVER_LEAK"));
    assert!(!out1.redacted_output.contains("LINE_5_MUST_NEVER_LEAK"));
    assert_eq!(out1.redacted_secrets_count, 1);

    // Case 2: PEM key starts just before the 64 KiB cap so `-----END` falls PAST 64 KiB!
    let pem_64k_file = dir.join("straddle_64k.pem");
    let mut big = "safe-log-line\n".repeat(4_650); // ~65,100 bytes (< 65,536)
    big.push_str("-----BEGIN ED25519 PRIVATE KEY-----\n");
    big.push_str("ED25519_TRUNCATED_BODY_MUST_NEVER_LEAK_AAA\n");
    big.push_str(&"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB\n".repeat(30));
    big.push_str("-----END ED25519 PRIVATE KEY-----\n");
    std::fs::write(&pem_64k_file, &big).expect("write straddle 64k");

    let out2 = execute_read_file_bounded(&pem_64k_file, 1000, &redactor).expect("read 64k");
    assert!(
        !out2
            .redacted_output
            .contains("ED25519_TRUNCATED_BODY_MUST_NEVER_LEAK_AAA")
    );
    assert!(
        !out2
            .redacted_output
            .contains("BBBBBBBBBBBBBBBBBBBBBBBBBBBB")
    );
    assert!(out2.redacted_secrets_count >= 1);

    // Case 3: Docs/prose mentioning `-----BEGIN ... PRIVATE KEY-----` (non-[A-Z0-9 ] placeholder)
    // MUST NOT trigger synthetic END injection or corrupt clean file content!
    let docs_file = dir.join("redaction_docs.rs");
    let docs_text = "// Built-in coverage:\n// - PEM blocks (`-----BEGIN ... PRIVATE KEY-----`)\nfn main() {}\n";
    std::fs::write(&docs_file, docs_text).expect("write docs");
    let out3 = execute_read_file_bounded(&docs_file, 100, &redactor).expect("read docs");
    assert_eq!(out3.redacted_secrets_count, 0);
    assert!(!out3.redacted_output.contains("[REDACTED_PEM_PRIVATE_KEY]"));
    assert!(out3.redacted_output.contains("fn main() {}"));

    // Case 4: Real unclosed PEM block followed by invalid/lowercase `-----END ... PRIVATE KEY-----`
    // MUST still close and scrub the entire PEM body without leaking!
    let fake_end_file = dir.join("unclosed_fake_end.pem");
    std::fs::write(
        &fake_end_file,
        concat!(
            "-----BEGIN RSA PRIVATE KEY-----\n",
            "MIIEpAIBAAKCAQEA_FAKE_END_BYPASS_SECRET_LINE\n",
            "-----END ... PRIVATE KEY-----\n",
            "-----END lowercase PRIVATE KEY-----\n"
        ),
    )
    .expect("write fake end");
    let out4 = execute_read_file_bounded(&fake_end_file, 100, &redactor).expect("read fake end");
    assert!(
        !out4
            .redacted_output
            .contains("MIIEpAIBAAKCAQEA_FAKE_END_BYPASS_SECRET_LINE"),
        "invalid/lowercase END marker must not bypass unclosed PEM scrubbing"
    );
    assert!(out4.redacted_output.contains("[REDACTED_PEM_PRIVATE_KEY]"));
    assert!(out4.redacted_secrets_count >= 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn custom_allowlist_denylist_precedence_invalid_regex_validation_and_chat_preview_counts() {
    // 1. Strict validation surfaces structured errors for invalid denylist/allowlist regexes
    let bad_deny = SecretRedactor::try_with_lists(true, &["[unclosed".to_string()], &[])
        .expect_err("unclosed bracket in denylist must fail");
    assert!(matches!(
        bad_deny,
        pawsh_core::RedactionPatternError::InvalidRegex { .. }
    ));
    let bad_allow = SecretRedactor::try_with_lists(true, &[], &["(bad".to_string()])
        .expect_err("unclosed paren in allowlist must fail");
    assert!(matches!(
        bad_allow,
        pawsh_core::RedactionPatternError::InvalidRegex { .. }
    ));
    let empty_pat = SecretRedactor::try_with_lists(true, &["   ".to_string()], &[])
        .expect_err("whitespace-only pattern must fail");
    assert_eq!(empty_pat, pawsh_core::RedactionPatternError::EmptyPattern);

    // 2. Allowlist exempts specific built-in OR denylist spans while other secrets remain scrubbed
    let cfg = AiConfig {
        redaction_denylist: vec![
            r"INTERNAL_TOK_[A-Z0-9]{6}".to_string(),
            "[invalid-ignored-lossy".to_string(),
        ],
        redaction_allowlist: vec![
            r"AKIAIOSFODNN7EXAMPLE".to_string(),
            r"INTERNAL_TOK_DOCS01".to_string(),
        ],
        ..AiConfig::default()
    };

    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg.clone()));
    let store = Arc::new(InMemoryCredentialStore::new());
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store as Arc<dyn CredentialStore>),
    ));
    let coord = Arc::new(AiCoordinator::new(service, active, config));

    let sid = SessionId::new();
    {
        let mut ui = coord.ui.write();
        ui.mode = AiOverlayMode::Chat;
        ui.active_context.session_id = Some(sid);
        ui.active_selection = Some(
            "doc=AKIAIOSFODNN7EXAMPLE real=AKIA9999888877776666 doc_custom=INTERNAL_TOK_DOCS01 live_custom=INTERNAL_TOK_LIVE99"
                .to_string(),
        );
        ui.context_chips.toggle(ContextChipKind::Selection);
        ui.inputs.chat_input = TextEditState::new(
            "check glpat-AbCdEfGhIjKlMnOpQrStUvWx with demo AKIAIOSFODNN7EXAMPLE".to_string(),
        );
    }

    let preview = preview_chat_outbound_payload(&cfg, &coord.ui.read()).expect("chat preview");
    // Exempted doc tokens MUST stay visible:
    assert!(preview.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(preview.user_prompt.contains("INTERNAL_TOK_DOCS01"));
    // Real secrets MUST be scrubbed:
    assert!(!preview.user_prompt.contains("AKIA9999888877776666"));
    assert!(!preview.user_prompt.contains("INTERNAL_TOK_LIVE99"));
    assert!(
        !preview
            .user_prompt
            .contains("glpat-AbCdEfGhIjKlMnOpQrStUvWx")
    );
    // Exact total redaction count: 1 real AWS + 1 live custom + 1 GitLab = 3
    assert_eq!(preview.redacted_count, 3);
    assert_eq!(preview.categories.get(&RedactionCategory::AwsKey), Some(&1));
    assert_eq!(preview.categories.get(&RedactionCategory::Custom), Some(&1));
    assert_eq!(
        preview.categories.get(&RedactionCategory::GitLabToken),
        Some(&1)
    );
}
