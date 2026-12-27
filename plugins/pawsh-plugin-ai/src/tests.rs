//! Integration and lifecycle unit tests for `pawsh.ai` (domain plugin, drawer lifecycle,
//! streaming coordinator cancellation, and hot-disable cleanup).

use super::*;
use pawsh_core::{Locale, PaneId, SessionId, TabId};
use pawsh_plugin_api::{PluginHost, PluginsConfig, TerminalLineEvent};
use pawsh_ssh::credentials::InMemoryCredentialStore;
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn ai_plugin_is_disabled_by_default_with_zero_overhead_and_cleanly_activates_on_opt_in() {
    let store = Arc::new(InMemoryCredentialStore::new());
    let (domain, ui) =
        create_plugin_with_credentials(Arc::clone(&store) as Arc<dyn CredentialStore>);
    assert_eq!(ui.subscribed_events(), HookFlags::empty());
    assert_eq!(ui.settings_tabs()[0].label, i18n::AiKey::TabLabel.key());

    assert!(
        !domain.manifest().enabled_by_default,
        "pawsh.ai MUST be disabled by default"
    );

    let mut host = PluginHost::new();
    let id = host.register(domain).expect("register ai plugin");
    assert_eq!(id.as_str(), PLUGIN_ID);

    // Default config MUST NOT activate pawsh.ai -> zero commands, hooks, services, observers!
    let default_cfg = PluginsConfig::default();
    host.activate_configured(&default_cfg, &PathBuf::from("/tmp"));
    assert!(!host.is_active(&id));
    assert_eq!(host.commands().all().len(), 0);
    assert!(host.hook_mask().is_empty());
    assert!(host.output_observers().is_empty());
    assert!(!host.services().contains::<AiAssistantService>());

    // Explicit user opt-in activates commands, service, observer, and bilingual i18n
    let mut opt_in = PluginsConfig::default();
    opt_in.set_enabled(PLUGIN_ID, true);
    host.activate_configured(&opt_in, &PathBuf::from("/tmp"));
    assert!(host.is_active(&id));
    assert!(host.services().contains::<AiAssistantService>());
    assert_eq!(host.output_observers().len(), 1);
    assert_eq!(
        host.output_observers().interest(),
        pawsh_plugin_api::ObserverInterest::LINE
    );
    assert!(!host.output_observers().interest().wants_any_raw());
    assert!(host.wants_line_output());
    assert!(!host.hook_mask().is_active(HookFlags::ON_LINE_OUTPUT));
    assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_FINISHED));

    for cmd in [
        CMD_GENERATE_COMMAND,
        CMD_EXPLAIN_FAILED_COMMAND,
        CMD_SUMMARIZE_OUTPUT,
        CMD_OPEN_SETTINGS,
    ] {
        assert!(
            host.commands().get(&CommandId::from(cmd)).is_some(),
            "missing command {cmd}"
        );
    }

    // Bilingual i18n check
    assert_eq!(host.i18n().t("ai.tab.label"), "AI Assistant");
    host.i18n().set_locale(Locale::ZhCn);
    assert_eq!(host.i18n().t("ai.tab.label"), "AI 助手");

    // OSC 133 failed command event dispatch works seamlessly
    let sid = SessionId::new();
    host.dispatch_line_output(&TerminalLineEvent::new_bounded(
        sid,
        None,
        1,
        "error: permission denied",
        None,
        1000,
    ));
    let emitted = host.dispatch_host_event(&HostEvent::CommandFinished {
        window_id: 1,
        tab_id: TabId::new(),
        pane_id: PaneId::new(),
        session_id: sid,
        block_id: 7,
        command: "systemctl restart nginx".to_string(),
        exit_code: Some(1),
        duration_ms: 120,
        cwd: Some("/etc/nginx".to_string()),
        session_title: "prod-web".to_string(),
        window_focused: true,
        pane_focused: true,
    });
    assert!(
        emitted
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );

    // Deactivation purges 100% of hooks, observers, commands, and services
    host.deactivate_plugin(&id).expect("deactivate ai");
    assert!(!host.is_active(&id));
    assert!(!host.services().contains::<AiAssistantService>());
    assert!(host.output_observers().is_empty());
    assert_eq!(
        host.output_observers().interest(),
        pawsh_plugin_api::ObserverInterest::EMPTY
    );
    assert!(!host.wants_line_output());
    assert!(host.hook_mask().is_empty());
}

#[tokio::test]
async fn loopback_service_calls_synthesize_explain_and_summarize_without_auto_executing() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let server = tokio::spawn(async move {
        for reply_json in [
            r#"{"message":{"role":"assistant","content":"{\"command\":\"find . -name '*.log' -mtime -1\",\"explanation\":\"Find recent logs\",\"warnings\":[]}"}}"#,
            r#"{"message":{"role":"assistant","content":"{\"diagnosis\":\"Missing write permissions on /etc/nginx\",\"fix_command\":\"sudo nginx -t && sudo systemctl reload nginx\",\"explanation\":\"Test config then reload\",\"warnings\":[\"Uses sudo\"]}"}}"#,
            r#"{"message":{"role":"assistant","content":"{\"summary\":\"Deployment healthy with 1 warning\",\"root_causes\":[\"Deprecated flag\"],\"key_metrics\":[\"Latency 12ms\"],\"next_steps\":[\"Update CLI flag\"]}"}}"#,
        ] {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply_json.len(),
                reply_json
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::Ollama,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::Ollama).base_url = format!("http://{addr}");

    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = AiCredentialVault::with_store(mem as Arc<dyn CredentialStore>);
    let svc = AiAssistantService::standalone(cfg, vault);

    // 1. NL-to-shell synthesis
    let proposal = svc
        .synthesize_command(CommandSynthesisRequest {
            prompt: "find log files modified in last day".to_string(),
            selection: None,
            shell: ShellKind::Bash,
            os: TargetOs::Linux,
            cwd: Some("/var/log".to_string()),
            env_tier: EnvironmentTier::Prod,
        })
        .await
        .expect("synthesize");
    assert_eq!(proposal.command, "find . -name '*.log' -mtime -1");
    assert!(!proposal.auto_execute());
    assert_eq!(
        proposal.warning_banner(),
        ElevatedWarningBanner::ProductionRed
    );

    // 2. Explain & Fix failed OSC 133 command
    let diag = svc
        .explain_failed_command(
            "nginx -s reload",
            1,
            "nginx: [alert] open() failed (13: Permission denied)",
            EnvironmentTier::Prod,
        )
        .await
        .expect("explain");
    assert!(diag.diagnosis.contains("Missing write permissions"));
    let fix = diag.suggested_fix.expect("fix command");
    assert!(!fix.auto_execute());
    assert_eq!(fix.env_tier, EnvironmentTier::Prod);

    // 3. Summarize output
    let sum = svc
        .summarize_output("WARN: deprecated flag\nINFO: latency=12ms", Some("deploy"))
        .await
        .expect("summarize");
    assert_eq!(sum.summary, "Deployment healthy with 1 warning");
    assert_eq!(sum.root_causes, vec!["Deprecated flag"]);
    assert_eq!(sum.key_metrics, vec!["Latency 12ms"]);
    assert_eq!(sum.next_steps, vec!["Update CLI flag"]);

    server.await.expect("server join");
}

#[test]
fn drawer_lifecycle_insert_focus_handoff_and_missing_session_guard() {
    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));
    let mut domain_plugin = AiPlugin {
        coordinator: Arc::clone(&coordinator),
        service: Arc::clone(&coordinator.service),
    };

    // 1. Opening drawer from Settings closes Preferences & overlays and focuses Prompt.
    let open_actions =
        ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand));
    assert!(
        open_actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseSettings))
    );
    assert!(
        open_actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay))
    );
    {
        let ui = coordinator.ui.read();
        assert!(ui.drawer_open);
        assert_eq!(ui.inputs.focused, Some(AiInputFocus::Prompt));
    }

    // 2. Seed a proposal WITHOUT an active session_id -> Insert MUST fail cleanly (no false success!).
    coordinator.ui.write().proposal = Some(AiCommandProposal::new(
        "Get-Process",
        "List running processes",
        Vec::new(),
        EnvironmentTier::Local,
    ));
    let no_session_actions = coordinator.execute_user_intent(UserCommandIntent::InsertIntoPrompt {
        elevated_confirmed: false,
    });
    assert!(
        !no_session_actions
            .iter()
            .any(|a| matches!(a, HostAction::SendSessionInput { .. })),
        "must not emit SendSessionInput without active session"
    );
    assert!(matches!(
        coordinator.ui.read().feedback,
        Some(AiFeedback::Error(_))
    ));

    // 3. With active session + pane, Insert emits SendSessionInput (no CR/LF) + FocusPane + unfocuses AI input!
    let sid = SessionId::new();
    let pid = PaneId::new();
    {
        let mut ui = coordinator.ui.write();
        ui.active_context.session_id = Some(sid);
        ui.active_context.pane_id = Some(pid);
        ui.inputs.focused = Some(AiInputFocus::Prompt);
    }
    let insert_actions = coordinator.execute_user_intent(UserCommandIntent::InsertIntoPrompt {
        elevated_confirmed: false,
    });
    assert!(insert_actions.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { session_id, bytes }
            if *session_id == sid && bytes == b"Get-Process"
    )));
    assert!(
        insert_actions
            .iter()
            .any(|a| matches!(a, HostAction::FocusPane(p) if *p == pid)),
        "Insert must return focus to the active terminal pane"
    );
    assert_eq!(coordinator.ui.read().inputs.focused, None);
    assert!(matches!(
        coordinator.ui.read().feedback,
        Some(AiFeedback::Success(_))
    ));

    // 4. Confirmed Run emits trailing \r + FocusPane.
    let run_actions =
        coordinator.execute_user_intent(UserCommandIntent::RunWithExplicitConfirmation {
            confirmed: true,
            elevated_confirmed: false,
        });
    assert!(run_actions.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { session_id, bytes }
            if *session_id == sid && bytes == b"Get-Process\r"
    )));
    assert!(
        run_actions
            .iter()
            .any(|a| matches!(a, HostAction::FocusPane(p) if *p == pid))
    );

    // 5. Clicking back into terminal pane (ActivePaneChanged) blurs AI drawer prompt focus.
    coordinator.ui.write().inputs.focused = Some(AiInputFocus::Prompt);
    let pane_actions = domain_plugin.on_host_event(&HostEvent::ActivePaneChanged(pid));
    assert!(
        pane_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert_eq!(coordinator.ui.read().inputs.focused, None);

    // 6. UseExamplePrompt populates the prompt cleanly even before API key is configured.
    let _ = ui_plugin.process_message(AiMessage::UseExamplePrompt(
        "Find process on port 8080".to_string(),
    ));
    assert_eq!(
        coordinator.ui.read().inputs.prompt.text(),
        "Find process on port 8080"
    );
    assert_eq!(
        coordinator.ui.read().inputs.focused,
        Some(AiInputFocus::Prompt)
    );
}

#[tokio::test]
async fn coordinator_streams_incrementally_stops_cleanly_preserving_partial_and_aborts_on_deactivate()
 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let _server = tokio::spawn(async move {
        // Accept 3 sequential stalled streaming connections (Stop, CloseDrawer, Hot-Disable).
        for _ in 0..3 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                    .await;
                let _ = sock
                    .write_all(
                        b"data: {\"choices\":[{\"delta\":{\"content\":\"<think>analyzing</think>partial cmd\"}}]}\n\n",
                    )
                    .await;
                let _ = sock.flush().await;
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    *coordinator.runtime.write() = Some(tokio::runtime::Handle::current());
    let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));
    let mut domain_plugin = AiPlugin {
        coordinator: Arc::clone(&coordinator),
        service: Arc::clone(&coordinator.service),
    };

    // 1. Start streaming Generate request
    coordinator
        .ui
        .write()
        .inputs
        .prompt
        .set_text("list files".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    assert!(coordinator.has_active_stream_handle());

    // Wait for first incremental chunk to arrive into AiUiState
    for _ in 0..60 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    {
        let ui = coordinator.ui.read();
        assert!(ui.busy);
        assert_eq!(ui.stream.phase, AiStreamPhase::Streaming);
        assert_eq!(ui.stream.visible_text, "partial cmd");
        assert_eq!(ui.stream.reasoning_text, "analyzing");
        assert!(
            !ui.stream.reasoning_expanded,
            "reasoning collapsed by default"
        );
    }

    // Toggle reasoning disclosure open and back
    let _ = ui_plugin.process_message(AiMessage::ToggleReasoningExpanded);
    assert!(coordinator.ui.read().stream.reasoning_expanded);

    // 2. Press Stop -> immediately drops handle, stops busy, preserves partial text & reasoning!
    let _ = ui_plugin.process_message(AiMessage::StopStreaming);
    assert!(!coordinator.has_active_stream_handle());
    {
        let ui = coordinator.ui.read();
        assert!(!ui.busy);
        assert_eq!(ui.stream.phase, AiStreamPhase::Stopped);
        assert_eq!(ui.stream.visible_text, "partial cmd");
        assert_eq!(ui.stream.reasoning_text, "analyzing");
    }

    // 3. Start second stream, then close drawer -> cancels stream while preserving partial state!
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    assert!(coordinator.has_active_stream_handle());
    for _ in 0..60 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::CloseDrawer);
    assert!(!coordinator.has_active_stream_handle());
    assert_eq!(coordinator.ui.read().stream.phase, AiStreamPhase::Stopped);
    assert_eq!(coordinator.ui.read().stream.visible_text, "partial cmd");

    // 4. Start third stream and hot-deactivate plugin -> immediately aborts handle & purges state!
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    assert!(coordinator.has_active_stream_handle());
    let mut deactivate_ctx = PluginDeactivateContext {
        plugin_id: PluginId::from(PLUGIN_ID),
    };
    domain_plugin
        .deactivate(&mut deactivate_ctx)
        .expect("deactivate mid-stream");
    assert!(!coordinator.has_active_stream_handle());
    {
        let ui = coordinator.ui.read();
        assert!(!ui.busy);
        assert_eq!(ui.stream.phase, AiStreamPhase::Idle);
        assert_eq!(ui.stream.visible_text, "");
        assert_eq!(ui.stream.reasoning_text, "");
    }
}

fn make_coordinator() -> Arc<AiCoordinator> {
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let store = Arc::new(InMemoryCredentialStore::new());
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store as Arc<dyn CredentialStore>),
    ));
    Arc::new(AiCoordinator::new(service, active, config))
}

#[test]
fn outbound_preview_redacts_live_across_all_three_modes_and_respects_lists() {
    use pawsh_core::RedactionCategory;
    use pawsh_ui::TextEditState;

    let coord = make_coordinator();
    let sid = SessionId::new();

    {
        let mut ui = coord.ui.write();
        ui.active_context.session_id = Some(sid);
        ui.mode = AiOverlayMode::GenerateCommand;
        ui.inputs.prompt = TextEditState::new(
            "connect with password=TopSecret123 and AKIAIOSFODNN7EXAMPLE".to_string(),
        );
    }

    let cfg = coord.config.read().clone();
    let gen_preview = coord
        .ui
        .read()
        .preview_outbound_payload(&cfg)
        .expect("generate preview");
    assert_eq!(gen_preview.redacted_count, 2);
    assert!(!gen_preview.user_prompt.contains("TopSecret123"));
    assert!(!gen_preview.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));

    {
        let mut ui = coord.ui.write();
        ui.mode = AiOverlayMode::ExplainFailed;
        ui.failed_commands.insert(
            sid,
            FailedCommandRecord {
                session_id: sid,
                block_id: 1,
                command: "curl -H 'Authorization: Bearer tok_live_987654' https://api.test"
                    .to_string(),
                exit_code: 22,
                cwd: Some("/srv/app".to_string()),
                output_tail: "postgres://u:DbPass99@db.local:5432/app".to_string(),
            },
        );
    }
    let explain_preview = coord
        .ui
        .read()
        .preview_outbound_payload(&cfg)
        .expect("explain preview");
    assert_eq!(explain_preview.redacted_count, 2);
    assert!(!explain_preview.user_prompt.contains("tok_live_987654"));
    assert!(!explain_preview.user_prompt.contains("DbPass99"));

    {
        let mut ui = coord.ui.write();
        ui.mode = AiOverlayMode::SummarizeOutput;
        ui.record_output_line(sid, "token=ghp_1234567890abcdefghij1234567890");
        ui.record_output_line(sid, "CORP_SECRET_424242");
    }
    let redacted_tail = coord.ui.read().recent_output_redacted(sid, &cfg);
    assert_eq!(redacted_tail.redacted_count, 1);
    assert!(!redacted_tail.text.contains("ghp_1234567890"));

    coord.ui.write().inputs.settings_denylist_pattern =
        TextEditState::new(r"CORP_SECRET_[0-9]+".to_string());
    let actions = coord.add_denylist_pattern();
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(coord.ui.read().inputs.denylist_error.is_none());

    let updated_cfg = coord.config.read().clone();
    let sum_preview = coord
        .ui
        .read()
        .preview_outbound_payload(&updated_cfg)
        .expect("summarize preview");
    assert_eq!(sum_preview.redacted_count, 2);
    assert!(!sum_preview.user_prompt.contains("CORP_SECRET_424242"));
    assert_eq!(
        sum_preview.categories.get(&RedactionCategory::Custom),
        Some(&1)
    );
}

#[test]
fn settings_redaction_pattern_validation_rejects_invalid_regex_without_panicking() {
    use pawsh_ui::TextEditState;

    let coord = make_coordinator();

    coord.ui.write().inputs.settings_denylist_pattern = TextEditState::new("[unclosed".to_string());
    let actions = coord.add_denylist_pattern();
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(coord.ui.read().inputs.denylist_error.is_some());
    assert_eq!(coord.config.read().redaction_denylist, Vec::<String>::new());

    coord.ui.write().inputs.settings_allowlist_pattern =
        TextEditState::new("(unclosed".to_string());
    let actions = coord.add_allowlist_pattern();
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(coord.ui.read().inputs.allowlist_error.is_some());
    assert_eq!(
        coord.config.read().redaction_allowlist,
        Vec::<String>::new()
    );

    coord.ui.write().inputs.settings_allowlist_pattern =
        TextEditState::new("AKIAIOSFODNN7EXAMPLE".to_string());
    let add_actions = coord.add_allowlist_pattern();
    assert!(
        add_actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(coord.ui.read().inputs.allowlist_error.is_none());
    assert_eq!(
        coord.config.read().redaction_allowlist,
        vec!["AKIAIOSFODNN7EXAMPLE"]
    );

    let rm_actions = coord.remove_allowlist_pattern(0);
    assert!(
        rm_actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(
        coord.config.read().redaction_allowlist,
        Vec::<String>::new()
    );
}

#[test]
fn overlay_snapshot_reports_redaction_count_and_bilingual_labels() {
    use crate::i18n::AiKey;
    use crate::overlay::AiOverlaySnapshot;
    use pawsh_core::I18nRegistry;
    use pawsh_ui::TextEditState;

    let coord = make_coordinator();
    {
        let mut ui = coord.ui.write();
        ui.mode = AiOverlayMode::GenerateCommand;
        ui.inputs.prompt = TextEditState::new(
            "run with AKIAIOSFODNN7EXAMPLE password=s3cr3t xoxb-111111111111-abcdefghij"
                .to_string(),
        );
        ui.preview_payload_open = true;
    }

    let cfg = coord.config.read().clone();
    let snap = AiOverlaySnapshot::capture(&cfg, &coord.ui.read());
    assert!(snap.preview_payload_open);
    let preview = snap.outbound_preview.expect("outbound preview populated");
    assert_eq!(preview.redacted_count, 3);
    assert!(!preview.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!preview.user_prompt.contains("s3cr3t"));
    assert!(!preview.user_prompt.contains("xoxb-111111111111"));

    let i18n = I18nRegistry::new();
    i18n.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
    assert_eq!(
        i18n.fmt(AiKey::redacted_count_many(preview.redacted_count)),
        "3 secrets redacted"
    );
    assert_eq!(
        i18n.msg(AiKey::PayloadPreviewTitle),
        "Preview what will be sent"
    );
    assert_eq!(i18n.msg(AiKey::ActionStop), "Stop");
    assert_eq!(i18n.msg(AiKey::ReasoningTitle), "Reasoning");
    assert_eq!(i18n.msg(AiKey::StatusStopped), "Stopped");
    i18n.set_locale(Locale::ZhCn);
    assert_eq!(
        i18n.fmt(AiKey::redacted_count_many(preview.redacted_count)),
        "已脱敏 3 处敏感信息"
    );
    assert_eq!(i18n.msg(AiKey::PayloadPreviewTitle), "预览即将发送的内容");
    assert_eq!(i18n.msg(AiKey::ActionStop), "停止");
    assert_eq!(i18n.msg(AiKey::ReasoningTitle), "思考过程");
    assert_eq!(i18n.msg(AiKey::StatusStopped), "已停止");
}

#[tokio::test]
async fn coalesced_stream_flush_wakes_result_notify_without_duplicate_immediate_redraw() {
    let coord = make_coordinator();
    let req_id = 42u64;
    {
        let mut ui = coord.ui.write();
        ui.active_request_id = req_id;
        ui.busy = true;
        ui.stream.reset_for_stream(AiOverlayMode::GenerateCommand);
    }

    let mut last_notify = None;

    // 1. First delta is immediately due: enqueues NotifyPluginUi and leaves pending_stream_flush false.
    coord.apply_stream_event(
        req_id,
        StreamEvent::Delta(StreamDelta::Text("ls".to_string())),
        &mut last_notify,
    );
    assert!(coord.has_pending_actions());
    assert!(!coord.has_pending_stream_flush());
    // Consume the step-1 wakeup just as wakeup_task does after draining pending_actions.
    tokio::time::timeout(Duration::from_millis(50), coord.result_notify.notified())
        .await
        .expect("step-1 immediate delta should wake result_notify");
    let drained = coord.drain_pending_actions();
    assert_eq!(drained.len(), 1);
    assert!(!coord.has_pending_actions());

    // 2. Second delta within 33ms (false -> true transition): MUST wake result_notify so
    //    wakeup_task arms the 33ms flush timer, WITHOUT enqueuing an immediate NotifyPluginUi.
    let waiter = coord.result_notify.notified();
    tokio::pin!(waiter);
    waiter.as_mut().enable();

    coord.apply_stream_event(
        req_id,
        StreamEvent::Delta(StreamDelta::Text(" -l".to_string())),
        &mut last_notify,
    );
    assert!(coord.has_pending_stream_flush());
    assert!(
        !coord.has_pending_actions(),
        "throttled delta must not enqueue immediate NotifyPluginUi redraw"
    );
    tokio::time::timeout(Duration::from_millis(50), waiter)
        .await
        .expect("false -> true pending_stream_flush transition must wake result_notify");

    // 3. Third delta still within 33ms (true -> true): keeps flag set without redundant wakeups.
    let waiter2 = coord.result_notify.notified();
    tokio::pin!(waiter2);
    waiter2.as_mut().enable();

    coord.apply_stream_event(
        req_id,
        StreamEvent::Delta(StreamDelta::Text("a".to_string())),
        &mut last_notify,
    );
    assert!(coord.has_pending_stream_flush());
    assert!(!coord.has_pending_actions());
    let timed_out = tokio::time::timeout(Duration::from_millis(20), waiter2).await;
    assert!(
        timed_out.is_err(),
        "true -> true transition should not fire redundant result_notify wakeups"
    );
    assert_eq!(coord.ui.read().stream.visible_text, "ls -la");
}

#[tokio::test]
async fn escape_stops_unfocused_drawer_stream_and_open_drawer_mode_switch_cancels_prior_stream() {
    use gpui_kit::size;
    use pawsh_core::{I18nRegistry, ThemeTone, WindowId};
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{
        ActiveSessionsDisplay, ChromeLayoutState, ResolvedTheme, TerminalSettings,
        WorkspaceRenderView,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");

    let _server = tokio::spawn(async move {
        for _ in 0..3 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                    .await;
                let _ = sock
                    .write_all(
                        b"data: {\"choices\":[{\"delta\":{\"content\":\"partial diagnosis\"}}]}\n\n",
                    )
                    .await;
                let _ = sock.flush().await;
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    *coordinator.runtime.write() = Some(tokio::runtime::Handle::current());
    let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));

    let theme = Arc::new(ResolvedTheme::core_default());
    let motion = MotionPolicy::instant();
    let i18n = I18nRegistry::new().snapshot();
    let term_cfg = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term_cfg,
        active_sessions_display: ActiveSessionsDisplay::default(),
        chrome_layout: ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1100.0), px(760.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: false,
        active_settings_tab: None,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };

    // 1. Open Explain & Fix drawer (inputs.focused == None) and stream a failed command diagnosis.
    let sid = SessionId::new();
    {
        let mut ui = coordinator.ui.write();
        ui.active_context.session_id = Some(sid);
        ui.failed_commands.insert(
            sid,
            FailedCommandRecord {
                session_id: sid,
                block_id: 1,
                command: "cargo build".to_string(),
                exit_code: 101,
                cwd: None,
                output_tail: "error: failed".to_string(),
            },
        );
    }
    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::ExplainFailed));
    assert_eq!(coordinator.ui.read().inputs.focused, None);
    let _ = ui_plugin.process_message(AiMessage::SubmitExplainFailed);
    assert!(coordinator.has_active_stream_handle());

    for _ in 0..60 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // While streaming in unfocused drawer, wants_input MUST accept Esc and stop the stream cleanly.
    assert!(ui_plugin.wants_input(&view));
    let esc_actions = ui_plugin
        .handle_escape_key(&view)
        .expect("Esc must cancel unfocused streaming drawer");
    assert!(
        esc_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert!(!coordinator.has_active_stream_handle());
    {
        let ui = coordinator.ui.read();
        assert!(!ui.busy);
        assert_eq!(ui.stream.phase, AiStreamPhase::Stopped);
        assert_eq!(ui.stream.visible_text, "partial diagnosis");
    }

    // Once idle and unfocused, Esc MUST pass through to the terminal untouched (vim/shell safety).
    assert!(!ui_plugin.wants_input(&view));
    assert!(ui_plugin.handle_escape_key(&view).is_none());

    // 2. Switching mode via command-palette OpenDrawer while Generate is streaming cancels prior stream!
    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand));
    coordinator
        .ui
        .write()
        .inputs
        .prompt
        .set_text("check disk".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    assert!(coordinator.has_active_stream_handle());
    for _ in 0..60 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::SummarizeOutput));
    assert!(!coordinator.has_active_stream_handle());
    {
        let ui = coordinator.ui.read();
        assert!(!ui.busy);
        assert_eq!(ui.mode, AiOverlayMode::SummarizeOutput);
        assert_eq!(ui.stream.phase, AiStreamPhase::Stopped);
        assert_eq!(ui.stream.visible_text, "partial diagnosis");
    }

    // 3. Switching mode via OpenOverlay while Generate is streaming also cancels prior stream!
    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::GenerateCommand));
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    assert!(coordinator.has_active_stream_handle());
    let _ = ui_plugin.process_message(AiMessage::OpenOverlay(AiOverlayMode::ExplainFailed));
    assert!(!coordinator.has_active_stream_handle());
    assert!(!coordinator.ui.read().busy);
    assert_eq!(coordinator.ui.read().mode, AiOverlayMode::ExplainFailed);
}
