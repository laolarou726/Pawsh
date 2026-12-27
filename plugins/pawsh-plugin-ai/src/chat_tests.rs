//! End-to-end integration tests for P3.2 Multi-Turn Chat combined with P3.3 per-provider limits,
//! 429/5xx `Retry-After` backoff, and dispatched-model token usage/cost attribution.

use super::*;
use pawsh_core::{PaneId, SessionId, TabId};
use pawsh_ssh::credentials::InMemoryCredentialStore;
use std::time::Duration;

#[test]
fn multi_turn_request_formatting_matches_all_five_providers_and_honors_p3_3_limits() {
    let turns = vec![
        ProviderChatMessage::user("first question"),
        ProviderChatMessage::assistant("first answer"),
        ProviderChatMessage::user("follow up"),
    ];
    let dummy_key = zeroize::Zeroizing::new("sk-test-multi-turn-key".to_string());

    for provider in AiProviderKind::ALL {
        let profile = ProviderProfileConfig {
            base_url: provider.default_base_url().to_string(),
            model: provider.default_model().to_string(),
            max_tokens: 4096,
            temperature: 1.5,
        };
        let req = build_streaming_multi_turn_chat_request_for_profile(
            provider,
            &profile,
            provider.supports_api_key().then_some(&dummy_key),
            false,
            "system instruction",
            &turns,
        )
        .expect("build multi-turn request");

        match provider {
            AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
                let msgs = req.body["messages"].as_array().expect("messages array");
                assert_eq!(msgs.len(), 4);
                assert_eq!(msgs[0]["role"], "system");
                assert_eq!(msgs[1]["role"], "user");
                assert_eq!(msgs[2]["role"], "assistant");
                assert_eq!(msgs[3]["role"], "user");
                assert_eq!(msgs[3]["content"], "follow up");
                assert_eq!(req.body["max_tokens"], 4096);
                assert_eq!(req.body["temperature"], 1.5);
            }
            AiProviderKind::Ollama => {
                let msgs = req.body["messages"].as_array().expect("messages array");
                assert_eq!(msgs.len(), 4);
                assert_eq!(req.body["options"]["num_predict"], 4096);
                assert_eq!(req.body["options"]["temperature"], 1.5);
            }
            AiProviderKind::Anthropic => {
                assert_eq!(req.body["system"], "system instruction");
                let msgs = req.body["messages"].as_array().expect("messages array");
                assert_eq!(msgs.len(), 3);
                assert_eq!(msgs[0]["role"], "user");
                assert_eq!(msgs[1]["role"], "assistant");
                assert_eq!(msgs[2]["role"], "user");
                assert_eq!(req.body["max_tokens"], 4096);
                assert_eq!(req.body["temperature"], 1.0);
            }
            AiProviderKind::Gemini => {
                let contents = req.body["contents"].as_array().expect("contents array");
                assert_eq!(contents.len(), 3);
                assert_eq!(contents[0]["role"], "user");
                assert_eq!(contents[1]["role"], "model");
                assert_eq!(contents[2]["role"], "user");
                assert_eq!(req.body["generationConfig"]["maxOutputTokens"], 4096);
                assert_eq!(req.body["generationConfig"]["temperature"], 1.5);
            }
        }
    }

    // Reasoning-only OpenAI model (`o3-mini`) omits temperature and uses `max_completion_tokens`
    let o3_req = build_streaming_multi_turn_chat_request_for_profile(
        AiProviderKind::OpenAi,
        &ProviderProfileConfig {
            base_url: "https://api.openai.com/v1".to_string(),
            model: "o3-mini".to_string(),
            max_tokens: 8192,
            temperature: 0.7,
        },
        Some(&dummy_key),
        false,
        "system instruction",
        &turns,
    )
    .expect("o3-mini multi-turn");
    assert_eq!(o3_req.body["max_completion_tokens"], 8192);
    assert!(o3_req.body.get("temperature").is_none());
    assert!(o3_req.body.get("max_tokens").is_none());

    // History budgeting & strict alternating-turn normalization starting with user
    let cfg = AiConfig::default();
    let mut huge_history = vec![ProviderChatMessage::assistant("orphan assistant")];
    for idx in 0..40 {
        huge_history.push(ProviderChatMessage::user(format!("user turn {idx}")));
        huge_history.push(ProviderChatMessage::assistant(format!(
            "assistant turn {idx}"
        )));
    }
    let prepared = prepare_multi_turn_chat_payload(
        &cfg,
        &MultiTurnChatRequest {
            history: huge_history,
            user_message: "newest question with AKIAIOSFODNN7EXAMPLE".to_string(),
            attached_context: Some("token=ghp_1234567890abcdefghij1234567890".to_string()),
            shell: ShellKind::Zsh,
            os: TargetOs::MacOs,
            cwd: Some("/tmp/project".to_string()),
            env_tier: EnvironmentTier::Local,
        },
    )
    .expect("prepare bounded multi-turn");

    assert!(prepared.messages.len() <= MAX_CHAT_HISTORY_TURNS + 1);
    assert_eq!(prepared.messages[0].role, ChatRole::User);
    assert_eq!(
        prepared.messages.last().map(|m| m.role),
        Some(ChatRole::User)
    );
    assert!(
        !prepared
            .redacted_user_message
            .contains("AKIAIOSFODNN7EXAMPLE")
    );
    assert!(
        !prepared
            .redacted_context
            .as_deref()
            .unwrap_or("")
            .contains("ghp_1234567890")
    );
    assert_eq!(prepared.preview_payload.redacted_count, 2);
}

#[tokio::test]
async fn multi_turn_chat_loopback_retries_429_tracks_usage_redacts_chips_and_persists_encrypted() {
    use pawsh_plugin_api::{LocalVaultKeyProvider, TerminalSessionInspector};
    use ring::hkdf::{HKDF_SHA256, KeyType, Salt as HkdfSalt};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zeroize::Zeroizing;

    struct TestKeyType;
    impl KeyType for TestKeyType {
        fn len(&self) -> usize {
            32
        }
    }

    struct TestVault {
        unlocked: AtomicBool,
        epoch: AtomicU64,
    }
    impl LocalVaultKeyProvider for TestVault {
        fn is_vault_unlocked(&self) -> bool {
            self.unlocked.load(Ordering::Acquire)
        }
        fn vault_unlock_epoch(&self) -> u64 {
            self.epoch.load(Ordering::Acquire)
        }
        fn derive_local_key(&self, domain: &str, salt: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
            if !self.is_vault_unlocked() {
                return None;
            }
            let prk = HkdfSalt::new(HKDF_SHA256, salt).extract(b"test-cloud-sync-vault-pass");
            let info = [domain.as_bytes()];
            let okm = prk.expand(&info, TestKeyType).ok()?;
            let mut key = Zeroizing::new([0u8; 32]);
            okm.fill(key.as_mut()).ok()?;
            Some(key)
        }
    }

    struct TestInspector {
        selection: Option<String>,
    }
    impl TerminalSessionInspector for TestInspector {
        fn scroll_metrics(&self, _: SessionId) -> Option<pawsh_core::SessionScrollMetrics> {
            None
        }
        fn sample_minimap(
            &self,
            _: SessionId,
            _: usize,
        ) -> Option<Arc<pawsh_core::MinimapSnapshot>> {
            None
        }
        fn search_session(
            &self,
            _: SessionId,
            _: &pawsh_core::SearchQuery,
            _: Arc<AtomicU64>,
            _: u64,
        ) -> Option<pawsh_core::SearchMatchSnapshot> {
            None
        }
        fn clear_search_cache(&self, _: SessionId) {}
        fn selected_text(&self, _: SessionId) -> Option<String> {
            self.selection.clone()
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let captured_wires = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let wires_srv = Arc::clone(&captured_wires);

    let server = tokio::spawn(async move {
        // Turn 1 attempt 1: transient 429 with Retry-After: 0 to verify P3.3 retry works in Chat!
        {
            let (mut sock, _) = listener.accept().await.expect("accept turn 1 429");
            let mut buf = vec![0u8; 16_384];
            let _ = sock.read(&mut buf).await;
            let body = concat!(
                "HTTP/1.1 429 Too Many Requests\r\n",
                "Retry-After: 0\r\n",
                "Content-Type: application/json\r\n",
                "Content-Length: 26\r\n",
                "Connection: close\r\n\r\n",
                "{\"error\":\"rate limited!\"}"
            );
            sock.write_all(body.as_bytes()).await.expect("write 429");
        }
        // Turn 1 attempt 2: SSE stream with <think> reasoning + Markdown code block + usage
        {
            let (mut sock, _) = listener.accept().await.expect("accept turn 1");
            let mut buf = vec![0u8; 16_384];
            let n = sock.read(&mut buf).await.expect("read turn 1");
            wires_srv
                .lock()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let body = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"<think>check listening ports</think>Use this:\\n```bash\\n$ lsof -i :8080\\n```\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":1000,\"completion_tokens\":500,\"total_tokens\":1500}}\n\n",
                "data: [DONE]\n\n"
            );
            sock.write_all(body.as_bytes()).await.expect("write turn 1");
        }
        // Turn 2: follow-up verifying multi-turn history arrived
        {
            let (mut sock, _) = listener.accept().await.expect("accept turn 2");
            let mut buf = vec![0u8; 16_384];
            let n = sock.read(&mut buf).await.expect("read turn 2");
            wires_srv
                .lock()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let body = concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"Add `-nP` to skip DNS lookups.\"}}]}\n\n",
                "data: [DONE]\n\n"
            );
            sock.write_all(body.as_bytes()).await.expect("write turn 2");
        }
        // Turn 3: stalled stream that user stops mid-stream
        {
            let (mut sock, _) = listener.accept().await.expect("accept turn 3");
            let mut buf = vec![0u8; 16_384];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                .await;
            let _ = sock
                .write_all(
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"<think>partial thought</think>partial answer\"}}]}\n\n",
                )
                .await;
            let _ = sock.flush().await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let tmp_root = std::env::temp_dir().join(format!(
        "pawsh-ai-chat-e2e-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&tmp_root).expect("create temp config root");

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_retries: 2,
        ..AiConfig::default()
    };
    {
        let prof = cfg.profile_mut(AiProviderKind::OpenAiCompatible);
        prof.base_url = format!("http://{addr}/v1");
        prof.model = "gpt-4o-mini".to_string();
        prof.max_tokens = 3072;
        prof.temperature = 0.4;
    }

    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(cfg));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coordinator = Arc::new(AiCoordinator::new(service, active, config));
    coordinator.set_config_root(tmp_root.clone());
    *coordinator.runtime.write() = Some(tokio::runtime::Handle::current());

    let vault = Arc::new(TestVault {
        unlocked: AtomicBool::new(true),
        epoch: AtomicU64::new(1),
    });
    *coordinator.vault_key_provider.write() =
        Some(Arc::clone(&vault) as Arc<dyn LocalVaultKeyProvider>);
    *coordinator.session_inspector.write() = Some(Arc::new(TestInspector {
        selection: Some("export SECRET_KEY=AKIAIOSFODNN7EXAMPLE".to_string()),
    }));

    let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));
    let mut domain_plugin = AiPlugin {
        coordinator: Arc::clone(&coordinator),
        service: Arc::clone(&coordinator.service),
    };

    let sid = SessionId::new();
    let pid = PaneId::new();
    {
        let mut ui = coordinator.ui.write();
        ui.active_context.session_id = Some(sid);
        ui.active_context.pane_id = Some(pid);
        ui.active_context.cwd = Some("/srv/app".to_string());
        ui.active_context.env_tier = EnvironmentTier::Local;
    }

    // Feed a failed OSC 133 command block so both LastCommandBlock & RecentErrors chips populate.
    let _ = domain_plugin.on_host_event(&HostEvent::CommandFinished {
        window_id: 1,
        tab_id: TabId::new(),
        pane_id: pid,
        session_id: sid,
        block_id: 99,
        command: "curl -H 'Authorization: Bearer tok_secret_chat_77' http://127.0.0.1:8080"
            .to_string(),
        exit_code: Some(7),
        duration_ms: 42,
        cwd: Some("/srv/app".to_string()),
        session_title: "local".to_string(),
        window_focused: true,
        pane_focused: true,
    });

    // Open Chat mode and attach Selection + LastCommandBlock + Cwd + RecentErrors chips.
    let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::Chat));
    for chip in [
        ContextChipKind::Selection,
        ContextChipKind::LastCommandBlock,
        ContextChipKind::Cwd,
        ContextChipKind::RecentErrors,
    ] {
        let _ = ui_plugin.process_message(AiMessage::ToggleContextChip(chip));
    }

    // Turn 1: send message containing a secret password (survives 429 retry + records usage!)
    coordinator
        .ui
        .write()
        .inputs
        .chat_input
        .set_text("why did port 8080 fail with password=MyChatSecret99?".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitChat);

    for _ in 0..80 {
        if !coordinator.ui.read().busy {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    {
        let ui = coordinator.ui.read();
        let conv = ui.chat.active_conversation(Some(sid)).expect("active conv");
        assert_eq!(conv.messages.len(), 2);
        assert_eq!(conv.messages[0].role, ChatRole::User);
        assert!(!conv.messages[0].content.contains("MyChatSecret99"));
        assert_eq!(conv.messages[1].role, ChatRole::Assistant);
        assert_eq!(
            conv.messages[1].reasoning.as_deref(),
            Some("check listening ports")
        );
        assert!(conv.messages[1].content.contains("lsof -i :8080"));
        assert!(ui.stream.retry_status.is_none());

        // P3.3 session usage & USD cost attribution recorded for Chat turn too!
        assert_eq!(ui.session_usage.request_count, 1);
        assert_eq!(ui.session_usage.total_input_tokens, 1000);
        assert_eq!(ui.session_usage.total_output_tokens, 500);
        let usage_rec = ui
            .session_usage
            .last_message
            .as_ref()
            .expect("chat usage recorded");
        assert_eq!(usage_rec.provider, AiProviderKind::OpenAiCompatible);
        assert_eq!(usage_rec.model, "gpt-4o-mini");
        assert!(usage_rec.estimated_cost_usd.is_some());

        let sent_preview = ui
            .last_sent_payload
            .as_ref()
            .expect("post-completion last_sent_payload");
        assert!(
            sent_preview.redacted_count >= 3,
            "post-completion preview must include chip + prompt redactions, got {}",
            sent_preview.redacted_count
        );
        assert!(
            sent_preview
                .categories
                .contains_key(&pawsh_core::redaction::RedactionCategory::AwsKey)
        );
        assert!(
            sent_preview
                .categories
                .contains_key(&pawsh_core::redaction::RedactionCategory::HttpAuthHeader)
        );
        assert!(
            sent_preview
                .categories
                .contains_key(&pawsh_core::redaction::RedactionCategory::GenericSecret)
        );
    }

    // Verify wire 1 carried P3.3 max_tokens/temperature AND had ZERO raw secrets!
    {
        let wires = captured_wires.lock();
        assert_eq!(wires.len(), 1);
        assert!(
            wires[0].contains("\"max_tokens\":3072"),
            "chat wire must honor configured max_tokens"
        );
        for forbidden in [
            "AKIAIOSFODNN7EXAMPLE",
            "tok_secret_chat_77",
            "MyChatSecret99",
        ] {
            assert!(
                !wires[0].contains(forbidden),
                "turn 1 wire leaked secret {forbidden}"
            );
        }
    }

    // Wait briefly for off-thread encrypted save and verify ciphertext on disk contains no plaintext!
    let disk_path = chat_history_path(&tmp_root);
    for _ in 0..50 {
        if disk_path.is_file() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let disk_raw = std::fs::read_to_string(&disk_path).expect("encrypted chat file on disk");
    assert!(disk_raw.contains("pawsh-ai-chat-encrypted"));
    assert!(!disk_raw.contains("lsof -i :8080"));
    assert!(!disk_raw.contains("MyChatSecret99"));

    // Verify Markdown code block Insert (NO CR/LF, NEVER auto-runs!) and Copy
    let insert_actions = ui_plugin.process_message(AiMessage::InsertChatCodeBlock(
        "<think>hidden</think>\n$ lsof -i :8080\r\n".to_string(),
    ));
    assert!(insert_actions.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { session_id, bytes }
            if *session_id == sid && bytes == b"lsof -i :8080"
    )));
    assert!(
        insert_actions
            .iter()
            .any(|a| matches!(a, HostAction::FocusPane(p) if *p == pid))
    );

    let copy_actions = ui_plugin.process_message(AiMessage::CopyChatCodeBlock(
        "<think>hidden</think>\nlsof -i :8080\n".to_string(),
    ));
    assert!(copy_actions.iter().any(|a| matches!(
        a,
        HostAction::WriteClipboard(text) if text == "lsof -i :8080"
    )));

    // Turn 2: follow-up turn carries prior history over the wire!
    coordinator
        .ui
        .write()
        .inputs
        .chat_input
        .set_text("can I avoid DNS lookup?".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitChat);
    for _ in 0..80 {
        if !coordinator.ui.read().busy {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    {
        let wires = captured_wires.lock();
        assert_eq!(wires.len(), 2);
        assert!(
            wires[1].contains("lsof -i :8080"),
            "turn 2 must include turn 1 assistant reply"
        );
        assert!(wires[1].contains("can I avoid DNS lookup?"));
    }

    // Turn 3: Stop mid-stream commits partial assistant turn marked stopped == true
    coordinator
        .ui
        .write()
        .inputs
        .chat_input
        .set_text("explain further".to_string());
    let _ = ui_plugin.process_message(AiMessage::SubmitChat);
    for _ in 0..60 {
        if !coordinator.ui.read().stream.visible_text.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = ui_plugin.process_message(AiMessage::StopStreaming);
    {
        let ui = coordinator.ui.read();
        let conv = ui.chat.active_conversation(Some(sid)).expect("conv");
        let last = conv.messages.last().expect("stopped assistant turn");
        assert_eq!(last.role, ChatRole::Assistant);
        assert!(last.stopped);
        assert_eq!(last.content, "partial answer");
        assert_eq!(last.reasoning.as_deref(), Some("partial thought"));
    }

    // Hot-deactivate purges chat UI state, active tasks, session usage, and cached vault key cleanly
    let mut deactivate_ctx = PluginDeactivateContext {
        plugin_id: PluginId::from(PLUGIN_ID),
    };
    domain_plugin
        .deactivate(&mut deactivate_ctx)
        .expect("deactivate");
    assert!(!coordinator.has_active_stream_handle());
    assert!(coordinator.chat_vault_key_cache.lock().is_none());
    assert_eq!(coordinator.ui.read().chat.conversations.len(), 0);
    assert!(!coordinator.ui.read().session_usage.has_usage());

    server.abort();
    let _ = std::fs::remove_dir_all(&tmp_root);
}
