//! Async pure-Rust model-list fetcher (`reqwest` + `rustls` + `ring`) across all 5 BYOK
//! providers with strict response size caps, 10s timeout, and cancellation support.
//!
//! Supported endpoints:
//! - OpenAI & OpenAI-Compatible: `GET /models` (`data[].id`)
//! - Anthropic: `GET /v1/models` (`data[].id`)
//! - Gemini: `GET /v1beta/models` (`models[].name` stripped of `models/`, filtered to `generateContent`)
//! - Ollama: `GET /api/tags` (`models[].name`)

use crate::config::{AiConfig, AiProviderKind};
use crate::providers::{
    AiError, build_streaming_http_client, extract_error_detail, is_loopback_host, validate_base_url,
};
use crate::streaming::StreamCancelToken;
use reqwest::Url;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Default timeout for fetching the provider's model catalog.
pub const MODEL_FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Hard cap on raw HTTP response bytes accepted from a model-list endpoint (2 MiB).
pub const MAX_MODELS_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum number of models retained after deduplication & sorting.
pub const MAX_RETURNED_MODELS: usize = 500;

/// One model entry returned by a provider's model catalog API.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModelInfo {
    /// Model identifier sent verbatim in chat requests (e.g. `gpt-4o-mini`, `gemini-2.5-flash`).
    pub id: String,
    /// Optional human-readable display name when distinct from `id`.
    pub display_name: Option<String>,
}

/// Transport-ready GET request for fetching available models (with redacted `Debug` output).
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedModelsRequest {
    pub url: String,
    pub headers: Vec<(String, Zeroizing<String>)>,
}

impl fmt::Debug for PreparedModelsRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let safe_headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let lower = k.to_ascii_lowercase();
                let masked =
                    if lower.contains("auth") || lower.contains("key") || lower.contains("token") {
                        "[REDACTED]"
                    } else {
                        v.as_str()
                    };
                (k.as_str(), masked)
            })
            .collect();
        f.debug_struct("PreparedModelsRequest")
            .field("url", &self.url)
            .field("headers", &safe_headers)
            .finish()
    }
}

/// Builds the provider-specific `GET` model-list request URL and auth headers without performing
/// any network I/O.
pub fn build_models_request(
    provider: AiProviderKind,
    base_url: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
) -> Result<PreparedModelsRequest, AiError> {
    let base = validate_base_url(base_url, allow_insecure_http)?;
    let non_empty_key = api_key
        .map(|k| k.trim())
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()));

    if provider.requires_api_key() && non_empty_key.is_none() {
        return Err(AiError::MissingApiKey {
            provider: provider.slug(),
        });
    }

    let mut headers: Vec<(String, Zeroizing<String>)> = vec![(
        "accept".to_string(),
        Zeroizing::new("application/json".to_string()),
    )];

    let url = match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            if let Some(key) = non_empty_key {
                headers.push((
                    "authorization".to_string(),
                    Zeroizing::new(format!("Bearer {}", key.as_str())),
                ));
            }
            let root = base
                .strip_suffix("/chat/completions")
                .unwrap_or(&base)
                .trim_end_matches('/');
            if root.ends_with("/models") {
                root.to_string()
            } else {
                format!("{root}/models")
            }
        }
        AiProviderKind::Anthropic => {
            if let Some(key) = non_empty_key {
                headers.push(("x-api-key".to_string(), key));
            }
            headers.push((
                "anthropic-version".to_string(),
                Zeroizing::new("2023-06-01".to_string()),
            ));
            let root = base
                .strip_suffix("/messages")
                .unwrap_or(&base)
                .trim_end_matches('/');
            if root.ends_with("/v1/models") {
                root.to_string()
            } else if root.ends_with("/v1") {
                format!("{root}/models")
            } else {
                format!("{root}/v1/models")
            }
        }
        AiProviderKind::Gemini => {
            if let Some(key) = non_empty_key {
                headers.push(("x-goog-api-key".to_string(), key));
            }
            let root = base.trim_end_matches('/');
            if root.ends_with("/models") {
                root.to_string()
            } else if root.ends_with("/v1beta") || root.ends_with("/v1") {
                format!("{root}/models")
            } else {
                format!("{root}/v1beta/models")
            }
        }
        AiProviderKind::Ollama => {
            let root = base
                .strip_suffix("/api/chat")
                .or_else(|| base.strip_suffix("/api/generate"))
                .unwrap_or(&base)
                .trim_end_matches('/');
            if root.ends_with("/api/tags") {
                root.to_string()
            } else if root.ends_with("/api") {
                format!("{root}/tags")
            } else {
                format!("{root}/api/tags")
            }
        }
    };

    Ok(PreparedModelsRequest { url, headers })
}

/// Parses a provider's model-list HTTP status and JSON body into a deduplicated, sorted list of
/// [`ModelInfo`] items (bounded to [`MAX_RETURNED_MODELS`]).
pub fn parse_models_response(
    provider: AiProviderKind,
    status: u16,
    raw_body: &str,
) -> Result<Vec<ModelInfo>, AiError> {
    if !(200..300).contains(&status) {
        let detail = extract_error_detail(raw_body);
        return Err(AiError::HttpStatus { status, detail });
    }

    let json: Value = serde_json::from_str(raw_body)
        .map_err(|e| AiError::InvalidResponse(format!("malformed models JSON response: {e}")))?;

    let mut dedup: BTreeMap<String, Option<String>> = BTreeMap::new();

    match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            let arr = json
                .get("data")
                .and_then(Value::as_array)
                .or_else(|| json.as_array())
                .ok_or_else(|| {
                    AiError::InvalidResponse(format!(
                        "missing 'data' array in {} models response",
                        provider.slug()
                    ))
                })?;
            for item in arr {
                let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let display = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != id)
                    .map(ToString::to_string);
                dedup.entry(id.to_string()).or_insert(display);
            }
        }
        AiProviderKind::Anthropic => {
            let arr = json.get("data").and_then(Value::as_array).ok_or_else(|| {
                AiError::InvalidResponse(
                    "missing 'data' array in anthropic models response".to_string(),
                )
            })?;
            for item in arr {
                let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let display = item
                    .get("display_name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != id)
                    .map(ToString::to_string);
                dedup.entry(id.to_string()).or_insert(display);
            }
        }
        AiProviderKind::Gemini => {
            let arr = json
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    AiError::InvalidResponse(
                        "missing 'models' array in gemini models response".to_string(),
                    )
                })?;
            for item in arr {
                let supports_generate = item
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_some_and(|methods| {
                        methods
                            .iter()
                            .any(|m| m.as_str() == Some("generateContent"))
                    });
                if !supports_generate {
                    continue;
                }
                let Some(raw_name) = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                if id.is_empty() {
                    continue;
                }
                let display = item
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != id)
                    .map(ToString::to_string);
                dedup.entry(id.to_string()).or_insert(display);
            }
        }
        AiProviderKind::Ollama => {
            let arr = json
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    AiError::InvalidResponse(
                        "missing 'models' array in ollama tags response".to_string(),
                    )
                })?;
            for item in arr {
                let Some(id) = item
                    .get("name")
                    .or_else(|| item.get("model"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                dedup.entry(id.to_string()).or_insert(None);
            }
        }
    }

    Ok(dedup
        .into_iter()
        .take(MAX_RETURNED_MODELS)
        .map(|(id, display_name)| ModelInfo { id, display_name })
        .collect())
}

/// Fetches the active provider's available models asynchronously with a 10s timeout and bounded
/// 2 MiB response size cap. Never blocks the UI thread.
pub async fn fetch_models(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    cancel: &StreamCancelToken,
) -> Result<Vec<ModelInfo>, AiError> {
    fetch_models_with_options(
        config,
        api_key,
        cancel,
        MODEL_FETCH_TIMEOUT,
        MAX_MODELS_RESPONSE_BYTES,
    )
    .await
}

/// Configurable variant of [`fetch_models`] allowing deterministic timeout and size-cap testing.
pub async fn fetch_models_with_options(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    cancel: &StreamCancelToken,
    timeout: Duration,
    max_response_bytes: usize,
) -> Result<Vec<ModelInfo>, AiError> {
    if cancel.is_cancelled() {
        return Err(AiError::Cancelled);
    }

    let profile = config.active_profile();
    let prepared = build_models_request(
        config.provider,
        &profile.base_url,
        api_key,
        config.allow_insecure_http,
    )?;

    let is_loopback = Url::parse(&prepared.url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false);
    let client = build_streaming_http_client(is_loopback)?;

    let deadline = Instant::now() + timeout;
    let mut req = client.get(&prepared.url);
    for (k, v) in &prepared.headers {
        req = req.header(k.as_str(), v.as_str());
    }

    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| AiError::Timeout("timed out fetching models".to_string()))?;

    let mut resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(AiError::Cancelled),
        res = tokio::time::timeout(remaining, req.send()) => {
            match res {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => return Err(AiError::Network(e.to_string())),
                Err(_) => return Err(AiError::Timeout("timed out fetching models".to_string())),
            }
        }
    };

    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let rem = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| AiError::Timeout("timed out reading model list".to_string()))?;

        let chunk_opt = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AiError::Cancelled),
            res = tokio::time::timeout(rem, resp.chunk()) => {
                match res {
                    Ok(Ok(opt)) => opt,
                    Ok(Err(e)) => return Err(AiError::Network(e.to_string())),
                    Err(_) => return Err(AiError::Timeout("timed out reading model list".to_string())),
                }
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > max_response_bytes {
            return Err(AiError::StreamLimitExceeded(format!(
                "model list exceeded maximum size of {max_response_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }

    let raw_body = String::from_utf8_lossy(&buf);
    parse_models_response(config.provider, status, &raw_body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn builds_and_parses_model_lists_for_all_five_providers() {
        let key = Zeroizing::new("sk-models-secret".to_string());

        // 1. OpenAI
        let req = build_models_request(
            AiProviderKind::OpenAi,
            "https://api.openai.com/v1",
            Some(&key),
            false,
        )
        .expect("openai models req");
        assert_eq!(req.url, "https://api.openai.com/v1/models");
        assert!(!format!("{req:?}").contains("sk-models-secret"));
        let models = parse_models_response(
            AiProviderKind::OpenAi,
            200,
            r#"{"data":[{"id":"gpt-4o"},{"id":"gpt-4o-mini"},{"id":"gpt-4o"}]}"#,
        )
        .expect("openai models");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["gpt-4o", "gpt-4o-mini"]
        );

        // 2. OpenAI-Compatible (strips trailing /chat/completions cleanly, optional key on loopback)
        let req = build_models_request(
            AiProviderKind::OpenAiCompatible,
            "http://127.0.0.1:8080/v1/chat/completions",
            None,
            false,
        )
        .expect("compat models req");
        assert_eq!(req.url, "http://127.0.0.1:8080/v1/models");
        let models = parse_models_response(
            AiProviderKind::OpenAiCompatible,
            200,
            r#"{"data":[{"id":"deepseek-reasoner"},{"id":"deepseek-chat"}]}"#,
        )
        .expect("compat models");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["deepseek-chat", "deepseek-reasoner"]
        );

        // 3. Anthropic
        let req = build_models_request(
            AiProviderKind::Anthropic,
            "https://api.anthropic.com",
            Some(&key),
            false,
        )
        .expect("anthropic models req");
        assert_eq!(req.url, "https://api.anthropic.com/v1/models");
        assert!(req.headers.iter().any(|(k, _)| k == "x-api-key"));
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "anthropic-version" && v.as_str() == "2023-06-01")
        );
        let models = parse_models_response(
            AiProviderKind::Anthropic,
            200,
            r#"{"data":[{"id":"claude-sonnet-4-20250514","display_name":"Claude Sonnet 4"}]}"#,
        )
        .expect("anthropic models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "claude-sonnet-4-20250514");
        assert_eq!(models[0].display_name.as_deref(), Some("Claude Sonnet 4"));

        // 4. Gemini (strips `models/` and filters to generateContent-capable models only)
        let req = build_models_request(
            AiProviderKind::Gemini,
            "https://generativelanguage.googleapis.com/v1beta",
            Some(&key),
            false,
        )
        .expect("gemini models req");
        assert_eq!(
            req.url,
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        assert!(!req.url.contains("sk-models-secret"));
        assert!(req.headers.iter().any(|(k, _)| k == "x-goog-api-key"));
        let models = parse_models_response(
            AiProviderKind::Gemini,
            200,
            r#"{"models":[
                {"name":"models/gemini-2.5-flash","displayName":"Gemini 2.5 Flash","supportedGenerationMethods":["generateContent","countTokens"]},
                {"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]},
                {"name":"models/gemini-2.5-pro","supportedGenerationMethods":["generateContent"]}
            ]}"#,
        )
        .expect("gemini models");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["gemini-2.5-flash", "gemini-2.5-pro"]
        );

        // 5. Ollama
        let req = build_models_request(
            AiProviderKind::Ollama,
            "http://127.0.0.1:11434/api/chat",
            None,
            false,
        )
        .expect("ollama tags req");
        assert_eq!(req.url, "http://127.0.0.1:11434/api/tags");
        let models = parse_models_response(
            AiProviderKind::Ollama,
            200,
            r#"{"models":[{"name":"qwen2.5-coder:7b"},{"name":"llama3.2:latest"}]}"#,
        )
        .expect("ollama models");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["llama3.2:latest", "qwen2.5-coder:7b"]
        );

        // Error HTTP status
        let err = parse_models_response(
            AiProviderKind::OpenAi,
            401,
            r#"{"error":{"message":"bad api key"}}"#,
        )
        .expect_err("401 must fail");
        assert!(matches!(err, AiError::HttpStatus { status: 401, .. }));
    }

    #[tokio::test]
    async fn enforces_bounded_response_size_and_timeout_on_loopback_mock() {
        // 1. Oversized model response rejected
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let big = format!(r#"{{"models":[{{"name":"{}"}}]}}"#, "a".repeat(2048));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                big.len(),
                big
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::Ollama,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::Ollama).base_url = format!("http://{addr}");

        let err = fetch_models_with_options(
            &cfg,
            None,
            &StreamCancelToken::new(),
            Duration::from_secs(5),
            256,
        )
        .await
        .expect_err("oversized model list must be rejected");
        assert!(matches!(err, AiError::StreamLimitExceeded(_)));
        srv.await.expect("srv join");

        // 2. Stalled server times out cleanly
        let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind 2");
        let addr2 = listener2.local_addr().expect("addr 2");
        let _srv2 = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener2.accept().await {
                let mut buf = vec![0u8; 2048];
                let _ = sock.read(&mut buf).await;
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });
        cfg.profile_mut(AiProviderKind::Ollama).base_url = format!("http://{addr2}");
        let err = fetch_models_with_options(
            &cfg,
            None,
            &StreamCancelToken::new(),
            Duration::from_millis(120),
            MAX_MODELS_RESPONSE_BYTES,
        )
        .await
        .expect_err("stalled model fetch must time out");
        assert!(matches!(err, AiError::Timeout(_)));
    }
}
