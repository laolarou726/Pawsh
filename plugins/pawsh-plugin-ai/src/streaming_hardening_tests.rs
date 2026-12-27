//! P3.5 Domain 1: Comprehensive provider streaming chunk parser & transport hardening tests
//! across all 5 BYOK providers (`OpenAI`, `Anthropic`, `Gemini`, `OpenAI-Compatible`, `Ollama`).

use crate::config::{AiConfig, AiProviderKind};
use crate::providers::AiError;
use crate::retry::RetryPolicy;
use crate::streaming::{
    StreamCancelToken, StreamDelta, StreamEvent, StreamExecOptions, StreamLimits, StreamTimeouts,
    StreamUsage, execute_chat_stream, execute_chat_stream_with_options,
};
use crate::streaming_parsers::{
    ProviderStreamDecoder, SseEventDecoder, Utf8LineDecoder, parse_non_sse_json_fallback,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zeroize::Zeroizing;

fn decode_with_chunk_sizes(
    provider: AiProviderKind,
    wire: &[u8],
    limits: StreamLimits,
    chunk_size: usize,
) -> Result<Vec<StreamEvent>, AiError> {
    let mut dec = ProviderStreamDecoder::new(provider, limits);
    let mut events = Vec::new();
    for piece in wire.chunks(chunk_size) {
        events.extend(dec.push_bytes(piece)?);
    }
    events.extend(dec.finish()?);
    Ok(events)
}

#[test]
fn openai_sse_handles_bom_crlf_comments_split_utf8_reasoning_variants_and_midstream_errors() {
    // 1. UTF-8 BOM + CRLF + `: ping` keepalive comments + both `reasoning_content` and `reasoning`
    //    + multimodal `delta.content` array + split 3/4-byte UTF-8 CJK/emoji + usage + `[DONE]`.
    let wire = concat!(
        "\u{FEFF}: ping\r\n",
        ": keepalive comment\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"步骤一：检查端口\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\" + verify PID\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"echo こんにちは\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{\"content\":[{\"type\":\"thinking\",\"thinking\":\"inner\"},{\"type\":\"text\",\"text\":\" 🦀🔥\"}]}}]}\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\r\n\r\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":88,\"completion_tokens\":22,\"total_tokens\":110,\"prompt_tokens_details\":{\"cached_tokens\":30},\"completion_tokens_details\":{\"reasoning_tokens\":9}}}\r\n\r\n",
        "data: [DONE]\r\n\r\n"
    );

    // Split across 1-byte AND 2-byte boundaries to stress every UTF-8 byte & CRLF pair!
    for step in [1usize, 2, 3, 7] {
        let events = decode_with_chunk_sizes(
            AiProviderKind::OpenAi,
            wire.as_bytes(),
            StreamLimits::default(),
            step,
        )
        .expect("openai 1..7-byte chunk decode");

        let reasoning: String = events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::Delta(StreamDelta::Reasoning(r)) => Some(r.as_str()),
                _ => None,
            })
            .collect();
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::Delta(StreamDelta::Text(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            reasoning, "步骤一：检查端口 + verify PIDinner",
            "step={step}"
        );
        assert_eq!(text, "echo こんにちは 🦀🔥", "step={step}");
        assert!(events.contains(&StreamEvent::Usage(StreamUsage {
            input: Some(88),
            output: Some(22),
            reasoning: Some(9),
            cached_input: Some(30),
            total: Some(110),
        })));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, StreamEvent::Done { .. }))
                .count(),
            1,
            "exactly one Done event must be emitted"
        );
    }

    // 2. Mid-stream OpenAI JSON error frame (object error AND plain string error)
    let err_obj_wire = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"Server overloaded mid-stream\",\"type\":\"server_error\"}}\n\n"
    );
    let events = decode_with_chunk_sizes(
        AiProviderKind::OpenAi,
        err_obj_wire.as_bytes(),
        StreamLimits::default(),
        5,
    )
    .expect("mid-stream error emits StreamEvent::Error");
    assert!(events.contains(&StreamEvent::Delta(StreamDelta::Text(
        "partial".to_string()
    ))));
    assert!(events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(AiError::InvalidResponse(msg)) if msg == "Server overloaded mid-stream"
    )));

    let err_str_wire = "data: {\"error\":\"quota exhausted\"}\n\n";
    let str_events = decode_with_chunk_sizes(
        AiProviderKind::OpenAi,
        err_str_wire.as_bytes(),
        StreamLimits::default(),
        4,
    )
    .expect("string error frame");
    assert!(str_events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(AiError::InvalidResponse(msg)) if msg == "quota exhausted"
    )));
}

#[test]
fn sse_and_line_decoders_enforce_bounds_and_reject_malformed_json_frames() {
    // 1. Oversized single line without newline rejected mid-chunk before unbounded growth
    let mut line_dec = Utf8LineDecoder::new(128);
    let err = line_dec
        .push_bytes(&[b'a'; 129])
        .expect_err("line > 128 bytes must fail");
    assert!(matches!(err, AiError::StreamLimitExceeded(_)));

    // 2. Exact boundary line (128 bytes + \r\n split across chunks) succeeds cleanly
    let mut exact_dec = Utf8LineDecoder::new(128);
    let mut exact = vec![b'z'; 128];
    exact.extend_from_slice(b"\r\nnext");
    let mut got = Vec::new();
    for b in exact.chunks(1) {
        got.extend(exact_dec.push_bytes(b).expect("within limit"));
    }
    if let Some(tail) = exact_dec.finish() {
        got.push(tail);
    }
    assert_eq!(got, vec!["z".repeat(128), "next".to_string()]);

    // 3. Multi-line SSE `data:` frame joining + comment skipping + oversized event cap
    let mut sse = SseEventDecoder::new(StreamLimits {
        line: 128,
        event: 256,
        response: 1024,
    });
    let frames = sse
        .push_bytes(b": ping\nid: 99\nretry: 1000\nevent: update\ndata: line1\ndata: line2\n\n")
        .expect("multi-line sse");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].event.as_deref(), Some("update"));
    assert_eq!(frames[0].data, "line1\nline2");

    // 4. Malformed JSON inside SSE `data:` surfaces AiError::InvalidResponse cleanly
    let mut bad_dec = ProviderStreamDecoder::new(AiProviderKind::OpenAi, StreamLimits::default());
    let bad = bad_dec
        .push_bytes(b"data: {not-json}\n\n")
        .expect_err("malformed json must error");
    assert!(matches!(bad, AiError::InvalidResponse(_)));
}

#[test]
fn anthropic_sse_handles_full_lifecycle_signature_delta_ping_cache_read_merge_and_overloaded() {
    let wire = concat!(
        "event: message_start\r\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":120,\"cache_creation_input_tokens\":30}}}\r\n\r\n",
        "event: ping\r\n",
        "data: {\"type\":\"ping\"}\r\n\r\n",
        "event: content_block_start\r\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"Start \"}}\r\n\r\n",
        "event: content_block_delta\r\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"analyzing\"}}\r\n\r\n",
        "event: content_block_delta\r\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"EqQBCgIYAhIM...\"}}\r\n\r\n",
        "event: content_block_stop\r\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\r\n\r\n",
        "event: content_block_start\r\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"git \"}}\r\n\r\n",
        "event: content_block_delta\r\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"status\"}}\r\n\r\n",
        "event: content_block_stop\r\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\r\n\r\n",
        "event: message_delta\r\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":45,\"cache_read_input_tokens\":80}}\r\n\r\n",
        "event: message_stop\r\n",
        "data: {\"type\":\"message_stop\"}\r\n\r\n"
    );

    let events = decode_with_chunk_sizes(
        AiProviderKind::Anthropic,
        wire.as_bytes(),
        StreamLimits::default(),
        3,
    )
    .expect("anthropic full lifecycle");

    let reasoning: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(StreamDelta::Reasoning(r)) => Some(r.as_str()),
            _ => None,
        })
        .collect();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(StreamDelta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "Start analyzing");
    assert_eq!(text, "git status");
    assert!(
        !text.contains("EqQBCgIYAhIM") && !reasoning.contains("EqQBCgIYAhIM"),
        "signature_delta must be ignored without leaking into visible or reasoning text"
    );

    // Merging message_start + message_delta usage MUST preserve input_tokens(120) +
    // cache_creation(30) + cache_read(80) = 230 total input, cached_input = 80, output = 45, total = 275!
    let mut merged = StreamUsage::default();
    for ev in &events {
        if let StreamEvent::Usage(u) = ev {
            merged.merge_from(u);
        }
    }
    assert_eq!(
        merged,
        StreamUsage {
            input: Some(230),
            output: Some(45),
            reasoning: None,
            cached_input: Some(80),
            total: Some(275),
        }
    );
    assert!(events.contains(&StreamEvent::Done {
        finish_reason: Some("end_turn".to_string())
    }));

    // Anthropic overloaded_error SSE frame surfaces exact error type & message
    let err_wire = concat!(
        "event: error\n",
        "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded right now\"}}\n\n"
    );
    let err_events = decode_with_chunk_sizes(
        AiProviderKind::Anthropic,
        err_wire.as_bytes(),
        StreamLimits::default(),
        5,
    )
    .expect("anthropic error decode");
    assert!(err_events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(AiError::InvalidResponse(m))
            if m.contains("overloaded_error") && m.contains("Overloaded right now")
    )));
}

#[test]
fn gemini_sse_decodes_thought_text_cached_usage_safety_block_and_error_envelope() {
    // 1. Normal thought + text + full usageMetadata including cachedContentTokenCount
    let wire = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"Checking logs\"},{\"text\":\"tail -n 50\"}]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\" /var/log/syslog\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":200,\"candidatesTokenCount\":40,\"thoughtsTokenCount\":15,\"cachedContentTokenCount\":120,\"totalTokenCount\":255}}\n\n"
    );
    let events = decode_with_chunk_sizes(
        AiProviderKind::Gemini,
        wire.as_bytes(),
        StreamLimits::default(),
        4,
    )
    .expect("gemini full sse");
    assert!(events.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
        "Checking logs".to_string()
    ))));
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(StreamDelta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "tail -n 50 /var/log/syslog");
    assert!(events.contains(&StreamEvent::Usage(StreamUsage {
        input: Some(200),
        output: Some(40),
        reasoning: Some(15),
        cached_input: Some(120),
        total: Some(255),
    })));
    assert!(events.contains(&StreamEvent::Done {
        finish_reason: Some("STOP".to_string())
    }));

    // 2. Safety-blocked candidate (`finishReason: "SAFETY"`) with no content parts
    let safety_wire = "data: {\"candidates\":[{\"finishReason\":\"SAFETY\",\"safetyRatings\":[{\"category\":\"HARM_CATEGORY_DANGEROUS_CONTENT\",\"probability\":\"HIGH\"}]}],\"usageMetadata\":{\"promptTokenCount\":25,\"totalTokenCount\":25}}\n\n";
    let safety_events = decode_with_chunk_sizes(
        AiProviderKind::Gemini,
        safety_wire.as_bytes(),
        StreamLimits::default(),
        6,
    )
    .expect("gemini safety candidate");
    assert!(
        !safety_events
            .iter()
            .any(|e| matches!(e, StreamEvent::Delta(_))),
        "safety-blocked candidate with no parts must emit no deltas"
    );
    assert!(safety_events.contains(&StreamEvent::Done {
        finish_reason: Some("SAFETY".to_string())
    }));

    // 3. Prompt-level blockReason fallback (`promptFeedback.blockReason: "SAFETY"`)
    let prompt_block = "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}\n\n";
    let pb_events = decode_with_chunk_sizes(
        AiProviderKind::Gemini,
        prompt_block.as_bytes(),
        StreamLimits::default(),
        8,
    )
    .expect("gemini prompt block");
    assert!(pb_events.contains(&StreamEvent::Done {
        finish_reason: Some("SAFETY".to_string())
    }));

    // 4. Gemini error envelope inside SSE stream
    let err_wire = "data: {\"error\":{\"code\":429,\"message\":\"Resource has been exhausted\",\"status\":\"RESOURCE_EXHAUSTED\"}}\n\n";
    let err_events = decode_with_chunk_sizes(
        AiProviderKind::Gemini,
        err_wire.as_bytes(),
        StreamLimits::default(),
        7,
    )
    .expect("gemini error envelope");
    assert!(err_events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(AiError::InvalidResponse(m)) if m == "Resource has been exhausted"
    )));
}

#[test]
fn ollama_ndjson_handles_split_chunks_thinking_content_done_usage_and_midstream_error() {
    // 1. Multi-line NDJSON with partial chunks split every byte + trailing line without newline
    let wire = concat!(
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"检查\"},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"内存\"},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"free -h\"},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":77,\"eval_count\":19}"
    );
    let events = decode_with_chunk_sizes(
        AiProviderKind::Ollama,
        wire.as_bytes(),
        StreamLimits::default(),
        1,
    )
    .expect("ollama 1-byte ndjson");

    let reasoning: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(StreamDelta::Reasoning(r)) => Some(r.as_str()),
            _ => None,
        })
        .collect();
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(StreamDelta::Text(t)) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "检查内存");
    assert_eq!(text, "free -h");
    assert!(events.contains(&StreamEvent::Usage(StreamUsage {
        input: Some(77),
        output: Some(19),
        reasoning: None,
        cached_input: None,
        total: Some(96),
    })));
    assert!(events.contains(&StreamEvent::Done {
        finish_reason: Some("stop".to_string())
    }));

    // 2. Mid-stream Ollama error object (`{"error": "..."}`) after partial deltas
    let err_wire = concat!(
        "{\"message\":{\"role\":\"assistant\",\"content\":\"partial\"},\"done\":false}\n",
        "{\"error\":\"model runner has unexpectedly stopped\"}\n"
    );
    let err_events = decode_with_chunk_sizes(
        AiProviderKind::Ollama,
        err_wire.as_bytes(),
        StreamLimits::default(),
        5,
    )
    .expect("ollama mid-stream error");
    assert!(err_events.contains(&StreamEvent::Delta(StreamDelta::Text(
        "partial".to_string()
    ))));
    assert!(err_events.iter().any(|e| matches!(
        e,
        StreamEvent::Error(AiError::InvalidResponse(m))
            if m == "model runner has unexpectedly stopped"
    )));
}

#[tokio::test]
async fn openai_compatible_streams_byte_by_byte_think_tags_and_preserves_unclosed_think_on_cancel()
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        // Connection 1: DeepSeek/QwQ inline `<think>...</think>` split character-by-character across SSE frames!
        {
            let (mut sock, _) = listener.accept().await.expect("accept 1");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("head 1");
            let full = "<think>do not run rm -rf /; check disk</think>df -h";
            for ch in full.chars() {
                let mut tmp = [0u8; 4];
                let s = ch.encode_utf8(&mut tmp);
                let frame = format!(
                    "data: {}\n\n",
                    serde_json::json!({ "choices": [{ "delta": { "content": s } }] })
                );
                sock.write_all(frame.as_bytes()).await.expect("write char");
            }
            sock.write_all(b"data: [DONE]\n\n")
                .await
                .expect("write done");
            let _ = sock.flush().await;
        }

        // Connection 2: Unclosed `<think>` stream stalled while user cancels mid-tag (`</th`)
        {
            let (mut sock, _) = listener.accept().await.expect("accept 2");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                .await;
            let _ = sock
                .write_all(
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"<think>secret chain </th\"}}]}\n\n",
                )
                .await;
            let _ = sock.flush().await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

    // Test 1: char-by-char inline `<think>` separates cleanly with zero leakage into visible text
    let cancel1 = StreamCancelToken::new();
    let res1 = execute_chat_stream(&cfg, None, "sys", "disk", &cancel1, |_| {})
        .await
        .expect("char-by-char stream");
    assert_eq!(res1.reasoning, "do not run rm -rf /; check disk");
    assert_eq!(res1.text, "df -h");
    assert!(!res1.text.contains("rm -rf"));

    // Test 2: cancelling during unclosed `<think>... </th` flushes partial tag into reasoning, NEVER visible!
    let cancel2 = StreamCancelToken::new();
    let cancel_bg = cancel2.clone();
    let res2 = execute_chat_stream(&cfg, None, "sys", "disk", &cancel2, move |ev| {
        if matches!(ev, StreamEvent::Delta(StreamDelta::Reasoning(_))) {
            cancel_bg.cancel();
        }
    })
    .await
    .expect("cancelled unclosed think");
    assert!(res2.cancelled);
    assert_eq!(
        res2.text, "",
        "unclosed <think> on cancel MUST NEVER leak into visible text"
    );
    assert_eq!(res2.reasoning, "secret chain </th");

    server.abort();
}

#[tokio::test]
async fn openai_compatible_stream_options_422_retries_while_unrelated_400_fails_without_retry() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");
    let req_count = Arc::new(AtomicUsize::new(0));
    let req_count_srv = Arc::clone(&req_count);

    let server = tokio::spawn(async move {
        // Scenario A: 422 extra_forbidden on stream_options -> retries cleanly and returns SSE
        {
            let (mut s1, _) = listener.accept().await.expect("accept a1");
            req_count_srv.fetch_add(1, Ordering::AcqRel);
            let mut b = vec![0u8; 4096];
            let n = s1.read(&mut b).await.expect("read a1");
            assert!(String::from_utf8_lossy(&b[..n]).contains("stream_options"));
            let err = r#"{"error":{"message":"extra_forbidden: stream_options"}}"#;
            let resp = format!(
                "HTTP/1.1 422 Unprocessable Entity\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err.len(),
                err
            );
            s1.write_all(resp.as_bytes()).await.expect("write 422");
        }
        {
            let (mut s2, _) = listener.accept().await.expect("accept a2");
            req_count_srv.fetch_add(1, Ordering::AcqRel);
            let mut b = vec![0u8; 4096];
            let n = s2.read(&mut b).await.expect("read a2");
            assert!(!String::from_utf8_lossy(&b[..n]).contains("stream_options"));
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"whoami\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse.len(),
                sse
            );
            s2.write_all(resp.as_bytes()).await.expect("write 200");
        }
        // Scenario B: unrelated HTTP 400 (model not found) -> MUST NOT retry!
        {
            let (mut s3, _) = listener.accept().await.expect("accept b1");
            req_count_srv.fetch_add(1, Ordering::AcqRel);
            let mut b = vec![0u8; 4096];
            let _ = s3.read(&mut b).await;
            let err = r#"{"error":{"message":"model 'missing-model' does not exist"}}"#;
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err.len(),
                err
            );
            s3.write_all(resp.as_bytes()).await.expect("write 400");
        }
    });

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAiCompatible,
        max_retries: 0,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");
    let cancel = StreamCancelToken::new();

    let ok = execute_chat_stream(&cfg, None, "sys", "usr", &cancel, |_| {})
        .await
        .expect("422 stream_options fallback succeeds");
    assert_eq!(ok.text, "whoami");
    assert_eq!(req_count.load(Ordering::Acquire), 2);

    let err = execute_chat_stream(&cfg, None, "sys", "usr", &cancel, |_| {})
        .await
        .expect_err("unrelated 400 must fail immediately");
    assert!(matches!(
        err,
        AiError::HttpStatus { status: 400, ref detail } if detail.contains("missing-model")
    ));
    assert_eq!(req_count.load(Ordering::Acquire), 3);

    server.await.expect("server join");
}

#[tokio::test]
async fn loopback_midstream_errors_abort_cleanly_for_openai_anthropic_gemini_and_ollama() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let cases = [
            (
                "text/event-stream",
                "data: {\"error\":{\"message\":\"openai mid-stream failure\"}}\n\n",
            ),
            (
                "text/event-stream",
                "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"anthropic busy\"}}\n\n",
            ),
            (
                "text/event-stream",
                "data: {\"error\":{\"code\":503,\"message\":\"gemini overloaded\"}}\n\n",
            ),
            (
                "application/x-ndjson",
                "{\"message\":{\"role\":\"assistant\",\"content\":\"hi\"},\"done\":false}\n{\"error\":\"ollama gpu oom\"}\n",
            ),
        ];
        for (ct, body) in cases {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
        }
    });

    let key = Zeroizing::new("sk-midstream-err-key".to_string());
    let cancel = StreamCancelToken::new();
    let opts = StreamExecOptions {
        limits: StreamLimits::default(),
        timeouts: StreamTimeouts {
            overall: Duration::from_secs(5),
            chunk_idle: Duration::from_secs(2),
        },
        retry: RetryPolicy {
            max_retries: 0,
            ..RetryPolicy::default()
        },
    };

    let expected = [
        (
            AiProviderKind::OpenAi,
            format!("http://{addr}/v1"),
            Some(&key),
            "openai mid-stream failure",
        ),
        (
            AiProviderKind::Anthropic,
            format!("http://{addr}"),
            Some(&key),
            "anthropic busy",
        ),
        (
            AiProviderKind::Gemini,
            format!("http://{addr}/v1beta"),
            Some(&key),
            "gemini overloaded",
        ),
        (
            AiProviderKind::Ollama,
            format!("http://{addr}"),
            None,
            "ollama gpu oom",
        ),
    ];

    for (provider, url, api_key, needle) in expected {
        let mut cfg = AiConfig {
            provider,
            ..AiConfig::default()
        };
        cfg.profile_mut(provider).base_url = url;
        let mut saw_error_event = false;
        let err =
            execute_chat_stream_with_options(&cfg, api_key, "sys", "usr", &cancel, opts, |ev| {
                if matches!(ev, StreamEvent::Error(_)) {
                    saw_error_event = true;
                }
            })
            .await
            .expect_err("mid-stream error must return Err");
        assert!(
            saw_error_event,
            "callback must see StreamEvent::Error for {provider:?}"
        );
        assert!(
            matches!(err, AiError::InvalidResponse(ref msg) if msg.contains(needle)),
            "provider={provider:?} got err={err:?}, expected needle={needle}"
        );
    }

    server.await.expect("server join");
}

#[test]
fn non_sse_json_fallback_handles_all_providers_and_error_envelopes() {
    // Anthropic JSON fallback preserves thinking + text + cached usage
    let ant = parse_non_sse_json_fallback(
        AiProviderKind::Anthropic,
        r#"{"content":[{"type":"thinking","thinking":"plan"},{"type":"text","text":"ls"}],"stop_reason":"end_turn","usage":{"input_tokens":50,"cache_read_input_tokens":20,"output_tokens":5}}"#,
    )
    .expect("anthropic fallback");
    assert!(ant.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
        "plan".to_string()
    ))));
    assert!(ant.contains(&StreamEvent::Delta(StreamDelta::Text("ls".to_string()))));
    assert!(ant.contains(&StreamEvent::Usage(StreamUsage {
        input: Some(70),
        output: Some(5),
        reasoning: None,
        cached_input: Some(20),
        total: Some(75),
    })));

    // Gemini JSON fallback preserves SAFETY finishReason + thought separation
    let gem = parse_non_sse_json_fallback(
        AiProviderKind::Gemini,
        r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"hmm"},{"text":"ok"}]},"finishReason":"SAFETY"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":2,"thoughtsTokenCount":3,"cachedContentTokenCount":4,"totalTokenCount":15}}"#,
    )
    .expect("gemini fallback");
    assert!(gem.contains(&StreamEvent::Delta(StreamDelta::Reasoning(
        "hmm".to_string()
    ))));
    assert!(gem.contains(&StreamEvent::Delta(StreamDelta::Text("ok".to_string()))));
    assert!(gem.contains(&StreamEvent::Done {
        finish_reason: Some("SAFETY".to_string())
    }));

    // Error envelope inside JSON fallback returns clean Err without quoted string artifacts
    let err = parse_non_sse_json_fallback(
        AiProviderKind::OpenAiCompatible,
        r#"{"error":"upstream gateway rejected request"}"#,
    )
    .expect_err("error json fallback");
    assert_eq!(
        err,
        AiError::InvalidResponse("upstream gateway rejected request".to_string())
    );
}

#[tokio::test]
async fn loopback_tcp_reassembles_split_utf8_crlf_chunks_and_gemini_safety_cutoff() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let srv = tokio::spawn(async move {
        // Conn 1: OpenAI SSE splitting a 4-byte emoji + 3-byte CJK across separate TCP writes + CRLF
        {
            let (mut sock, _) = listener.accept().await.expect("accept 1");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = concat!(
                ": ping\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"日志🚀完成\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
                "data: [DONE]\r\n\r\n"
            );
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("hdr 1");
            for chunk in body.as_bytes().chunks(2) {
                sock.write_all(chunk).await.expect("write 2b");
                let _ = sock.flush().await;
            }
        }
        // Conn 2: Gemini SSE with `finishReason: "SAFETY"` and cached token count
        {
            let (mut sock, _) = listener.accept().await.expect("accept 2");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = "data: {\"candidates\":[{\"finishReason\":\"SAFETY\"}],\"usageMetadata\":{\"promptTokenCount\":40,\"cachedContentTokenCount\":15,\"totalTokenCount\":40}}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.expect("write 2");
        }
    });

    let key = Zeroizing::new("sk-tcp-test".to_string());
    let cancel = StreamCancelToken::new();

    let mut cfg = AiConfig {
        provider: AiProviderKind::OpenAi,
        ..AiConfig::default()
    };
    cfg.profile_mut(AiProviderKind::OpenAi).base_url = format!("http://{addr}/v1");
    let oai = execute_chat_stream(&cfg, Some(&key), "sys", "usr", &cancel, |_| {})
        .await
        .expect("split utf8 tcp");
    assert_eq!(oai.text, "日志🚀完成");
    assert_eq!(oai.finish_reason.as_deref(), Some("stop"));

    cfg.provider = AiProviderKind::Gemini;
    cfg.profile_mut(AiProviderKind::Gemini).base_url = format!("http://{addr}/v1beta");
    let gem = execute_chat_stream(&cfg, Some(&key), "sys", "usr", &cancel, |_| {})
        .await
        .expect("gemini safety tcp");
    assert_eq!(gem.text, "");
    assert_eq!(gem.finish_reason.as_deref(), Some("SAFETY"));
    assert_eq!(gem.usage.and_then(|u| u.cached_input), Some(15));

    srv.await.expect("srv join");
}
