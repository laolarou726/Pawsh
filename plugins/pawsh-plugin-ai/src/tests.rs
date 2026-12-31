//! Integration and lifecycle unit tests for `pawsh.ai` (domain plugin, drawer lifecycle,
//! streaming coordinator cancellation, and hot-disable cleanup).

use super::*;
use gpui_kit::px;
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
        CMD_CHAT,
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

    // Bilingual i18n check (including Command Palette command metadata)
    assert_eq!(host.i18n().t("ai.tab.label"), "AI Assistant");
    assert_eq!(
        host.i18n().t("cmd.pawsh.ai.chat.title"),
        "AI: Open Multi-Turn Chat"
    );
    host.i18n().set_locale(Locale::ZhCn);
    assert_eq!(host.i18n().t("ai.tab.label"), "AI 助手");
    assert_eq!(host.i18n().t("cmd.pawsh.ai.chat.title"), "AI：打开多轮对话");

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
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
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

#[test]
fn profile_limits_and_temperature_serialize_correctly_across_all_five_providers() {
    use zeroize::Zeroizing;

    let key = Zeroizing::new("sk-limits-test".to_string());

    // 1. OpenAI standard model
    let oai = build_chat_request_for_profile(
        AiProviderKind::OpenAi,
        &ProviderProfileConfig {
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
            max_tokens: 4096,
            temperature: 0.75,
        },
        Some(&key),
        false,
        "sys",
        "usr",
    )
    .expect("openai");
    assert_eq!(oai.body["max_tokens"], 4096);
    assert_eq!(oai.body["temperature"], 0.75);

    // 1b. OpenAI reasoning-only model (`o3-mini`) omits temperature & uses max_completion_tokens
    let o3 = build_chat_request_for_profile(
        AiProviderKind::OpenAi,
        &ProviderProfileConfig {
            base_url: "https://api.openai.com/v1".to_string(),
            model: "o3-mini".to_string(),
            max_tokens: 8192,
            temperature: 0.7,
        },
        Some(&key),
        false,
        "sys",
        "usr",
    )
    .expect("o3-mini");
    assert_eq!(o3.body["max_completion_tokens"], 8192);
    assert!(o3.body.get("temperature").is_none());
    assert!(o3.body.get("max_tokens").is_none());

    // 2. Anthropic clamps temperature to 1.0 and uses configured max_tokens (NOT hardcoded 1024)
    let ant = build_chat_request_for_profile(
        AiProviderKind::Anthropic,
        &ProviderProfileConfig {
            base_url: "https://api.anthropic.com".to_string(),
            model: "claude-sonnet-4-20250514".to_string(),
            max_tokens: 8192,
            temperature: 1.8,
        },
        Some(&key),
        false,
        "sys",
        "usr",
    )
    .expect("anthropic");
    assert_eq!(ant.body["max_tokens"], 8192);
    assert_eq!(ant.body["temperature"], 1.0);

    // 3. Gemini maps to generationConfig.{maxOutputTokens, temperature}
    let gem = build_chat_request_for_profile(
        AiProviderKind::Gemini,
        &ProviderProfileConfig {
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            model: "gemini-2.5-flash".to_string(),
            max_tokens: 3072,
            temperature: 1.4,
        },
        Some(&key),
        false,
        "sys",
        "usr",
    )
    .expect("gemini");
    assert_eq!(gem.body["generationConfig"]["maxOutputTokens"], 3072);
    assert_eq!(gem.body["generationConfig"]["temperature"], 1.4);

    // 4. OpenAI-Compatible
    let compat = build_chat_request_for_profile(
        AiProviderKind::OpenAiCompatible,
        &ProviderProfileConfig {
            base_url: "http://127.0.0.1:8080/v1".to_string(),
            model: "deepseek-chat".to_string(),
            max_tokens: 4096,
            temperature: 0.5,
        },
        None,
        false,
        "sys",
        "usr",
    )
    .expect("compat");
    assert_eq!(compat.body["max_tokens"], 4096);
    assert_eq!(compat.body["temperature"], 0.5);

    // 5. Ollama maps to options.{num_predict, temperature}
    let ollama = build_chat_request_for_profile(
        AiProviderKind::Ollama,
        &ProviderProfileConfig {
            base_url: "http://127.0.0.1:11434".to_string(),
            model: "llama3.2".to_string(),
            max_tokens: 1536,
            temperature: 0.6,
        },
        None,
        false,
        "sys",
        "usr",
    )
    .expect("ollama");
    assert_eq!(ollama.body["options"]["num_predict"], 1536);
    assert_eq!(ollama.body["options"]["temperature"], 0.6);

    // Non-streaming usage extraction covers cached & reasoning tokens
    let (_, usage) = parse_chat_response_with_usage(
        AiProviderKind::OpenAi,
        200,
        r#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":100,"completion_tokens":40,"total_tokens":140,"prompt_tokens_details":{"cached_tokens":25},"completion_tokens_details":{"reasoning_tokens":10}}}"#,
    )
    .expect("parse openai usage");
    assert_eq!(
        usage,
        Some(StreamUsage {
            input: Some(100),
            output: Some(40),
            reasoning: Some(10),
            cached_input: Some(25),
            total: Some(140),
        })
    );
}

#[tokio::test]
async fn coordinator_fetches_models_edits_pricing_and_tracks_session_usage() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        // Request 1: GET /v1/models
        let (mut s1, _) = listener.accept().await.expect("accept models");
        let mut b1 = vec![0u8; 4096];
        let _ = s1.read(&mut b1).await;
        let body1 = r#"{"data":[{"id":"gpt-4o-mini"},{"id":"custom-internal-model"}]}"#;
        let r1 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body1.len(),
            body1
        );
        s1.write_all(r1.as_bytes()).await.expect("write models");

        // Request 2: POST /v1/chat/completions returning SSE + usage
        let (mut s2, _) = listener.accept().await.expect("accept chat");
        let mut b2 = vec![0u8; 4096];
        let _ = s2.read(&mut b2).await;
        let r2 = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"command\\\":\\\"ls -la\\\"}\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":250,\"total_tokens\":1250}}\n\n",
            "data: [DONE]\n\n"
        );
        s2.write_all(r2.as_bytes()).await.expect("write chat");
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

    // 1. Async FetchModels populates fetched_models without blocking
    let _ = ui_plugin.process_message(AiMessage::FetchModels);
    for _ in 0..80 {
        if !coordinator.ui.read().fetching_models {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    {
        let ui = coordinator.ui.read();
        let list = ui
            .fetched_models
            .get(&AiProviderKind::OpenAiCompatible)
            .expect("models loaded");
        assert_eq!(list.len(), 2);
        assert!(ui.model_fetch_error.is_none());
    }

    // 2. Select fetched model + set custom price override
    let _ = ui_plugin.process_message(AiMessage::SelectModel("custom-internal-model".to_string()));
    assert_eq!(
        coordinator.config.read().active_profile().model,
        "custom-internal-model"
    );
    {
        let mut ui = coordinator.ui.write();
        ui.inputs.settings_price_model =
            pawsh_ui::TextEditState::new("custom-internal-model".to_string());
        ui.inputs.settings_price_input = pawsh_ui::TextEditState::new("2.0".to_string());
        ui.inputs.settings_price_output = pawsh_ui::TextEditState::new("8.0".to_string());
    }
    let _ = ui_plugin.process_message(AiMessage::SaveModelPrice);
    assert!(
        coordinator
            .config
            .read()
            .model_prices
            .contains_key("custom-internal-model")
    );

    // 3. Generate command and confirm per-message + per-session token usage & cost tracking!
    coordinator
        .ui
        .write()
        .inputs
        .prompt
        .set_text("list files".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);
    for _ in 0..80 {
        if !coordinator.ui.read().busy {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    srv.await.expect("server join");

    {
        let ui = coordinator.ui.read();
        assert_eq!(ui.session_usage.request_count, 1);
        assert_eq!(ui.session_usage.total_input_tokens, 1000);
        assert_eq!(ui.session_usage.total_output_tokens, 250);
        // 1000 * $2/1M + 250 * $8/1M = $0.002 + $0.002 = $0.004
        let cost = ui
            .session_usage
            .last_message
            .as_ref()
            .and_then(|m| m.estimated_cost_usd)
            .expect("custom price applied");
        assert!((cost - 0.004).abs() < 1e-9);
    }

    // 4. ResetSessionUsage & ResetModelPrices work cleanly
    let _ = ui_plugin.process_message(AiMessage::ResetSessionUsage);
    assert!(!coordinator.ui.read().session_usage.has_usage());
    let _ = ui_plugin.process_message(AiMessage::ResetModelPrices);
    assert!(coordinator.config.read().model_prices.is_empty());
}

#[tokio::test]
async fn non_streaming_request_enforces_bounded_response_and_cancels_mid_send() {
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // 1. Oversized non-streaming response body rejected with AiError::StreamLimitExceeded
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf).await;
        let big = format!(
            r#"{{"choices":[{{"message":{{"content":"{}"}}}}]}}"#,
            "x".repeat(2048)
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            big.len(),
            big
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");
    let err = providers::execute_chat_request_with_bounds(
        &cfg,
        None,
        "sys",
        "usr",
        &StreamCancelToken::new(),
        256,
    )
    .await
    .expect_err("oversized non-streaming body must fail");
    assert!(matches!(err, AiError::StreamLimitExceeded(_)));
    srv.await.expect("srv join");

    // 2. Cancellation during stalled send().await aborts immediately
    let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind 2");
    let addr2 = listener2.local_addr().expect("addr 2");
    let _srv2 = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener2.accept().await {
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr2}/v1");
    let cancel = StreamCancelToken::new();
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_bg.cancel();
    });
    let started = Instant::now();
    let err2 = execute_chat_request_with_usage(&cfg, None, "sys", "usr", &cancel)
        .await
        .expect_err("cancelled non-streaming send must fail with Cancelled");
    assert_eq!(err2, AiError::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "cancellation during send().await must abort promptly"
    );
}

#[tokio::test]
async fn mid_stream_provider_switch_attributes_usage_to_dispatched_model_and_guards_fetch_race() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let gate = Arc::new(Notify::new());
    let gate_srv = Arc::clone(&gate);

    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf).await;
        let _ = sock
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await;
        let _ = sock
            .write_all(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"command\\\":\\\"ls\"}}]}\n\n",
            )
            .await;
        let _ = sock.flush().await;
        gate_srv.notified().await;
        let _ = sock
            .write_all(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"\\\"}\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000000,\"completion_tokens\":0,\"total_tokens\":1000000}}\n\ndata: [DONE]\n\n",
            )
            .await;
        let _ = sock.flush().await;
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).model = "gpt-4o-mini".to_string();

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

    coordinator
        .ui
        .write()
        .inputs
        .prompt
        .set_text("list".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitGenerate);

    for _ in 0..80 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    // Switch active provider to Ollama ($0.00) mid-stream while gpt-4o-mini ($0.15/1M) is finishing!
    let _ = ui_plugin.process_message(AiMessage::SetProvider(AiProviderKind::Ollama));
    gate.notify_one();

    for _ in 0..80 {
        if !coordinator.ui.read().busy {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    srv.await.expect("srv join");

    {
        let ui = coordinator.ui.read();
        let rec = ui
            .session_usage
            .last_message
            .as_ref()
            .expect("usage attributed");
        assert_eq!(rec.provider, AiProviderKind::OpenAiCompatible);
        assert_eq!(rec.model, "gpt-4o-mini");
        // Must be billed at dispatched gpt-4o-mini ($0.15), NOT Ollama ($0.00)!
        assert!((rec.estimated_cost_usd.expect("priced") - 0.15).abs() < 1e-9);
    }

    // Verify fetch_models_async race guard: slow failing fetch for OpenAiCompatible cancelled by
    // provider switch to Ollama MUST NOT clobber Ollama's UI error/fetching state.
    let slow_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind slow");
    let slow_addr = slow_listener.local_addr().expect("slow addr");
    let _slow_srv = tokio::spawn(async move {
        if let Ok((mut s, _)) = slow_listener.accept().await {
            let mut b = vec![0u8; 2048];
            let _ = s.read(&mut b).await;
            tokio::time::sleep(Duration::from_millis(120)).await;
            let _ = s
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail")
                .await;
        }
    });
    {
        let mut c = coordinator.config.write();
        c.provider = AiProviderKind::OpenAiCompatible;
        c.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{slow_addr}/v1");
    }
    let _ = ui_plugin.process_message(AiMessage::FetchModels);
    assert!(coordinator.ui.read().fetching_models);
    let _ = ui_plugin.process_message(AiMessage::SetProvider(AiProviderKind::Ollama));
    assert!(!coordinator.ui.read().fetching_models);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        coordinator.ui.read().model_fetch_error.is_none(),
        "cancelled prior provider fetch must never overwrite new provider error state"
    );
}

#[test]
fn titlebar_button_filters_while_preserving_side_effects() {
    use gpui_kit::{px, size};
    use pawsh_core::{
        ConnectionState, I18nRegistry, LocalShellConfig, SessionTarget, TerminalSize, ThemeTone,
        WindowId,
    };
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry, TitlebarSlot};
    use pawsh_ui::{
        ActiveSessionsDisplay, ChromeLayoutState, HostActionSink, IconName, MotionPolicy,
        ResolvedTheme, TerminalSettings, UiPlugin, WorkspaceRenderView,
    };
    use std::rc::Rc;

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

    let btns = ui_plugin.titlebar_buttons();
    assert_eq!(btns.len(), 1);
    assert_eq!(btns[0].id, TITLEBAR_BTN_TOGGLE);
    assert_eq!(btns[0].slot, TitlebarSlot::Right);
    assert_eq!(
        btns[0].icon_path.as_deref(),
        Some(IconName::Sparkles.asset_path())
    );

    let theme = Arc::new(ResolvedTheme::core_default());
    let motion = MotionPolicy::instant();
    let i18n = I18nRegistry::new().snapshot();
    let term_cfg = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let sid = SessionId::new();
    let active_session = pawsh_ui::SessionSummary {
        id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        title: "shell".to_string(),
        detail_text: None,
        connection_state: ConnectionState::Connected,
        size: TerminalSize::new(80, 24),
    };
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
        active_session: Some(&active_session),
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
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };
    let sink: HostActionSink = Rc::new(|_, _, _| {});

    assert_eq!(
        ui_plugin
            .render_titlebar_slot_filtered(TitlebarSlot::Right, &view, &[], &sink)
            .len(),
        1
    );
    let hidden_out = ui_plugin.render_titlebar_slot_filtered(
        TitlebarSlot::Right,
        &view,
        &[TITLEBAR_BTN_TOGGLE.to_string()],
        &sink,
    );
    assert_eq!(hidden_out.len(), 0);
    assert_eq!(coordinator.ui.read().active_context.session_id, Some(sid));
}

#[test]
fn set_input_text_updates_mcp_server_command_and_focus() {
    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    let ui = AiUiPlugin::new(Arc::clone(&coordinator));

    let actions = ui.process_message(AiMessage::SetInputText {
        focus: AiInputFocus::McpServerCommand,
        text: "/usr/local/bin/npx".to_string(),
    });
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    let state = coordinator.ui.read();
    assert_eq!(state.inputs.focused, Some(AiInputFocus::McpServerCommand));
    assert_eq!(state.inputs.mcp_command.text(), "/usr/local/bin/npx");
}

#[test]
fn ai_settings_sub_menus_overview_mcp_search_and_focus_gating() {
    use gpui_kit::{px, size};
    use pawsh_core::{I18nRegistry, TabId, ThemeTone, WindowId};
    use pawsh_plugin_api::{ActiveSessionsDisplay, CommandRegistry, ServiceRegistry};
    use pawsh_ui::{ChromeLayoutState, MotionPolicy, ResolvedTheme, TerminalSettings};

    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    let mut ui = AiUiPlugin::new(Arc::clone(&coordinator));

    let theme = Arc::new(ResolvedTheme::core_default());
    let motion = MotionPolicy::instant();
    let i18n = I18nRegistry::new().snapshot();
    let term_cfg = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let sink: HostActionSink = Rc::new(|_, _, _| {});

    let mut view = WorkspaceRenderView {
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
        settings_open: true,
        active_settings_tab: Some(TAB_AI),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: true,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };

    assert!(ui.settings_tab_description(TAB_AI, &view).is_some());
    assert!(ui.settings_tab_description("other", &view).is_none());

    let subs = ui.settings_sub_sections(TAB_AI, &view);
    let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["provider", "limits_pricing", "safety", "agent_mcp"]
    );
    assert_eq!(
        subs[3].badge_tone,
        pawsh_plugin_api::SettingsBadgeTone::Success
    );

    assert!(
        ui.render_settings_overview_header(TAB_AI, &view, &sink)
            .is_some()
    );
    for id in &ids {
        assert!(
            ui.render_settings_sub_section(TAB_AI, id, &view, &sink)
                .is_some(),
            "sub-section `{id}` must render"
        );
    }
    assert!(
        ui.render_settings_sub_section(TAB_AI, "unknown", &view, &sink)
            .is_none()
    );
    assert!(ui.render_settings_tab(TAB_AI, &view, &sink).is_some());

    // Every search item must anchor to a declared sub-section, including relocated Pawsh MCP Server.
    let items = ui.settings_search_items(&view);
    assert_ne!(items.len(), 0);
    for item in &items {
        let anchor = item
            .anchor_id
            .as_deref()
            .expect("AI search item must specify sub-section anchor");
        assert!(ids.contains(&anchor), "unknown AI search anchor `{anchor}`");
    }
    assert!(items.iter().any(|it| {
        it.anchor_id.as_deref() == Some("agent_mcp")
            && it.keywords.iter().any(|k| k == "pawsh mcp")
            && it.keywords.iter().any(|k| k == "claude")
            && it.keywords.iter().any(|k| k == "cursor")
    }));

    // Input focus gating across sub-sections and overview clear.
    coordinator.ui.write().inputs.focused = Some(AiInputFocus::SettingsModel);
    assert!(
        ui.wants_input(&view),
        "Flat mode allows focused settings input"
    );
    view.active_settings_sub_section = Some("provider");
    assert!(ui.wants_input(&view));
    view.active_settings_sub_section = Some("agent_mcp");
    assert!(
        !ui.wants_input(&view),
        "provider input must not capture keys when viewing agent_mcp"
    );
    ui.clear_settings_input_focus();
    assert_eq!(coordinator.ui.read().inputs.focused, None);
    view.active_settings_sub_section = None;
    assert!(!ui.wants_input(&view));

    // clear_settings_input_focus must leave drawer inputs untouched.
    coordinator.ui.write().inputs.focused = Some(AiInputFocus::ChatInput);
    ui.clear_settings_input_focus();
    assert_eq!(
        coordinator.ui.read().inputs.focused,
        Some(AiInputFocus::ChatInput)
    );
}

#[tokio::test]
async fn wakeup_loop_does_not_freeze_when_reenabled_before_sink_attaches() {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coord = Arc::new(AiCoordinator::new(service, active, config));

    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            // 1. Simulate multiple disable -> re-enable cycles where background startup tasks
            //    call `notify_ui()` BEFORE GPUI renders and calls `attach_sink()`.
            for _cycle in 0..3 {
                *coord.active.write() = true;
                let sink_attached = Rc::new(Cell::new(false));
                let refreshes = Arc::new(AtomicUsize::new(0));
                let sink_dispatches = Arc::new(AtomicUsize::new(0));

                let c = Arc::clone(&coord);
                let has_sink_flag = Rc::clone(&sink_attached);
                let dispatch_sink_flag = Rc::clone(&sink_attached);
                let refreshes_c = Arc::clone(&refreshes);
                let dispatches_c = Arc::clone(&sink_dispatches);
                let c_disp = Arc::clone(&coord);

                let handle = tokio::task::spawn_local(async move {
                    run_ai_wakeup_loop(
                        c,
                        move || has_sink_flag.get(),
                        tokio::time::sleep,
                        move || {
                            if dispatch_sink_flag.get() {
                                let actions = c_disp.drain_pending_actions();
                                dispatches_c.fetch_add(actions.len(), Ordering::AcqRel);
                                WakeupDispatchOutcome::Progressed
                            } else {
                                let drained = c_disp.drain_notify_only_actions();
                                let rem = c_disp.has_pending_actions();
                                if drained || rem {
                                    refreshes_c.fetch_add(1, Ordering::AcqRel);
                                }
                                if rem {
                                    WakeupDispatchOutcome::AwaitingSink
                                } else {
                                    WakeupDispatchOutcome::Progressed
                                }
                            }
                        },
                    )
                    .await;
                });

                // Background tasks finish immediately on re-enable while sink is still None.
                coord.notify_ui();
                coord.notify_ui();

                // If the wakeup loop spun without yielding, `yield_now()` on this single-threaded
                // LocalSet would NEVER return (hanging the main thread).
                tokio::time::timeout(Duration::from_secs(1), async {
                    for _ in 0..5 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("wakeup loop must yield cleanly when sink is unattached");

                assert_eq!(
                    refreshes.load(Ordering::Acquire),
                    1,
                    "coalesced NotifyPluginUi before sink attachment should trigger one refresh"
                );
                assert!(
                    !coord.has_pending_actions(),
                    "refresh-only NotifyPluginUi must be drained after refreshing windows"
                );

                // Subsequent render attaches sink; later notifications route through sink.
                sink_attached.set(true);
                coord.notify_ui();
                tokio::time::timeout(Duration::from_secs(1), async {
                    for _ in 0..5 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("wakeup loop must deliver actions once sink attaches");
                assert_eq!(sink_dispatches.load(Ordering::Acquire), 1);

                // Disable plugin -> wakeup loop exits promptly.
                *coord.active.write() = false;
                coord.pending_actions.lock().clear();
                coord.result_notify.notify_waiters();
                tokio::time::timeout(Duration::from_secs(1), handle)
                    .await
                    .expect("wakeup loop must exit on deactivate")
                    .expect("wakeup task must not panic");
            }

            // 2. Even if non-refresh actions remain undrained while `sink` is `None`
            //    (`WakeupDispatchOutcome::AwaitingSink`), the loop must yield to let GPUI render
            //    and attach a sink instead of spinning the main thread.
            *coord.active.write() = true;
            let sink_attached = Rc::new(Cell::new(false));
            let refresh_count = Arc::new(AtomicUsize::new(0));
            let dispatched_count = Arc::new(AtomicUsize::new(0));

            let c = Arc::clone(&coord);
            let c_disp = Arc::clone(&coord);
            let has_sink_flag = Rc::clone(&sink_attached);
            let dispatch_sink_flag = Rc::clone(&sink_attached);
            let refresh_c = Arc::clone(&refresh_count);
            let dispatch_c = Arc::clone(&dispatched_count);

            let handle = tokio::task::spawn_local(async move {
                run_ai_wakeup_loop(
                    c,
                    move || has_sink_flag.get(),
                    tokio::time::sleep,
                    move || {
                        if dispatch_sink_flag.get() {
                            let drained = c_disp.drain_pending_actions();
                            dispatch_c.fetch_add(drained.len(), Ordering::AcqRel);
                            WakeupDispatchOutcome::Progressed
                        } else {
                            // Deliberately leave `pending_actions` non-empty and return AwaitingSink.
                            refresh_c.fetch_add(1, Ordering::AcqRel);
                            WakeupDispatchOutcome::AwaitingSink
                        }
                    },
                )
                .await;
            });

            coord.notify_ui();
            tokio::time::timeout(Duration::from_secs(1), async {
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("AwaitingSink must yield instead of spinning");

            assert_eq!(refresh_count.load(Ordering::Acquire), 1);
            assert!(coord.has_pending_actions());
            assert_eq!(dispatched_count.load(Ordering::Acquire), 0);

            // Simulate render calling `attach_sink()` which sets sink and wakes `result_notify`.
            sink_attached.set(true);
            coord.result_notify.notify_one();
            tokio::time::timeout(Duration::from_secs(1), async {
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("attach_sink wakeup must flush deferred actions");

            assert_eq!(dispatched_count.load(Ordering::Acquire), 1);
            assert!(!coord.has_pending_actions());

            *coord.active.write() = false;
            coord.result_notify.notify_waiters();
            tokio::time::timeout(Duration::from_secs(1), handle)
                .await
                .expect("wakeup loop exits cleanly")
                .expect("no panic");
        })
        .await;
}
