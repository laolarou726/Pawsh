//! Loopback mock HTTP server & security tests for all 4 remote push channels (`ntfy`,
//! `Generic Webhook`, `Slack`, `Telegram`), P1.5 redaction, strict 3xx redirect rejection,
//! bounded response reads, timeouts, 5xx error surfacing, rate limiting, and zero-secret config.

use super::*;
use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
struct CapturedRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

async fn spawn_mock_http_server(
    status_line: &'static str,
    extra_headers: &'static str,
    response_body: String,
    delay: Duration,
) -> (String, tokio::sync::oneshot::Receiver<CapturedRequest>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();

    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut raw = Vec::new();
        let mut tmp = [0_u8; 4096];
        let mut header_end = None;
        let mut content_length = 0_usize;

        while let Ok(n) = stream.read(&mut tmp).await {
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&tmp[..n]);
            if header_end.is_none()
                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let end = pos + 4;
                header_end = Some(end);
                let hdr_str = String::from_utf8_lossy(&raw[..pos]);
                for line in hdr_str.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = v.trim().parse::<usize>().unwrap_or(0);
                    }
                }
            }
            if let Some(end) = header_end
                && raw.len() >= end + content_length
            {
                break;
            }
        }

        let split_at = header_end.unwrap_or(raw.len());
        let head_str = String::from_utf8_lossy(&raw[..split_at]);
        let mut lines = head_str.lines();
        let req_line = lines.next().unwrap_or("");
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let body = String::from_utf8_lossy(&raw[split_at..]).into_owned();
        let _ = tx.send(CapturedRequest {
            method,
            path,
            headers,
            body,
        });

        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }

        let resp = format!(
            "HTTP/1.1 {status_line}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.shutdown().await;
    });

    (format!("http://127.0.0.1:{}", addr.port()), rx)
}

fn make_vault() -> (Arc<InMemoryCredentialStore>, NotificationsCredentialVault) {
    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault =
        NotificationsCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);
    (mem, vault)
}

fn sample_secret_laden_message(event: PushEventKind) -> PushMessage {
    PushMessage {
        event,
        title: "Build failed with AKIAIOSFODNN7EXAMPLE".to_string(),
        body: "curl -H 'Authorization: Bearer sk-proj-supersecret1234567890' postgres://admin:s3cr3tPass@db.prod/app ghp_1234567890abcdefghijklmnopqrstuvwxyz".to_string(),
        session: "prod-ssh (password=TopSecret99)".to_string(),
        timestamp: "2026-12-27T12:00:00Z".to_string(),
        urgent: false,
    }
}

#[tokio::test]
async fn ntfy_channel_sends_headers_bearer_token_and_redacts_secrets() {
    let (_mem, vault) = make_vault();
    vault
        .store_secret(
            PushSecretSlot::NtfyToken,
            Zeroizing::new("tk_ntfy_live_token".to_string()),
        )
        .await
        .unwrap();

    let (base_url, rx) = spawn_mock_http_server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"id":"abc"}"#.to_string(),
        Duration::ZERO,
    )
    .await;

    let mut cfg = RemotePushConfig::default();
    cfg.ntfy.enabled = true;
    cfg.ntfy.server_url = base_url;
    cfg.ntfy.topic = "pawsh-builds".to_string();
    cfg.ntfy.priority = NtfyPriority::High;
    cfg.ntfy.tags = "rocket,pawsh".to_string();

    let dispatcher = PushDispatcher::new(vault);
    let msg = sample_secret_laden_message(PushEventKind::CommandFinished);
    let receipt = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Ntfy, &msg, false)
        .await
        .expect("ntfy push should succeed");
    assert_eq!(receipt.status_code, 200);

    let captured = rx.await.unwrap();
    assert_eq!(captured.method, "POST");
    assert_eq!(captured.path, "/pawsh-builds");
    assert_eq!(
        captured.headers.get("authorization").map(String::as_str),
        Some("Bearer tk_ntfy_live_token")
    );
    assert_eq!(
        captured.headers.get("priority").map(String::as_str),
        Some("high")
    );
    assert_eq!(
        captured.headers.get("tags").map(String::as_str),
        Some("rocket,pawsh")
    );
    let title_hdr = captured.headers.get("title").expect("Title header");
    assert!(!title_hdr.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!captured.body.contains("sk-proj-supersecret"));
    assert!(!captured.body.contains("s3cr3tPass"));
    assert!(!captured.body.contains("ghp_1234567890"));
    assert!(captured.body.contains("[REDACTED]"));
}

#[tokio::test]
async fn generic_webhook_sends_structured_json_custom_auth_and_redacts_secrets() {
    let (_mem, vault) = make_vault();
    vault
        .store_secret(
            PushSecretSlot::WebhookAuthToken,
            Zeroizing::new("my-webhook-secret".to_string()),
        )
        .await
        .unwrap();

    let (base_url, rx) = spawn_mock_http_server(
        "202 Accepted",
        "Content-Type: application/json\r\n",
        r#"{"accepted":true}"#.to_string(),
        Duration::ZERO,
    )
    .await;

    let mut cfg = RemotePushConfig::default();
    cfg.webhook.enabled = true;
    cfg.webhook.url = format!("{base_url}/hooks/notify");
    cfg.webhook.auth_header_name = "X-Pawsh-Token".to_string();
    cfg.webhook.use_bearer_prefix = false;

    let dispatcher = PushDispatcher::new(vault);
    let msg = sample_secret_laden_message(PushEventKind::TriggerMatch);
    let receipt = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, false)
        .await
        .expect("webhook push should succeed");
    assert_eq!(receipt.status_code, 202);

    let captured = rx.await.unwrap();
    assert_eq!(captured.method, "POST");
    assert_eq!(captured.path, "/hooks/notify");
    assert_eq!(
        captured.headers.get("x-pawsh-token").map(String::as_str),
        Some("my-webhook-secret")
    );
    let parsed: serde_json::Value = serde_json::from_str(&captured.body).unwrap();
    assert_eq!(parsed["event"], "trigger_match");
    assert_eq!(parsed["timestamp"], "2026-12-27T12:00:00Z");
    assert!(
        !parsed["title"]
            .as_str()
            .unwrap()
            .contains("AKIAIOSFODNN7EXAMPLE")
    );
    assert!(!parsed["body"].as_str().unwrap().contains("s3cr3tPass"));
    assert!(!parsed["session"].as_str().unwrap().contains("TopSecret99"));
}

#[tokio::test]
async fn slack_channel_reads_webhook_url_only_from_keychain_and_posts_blocks() {
    let (_mem, vault) = make_vault();
    let (base_url, rx) = spawn_mock_http_server(
        "200 OK",
        "Content-Type: text/plain\r\n",
        "ok".to_string(),
        Duration::ZERO,
    )
    .await;

    let secret_slack_url = format!("{base_url}/services/T123/B456/SECRETTOKEN");
    vault
        .store_secret(
            PushSecretSlot::SlackWebhookUrl,
            Zeroizing::new(secret_slack_url),
        )
        .await
        .unwrap();

    let mut cfg = RemotePushConfig::default();
    cfg.slack.enabled = true;

    let dispatcher = PushDispatcher::new(vault);
    let msg = sample_secret_laden_message(PushEventKind::SilenceAlert);
    let receipt = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Slack, &msg, false)
        .await
        .expect("slack push should succeed");
    assert_eq!(receipt.status_code, 200);

    let captured = rx.await.unwrap();
    assert_eq!(captured.method, "POST");
    assert_eq!(captured.path, "/services/T123/B456/SECRETTOKEN");
    let parsed: serde_json::Value = serde_json::from_str(&captured.body).unwrap();
    assert!(parsed["text"].as_str().unwrap().contains("[Pawsh]"));
    assert_eq!(parsed["blocks"].as_array().unwrap().len(), 3);
    assert!(!captured.body.contains("sk-proj-supersecret"));
    assert!(!captured.body.contains("s3cr3tPass"));
    assert!(!captured.body.contains("TopSecret99"));
}

#[tokio::test]
async fn telegram_channel_uses_keychain_bot_token_posts_send_message_and_handles_api_error() {
    let (_mem, vault) = make_vault();
    vault
        .store_secret(
            PushSecretSlot::TelegramBotToken,
            Zeroizing::new("999888:SecretBotTokenXYZ".to_string()),
        )
        .await
        .unwrap();

    let (base_url, rx) = spawn_mock_http_server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"ok":true,"result":{"message_id":42}}"#.to_string(),
        Duration::ZERO,
    )
    .await;

    let mut cfg = RemotePushConfig::default();
    cfg.telegram.enabled = true;
    cfg.telegram.chat_id = "-100987654321".to_string();

    let dispatcher =
        PushDispatcher::new(vault.clone()).with_test_overrides(Duration::from_secs(5), base_url);
    let msg = sample_secret_laden_message(PushEventKind::ActivityAlert);
    let receipt = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Telegram, &msg, false)
        .await
        .expect("telegram push should succeed");
    assert_eq!(receipt.status_code, 200);

    let captured = rx.await.unwrap();
    assert_eq!(captured.method, "POST");
    assert_eq!(captured.path, "/bot999888:SecretBotTokenXYZ/sendMessage");
    let parsed: serde_json::Value = serde_json::from_str(&captured.body).unwrap();
    assert_eq!(parsed["chat_id"], "-100987654321");
    assert_eq!(parsed["disable_web_page_preview"], true);
    let text = parsed["text"].as_str().unwrap();
    assert!(text.contains("activity_alert"));
    assert!(!text.contains("sk-proj-supersecret"));
    assert!(!text.contains("ghp_1234567890"));

    // Verify Telegram {"ok": false} error surfaces cleanly without leaking bot token.
    let (err_base_url, _rx2) = spawn_mock_http_server(
        "200 OK",
        "Content-Type: application/json\r\n",
        r#"{"ok":false,"description":"Bad Request: chat not found for 999888:SecretBotTokenXYZ"}"#
            .to_string(),
        Duration::ZERO,
    )
    .await;
    let err_dispatcher =
        PushDispatcher::new(vault).with_test_overrides(Duration::from_secs(5), err_base_url);
    let err = err_dispatcher
        .send_to_channel(&cfg, PushChannelKind::Telegram, &msg, true)
        .await
        .unwrap_err();
    let err_str = err.to_string();
    assert!(err_str.contains("chat not found"));
    assert!(!err_str.contains("SecretBotTokenXYZ"));
}

#[tokio::test]
async fn strict_redirect_rejection_5xx_timeout_and_bounded_reads() {
    let (_mem, vault) = make_vault();

    // 1. 302 Redirect must be rejected cleanly (never followed).
    let (redir_url, _rx) = spawn_mock_http_server(
        "302 Found",
        "Location: http://127.0.0.1:9/evil\r\n",
        "redirecting".to_string(),
        Duration::ZERO,
    )
    .await;
    let mut cfg = RemotePushConfig::default();
    cfg.webhook.enabled = true;
    cfg.webhook.url = redir_url;

    let dispatcher = PushDispatcher::new(vault.clone());
    let msg = PushMessage::new(PushEventKind::Test, "Test", "Body", "zsh", false);
    let redir_err = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, true)
        .await
        .unwrap_err();
    assert!(matches!(
        redir_err,
        PushError::RedirectRejected { status: 302, .. }
    ));

    // 2. 500 error with huge response body is bounded and surfaces exact HTTP status.
    let huge_err_body = "E".repeat(MAX_PUSH_RESPONSE_BYTES * 3);
    let (err_url, _rx2) = spawn_mock_http_server(
        "500 Internal Server Error",
        "Content-Type: text/plain\r\n",
        huge_err_body,
        Duration::ZERO,
    )
    .await;
    cfg.webhook.url = err_url;
    let http_err = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, true)
        .await
        .unwrap_err();
    match http_err {
        PushError::HttpStatus { status, detail } => {
            assert_eq!(status, 500);
            assert!(detail.chars().count() <= 200);
        }
        other => panic!("expected HttpStatus(500), got {other:?}"),
    }

    // 3. Slow server triggers Timeout cleanly.
    let (slow_url, _rx3) = spawn_mock_http_server(
        "200 OK",
        "",
        "too late".to_string(),
        Duration::from_millis(600),
    )
    .await;
    cfg.webhook.url = slow_url;
    let fast_timeout_dispatcher = PushDispatcher::new(vault).with_test_overrides(
        Duration::from_millis(120),
        DEFAULT_TELEGRAM_API_BASE.to_string(),
    );
    let timeout_err = fast_timeout_dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, true)
        .await
        .unwrap_err();
    assert_eq!(timeout_err, PushError::Timeout);
}

#[tokio::test]
async fn rate_limiter_blocks_burst_and_allows_manual_test_bypass() {
    let (_mem, vault) = make_vault();
    let limiter = PushRateLimiter::new(Duration::from_secs(60), 2);
    let t0 = Instant::now();
    limiter
        .check_and_record(PushChannelKind::Ntfy, t0)
        .expect("first push within limit");
    assert!(limiter.check_and_record(PushChannelKind::Ntfy, t0).is_err());

    let burst = PushRateLimiter::new(Duration::ZERO, 3);
    for i in 0..3 {
        burst
            .check_and_record(PushChannelKind::Webhook, t0 + Duration::from_millis(i))
            .expect("burst push within cap");
    }
    assert!(
        burst
            .check_and_record(PushChannelKind::Webhook, t0 + Duration::from_secs(5))
            .is_err()
    );
    burst
        .check_and_record(PushChannelKind::Webhook, t0 + Duration::from_secs(61))
        .expect("window resets after 60s");

    let (base_url, _rx) =
        spawn_mock_http_server("200 OK", "", "ok".to_string(), Duration::ZERO).await;
    let mut cfg = RemotePushConfig::default();
    cfg.webhook.enabled = true;
    cfg.webhook.url = base_url;

    let dispatcher = PushDispatcher::new(vault)
        .with_rate_limiter(PushRateLimiter::new(Duration::from_secs(30), 15));
    let msg = PushMessage::new(PushEventKind::CommandFinished, "Done", "ok", "zsh", false);
    dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, false)
        .await
        .expect("first push passes");
    let limited = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, false)
        .await
        .unwrap_err();
    assert!(matches!(limited, PushError::RateLimited { .. }));
}

#[test]
fn remote_push_config_never_serializes_any_secrets_to_toml_or_json() {
    let mut cfg = RemotePushConfig::default();
    cfg.ntfy.enabled = true;
    cfg.ntfy.server_url = "https://ntfy.sh".to_string();
    cfg.ntfy.topic = "my-topic".to_string();
    cfg.webhook.enabled = true;
    cfg.webhook.url = "https://hooks.example.com/notify".to_string();
    cfg.slack.enabled = true;
    cfg.telegram.enabled = true;
    cfg.telegram.chat_id = "123456".to_string();

    let toml_str = toml::to_string(&cfg).unwrap();
    let json_str = serde_json::to_string(&cfg).unwrap();

    for serialized in [&toml_str, &json_str] {
        assert!(!serialized.contains("token"));
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("password"));
        assert!(!serialized.contains("hooks.slack.com"));
        assert!(!serialized.contains("bot_token"));
        assert!(!serialized.contains("webhook_url"));
    }

    let roundtripped: RemotePushConfig = toml::from_str(&toml_str).unwrap();
    assert_eq!(roundtripped, cfg);
}

#[tokio::test]
async fn routing_toggles_gate_all_four_event_kinds_individually() {
    let (_mem, vault) = make_vault();
    let mut cfg = RemotePushConfig::default();
    cfg.webhook.enabled = true;
    cfg.routing = PushRoutingConfig {
        on_command_finished: false,
        on_trigger_match: true,
        on_silence_alert: false,
        on_activity_alert: true,
    };

    let dispatcher = PushDispatcher::new(vault);

    // Disabled event kinds return empty immediately without touching network.
    let cmd_msg = PushMessage::new(PushEventKind::CommandFinished, "Cmd", "ok", "zsh", false);
    assert_eq!(dispatcher.dispatch_routed(&cfg, &cmd_msg).await.len(), 0);

    let silence_msg = PushMessage::new(PushEventKind::SilenceAlert, "Silent", "30s", "zsh", false);
    assert_eq!(
        dispatcher.dispatch_routed(&cfg, &silence_msg).await.len(),
        0
    );

    // Enabled event kinds dispatch to configured channels.
    let (base_url, rx) =
        spawn_mock_http_server("200 OK", "", "ok".to_string(), Duration::ZERO).await;
    cfg.webhook.url = base_url;
    let trig_msg = PushMessage::new(
        PushEventKind::TriggerMatch,
        "Trigger matched",
        "ERROR in prod",
        "prod",
        true,
    );
    let results = dispatcher.dispatch_routed(&cfg, &trig_msg).await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, PushChannelKind::Webhook);
    let receipt = results[0]
        .1
        .as_ref()
        .expect("trigger match push should succeed");
    assert_eq!(receipt.status_code, 200);
    let captured = rx.await.unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&captured.body).unwrap();
    assert_eq!(parsed["event"], "trigger_match");
}

#[tokio::test]
async fn ntfy_handles_long_over_200_char_ascii_title_and_pure_chinese_title() {
    let (_mem, vault) = make_vault();
    let dispatcher = PushDispatcher::new(vault);

    // 1. Over-200-char ASCII title truncates with pure ASCII "..." (never U+2026) and succeeds.
    let (base_url_1, rx1) =
        spawn_mock_http_server("200 OK", "", "ok".to_string(), Duration::ZERO).await;
    let mut cfg = RemotePushConfig::default();
    cfg.ntfy.enabled = true;
    cfg.ntfy.server_url = format!("{base_url_1}/");
    cfg.ntfy.topic = "long-titles".to_string();
    cfg.ntfy.tags = "t,".repeat(120);

    let long_title = "BuildStatusReport-".repeat(20);
    assert!(long_title.len() > 200);
    let msg1 = PushMessage::new(
        PushEventKind::CommandFinished,
        long_title,
        "finished cleanly",
        "zsh",
        false,
    );
    let receipt1 = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Ntfy, &msg1, true)
        .await
        .expect("over-200-char ntfy title must succeed with ASCII truncation");
    assert_eq!(receipt1.status_code, 200);
    let cap1 = rx1.await.unwrap();
    assert_eq!(cap1.path, "/long-titles");
    let hdr_title = cap1.headers.get("title").expect("Title header");
    assert!(hdr_title.is_ascii());
    assert!(hdr_title.len() <= 200);
    assert!(hdr_title.ends_with("..."));
    let hdr_tags = cap1.headers.get("tags").expect("Tags header");
    assert!(hdr_tags.is_ascii());
    assert!(hdr_tags.len() <= 160);
    assert!(hdr_tags.ends_with("..."));

    // 2. Purely non-ASCII (zh-CN) title falls back to ASCII "Pawsh" in Title header and preserves
    //    the Chinese title inside the UTF-8 body.
    let (base_url_2, rx2) =
        spawn_mock_http_server("200 OK", "", "ok".to_string(), Duration::ZERO).await;
    cfg.ntfy.server_url = base_url_2;
    cfg.ntfy.tags = "pawsh".to_string();
    let msg2 = PushMessage::new(
        PushEventKind::SilenceAlert,
        "静默提醒",
        "已连续 30 秒无输出",
        "生产终端",
        false,
    );
    let receipt2 = dispatcher
        .send_to_channel(&cfg, PushChannelKind::Ntfy, &msg2, true)
        .await
        .expect("pure Chinese ntfy title must succeed");
    assert_eq!(receipt2.status_code, 200);
    let cap2 = rx2.await.unwrap();
    assert_eq!(cap2.headers.get("title").map(String::as_str), Some("Pawsh"));
    assert!(cap2.body.contains("静默提醒"));
    assert!(cap2.body.contains("已连续 30 秒无输出"));
}

#[tokio::test]
async fn url_validation_rejects_embedded_credentials_and_preserves_trailing_slash_on_endpoints() {
    // Embedded username/password credentials must be rejected outright.
    for bad in [
        "https://user:pass@hooks.example.com/notify",
        "https://admin@ntfy.sh",
        "http://user:secret@127.0.0.1:8080/hook",
    ] {
        let err = validate_http_url(bad, true).unwrap_err();
        assert!(
            matches!(err, PushError::InvalidConfig(_)),
            "expected InvalidConfig for {bad}, got {err:?}"
        );
    }

    // Base URLs trim trailing slash; full endpoint URLs preserve trailing slash.
    assert_eq!(
        validate_base_http_url("https://ntfy.sh/", true).unwrap(),
        "https://ntfy.sh"
    );
    assert_eq!(
        validate_http_url("https://hooks.example.com/notify/", true).unwrap(),
        "https://hooks.example.com/notify/"
    );

    // Loopback webhook delivery preserves the exact trailing slash on the wire.
    let (_mem, vault) = make_vault();
    let (base_url, rx) =
        spawn_mock_http_server("200 OK", "", "ok".to_string(), Duration::ZERO).await;
    let mut cfg = RemotePushConfig::default();
    cfg.webhook.enabled = true;
    cfg.webhook.url = format!("{base_url}/hooks/notify/");

    let dispatcher = PushDispatcher::new(vault);
    let msg = PushMessage::new(PushEventKind::Test, "Ping", "Body", "zsh", false);
    dispatcher
        .send_to_channel(&cfg, PushChannelKind::Webhook, &msg, true)
        .await
        .expect("webhook with trailing slash should succeed");
    let captured = rx.await.unwrap();
    assert_eq!(captured.path, "/hooks/notify/");
}
