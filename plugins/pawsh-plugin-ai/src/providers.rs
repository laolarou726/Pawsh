//! Pure-Rust provider-agnostic BYOK HTTP client (`reqwest` + `rustls` + `ring`) supporting:
//! 1. **OpenAI** (`/chat/completions`)
//! 2. **Anthropic** (Messages API `/v1/messages`)
//! 3. **Google Gemini** (`generateContent` API `/models/{model}:generateContent`)
//! 4. **OpenAI-Compatible Custom Endpoint** (`/chat/completions`)
//! 5. **Local Ollama** (`/api/chat`, no API key required)
//!
//! Request formatting and response parsing are pure functions so all 5 providers are
//! deterministically unit-tested offline.

use crate::config::{
    AiConfig, AiProviderKind, DEFAULT_MAX_TOKENS, DEFAULT_TEMPERATURE, EnvironmentTier,
    MAX_MAX_TOKENS, MIN_MAX_TOKENS, ProviderProfileConfig,
};
use crate::retry::{
    RetryPolicy, is_retryable_status, is_retryable_transport_error, next_jitter_seed,
    sleep_with_cancel,
};
use crate::safety::AiCommandProposal;
use crate::streaming::{
    MAX_STREAM_RESPONSE_BYTES, StreamCancelToken, StreamUsage, read_bounded_body,
};
use crate::streaming_parsers::extract_response_usage;
pub use crate::thinking::strip_reasoning_blocks;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::sync::Once;
use std::time::{Duration, Instant, SystemTime};
use thiserror::Error;
use zeroize::Zeroizing;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

/// Errors returned by AI provider calls, config validation, or response parsing.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum AiError {
    #[error("AI assistant plugin is currently disabled")]
    PluginDisabled,
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error(
        "API key required for {provider}: store one in OS Keychain via Preferences -> AI Assistant"
    )]
    MissingApiKey { provider: &'static str },
    #[error("credential store error: {0}")]
    Credential(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("provider HTTP error ({status}): {detail}")]
    HttpStatus { status: u16, detail: String },
    #[error("invalid provider response: {0}")]
    InvalidResponse(String),
    #[error("request timed out: {0}")]
    Timeout(String),
    #[error("stream limit exceeded: {0}")]
    StreamLimitExceeded(String),
    #[error("request cancelled")]
    Cancelled,
}

/// Pure, transport-ready HTTP request description produced by [`build_chat_request`].
///
/// Implements a redacted `Debug` formatter so API keys in headers are NEVER leaked to logs.
#[derive(Clone, PartialEq, Eq)]
pub struct PreparedHttpRequest {
    pub url: String,
    pub headers: Vec<(String, Zeroizing<String>)>,
    pub body: Value,
}

impl fmt::Debug for PreparedHttpRequest {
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
        f.debug_struct("PreparedHttpRequest")
            .field("url", &self.url)
            .field("headers", &safe_headers)
            .field("body", &self.body)
            .finish()
    }
}

/// Structured diagnosis & fix suggestion produced for a failed OSC 133 command block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedCommandDiagnosis {
    pub failed_command: String,
    pub exit_code: i32,
    pub diagnosis: String,
    /// Optional preview-only fix command (`auto_execute` is ALWAYS `false`).
    pub suggested_fix: Option<AiCommandProposal>,
}

/// Structured summary produced by `pawsh.ai.summarize_output`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSummary {
    pub summary: String,
    #[serde(default)]
    pub root_causes: Vec<String>,
    #[serde(default)]
    pub key_metrics: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
}

/// Installs `rustls`'s pure-Rust `ring` crypto provider once before creating any `reqwest::Client`.
#[allow(
    deprecated,
    reason = "rustls ring default provider installation may emit deprecation warnings across rustls versions"
)]
pub fn ensure_rustls_ring_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Lazily builds a pure-Rust `reqwest::Client` using `rustls` + `ring`.
pub fn build_http_client(timeout_secs: u64) -> Result<Client, AiError> {
    build_http_client_inner(timeout_secs, false)
}

fn build_http_client_inner(timeout_secs: u64, bypass_proxy: bool) -> Result<Client, AiError> {
    ensure_rustls_ring_provider();
    let mut builder = Client::builder()
        .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(timeout_secs.clamp(5, 180)));
    if bypass_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| AiError::Network(e.to_string()))
}

/// Builds a pure-Rust `reqwest::Client` configured for incremental streaming (connect timeout
/// only; per-chunk idle timeout and overall deadline are enforced by `streaming.rs`).
pub(crate) fn build_streaming_http_client(bypass_proxy: bool) -> Result<Client, AiError> {
    ensure_rustls_ring_provider();
    let mut builder = Client::builder()
        .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15));
    if bypass_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| AiError::Network(e.to_string()))
}

#[inline]
pub fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Validates and normalizes an endpoint base URL (requiring HTTPS except loopback or opt-in LAN HTTP).
pub fn validate_base_url(raw: &str, allow_insecure_http: bool) -> Result<String, AiError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AiError::InvalidConfig(
            "endpoint base URL must not be empty".to_string(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AiError::InvalidConfig(
            "endpoint base URL contains control characters".to_string(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| AiError::InvalidConfig(format!("invalid URL '{trimmed}': {e}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| AiError::InvalidConfig("endpoint URL is missing a host".to_string()))?;
    match parsed.scheme() {
        "https" => Ok(trimmed.to_string()),
        "http" if is_loopback_host(host) || allow_insecure_http => Ok(trimmed.to_string()),
        "http" => Err(AiError::InvalidConfig(
            "HTTPS is required for non-loopback endpoints.".to_string(),
        )),
        other => Err(AiError::InvalidConfig(format!(
            "unsupported URL scheme '{other}'"
        ))),
    }
}

/// Returns `true` for reasoning-only OpenAI models (`o1*`, `o3*`, `o4*`) whose API rejects
/// custom `temperature` values and uses `max_completion_tokens` instead of `max_tokens`.
pub fn model_omits_temperature(provider: AiProviderKind, model: &str) -> bool {
    if !matches!(provider, AiProviderKind::OpenAi) {
        return false;
    }
    let lower = model.trim().to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    matches!(name, "o1" | "o3" | "o4")
        || name.starts_with("o1-")
        || name.starts_with("o3-")
        || name.starts_with("o4-")
}

fn clean_temperature_f64(temp: f32, max_temp: f32) -> f64 {
    let clamped = if temp.is_finite() {
        f64::from(temp).clamp(0.0, f64::from(max_temp))
    } else {
        f64::from(DEFAULT_TEMPERATURE)
    };
    (clamped * 100.0).round() / 100.0
}

/// Builds the exact provider-specific non-streaming HTTP request URL, auth headers, and JSON body
/// for any of the 5 supported BYOK providers (using default `max_tokens` & `temperature`).
pub fn build_chat_request(
    provider: AiProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<PreparedHttpRequest, AiError> {
    let profile = ProviderProfileConfig {
        base_url: base_url.to_string(),
        model: model.to_string(),
        max_tokens: DEFAULT_MAX_TOKENS,
        temperature: DEFAULT_TEMPERATURE,
    };
    build_chat_request_for_profile(
        provider,
        &profile,
        api_key,
        allow_insecure_http,
        system_prompt,
        user_prompt,
    )
}

/// Builds a non-streaming HTTP request honoring per-provider `max_tokens` and `temperature`.
pub fn build_chat_request_for_profile(
    provider: AiProviderKind,
    profile: &ProviderProfileConfig,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<PreparedHttpRequest, AiError> {
    build_chat_request_with_options(
        &ChatRequestSpec {
            provider,
            base_url: &profile.base_url,
            model: &profile.model,
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            api_key,
            allow_insecure_http,
            system_prompt,
            user_prompt,
        },
        false,
        false,
    )
}

/// Builds the exact provider-specific streaming HTTP request (`"stream": true` / `:streamGenerateContent?alt=sse`)
/// for any of the 5 supported BYOK providers (using default `max_tokens` & `temperature`).
pub fn build_streaming_chat_request(
    provider: AiProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<PreparedHttpRequest, AiError> {
    let profile = ProviderProfileConfig {
        base_url: base_url.to_string(),
        model: model.to_string(),
        max_tokens: DEFAULT_MAX_TOKENS,
        temperature: DEFAULT_TEMPERATURE,
    };
    build_streaming_chat_request_for_profile(
        provider,
        &profile,
        api_key,
        allow_insecure_http,
        system_prompt,
        user_prompt,
    )
}

/// Builds a streaming HTTP request honoring per-provider `max_tokens` and `temperature`.
pub fn build_streaming_chat_request_for_profile(
    provider: AiProviderKind,
    profile: &ProviderProfileConfig,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<PreparedHttpRequest, AiError> {
    let include_stream_options = matches!(
        provider,
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible
    );
    build_chat_request_with_options(
        &ChatRequestSpec {
            provider,
            base_url: &profile.base_url,
            model: &profile.model,
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            api_key,
            allow_insecure_http,
            system_prompt,
            user_prompt,
        },
        true,
        include_stream_options,
    )
}

pub(crate) struct ChatRequestSpec<'a> {
    pub provider: AiProviderKind,
    pub base_url: &'a str,
    pub model: &'a str,
    pub max_tokens: u32,
    pub temperature: f32,
    pub api_key: Option<&'a Zeroizing<String>>,
    pub allow_insecure_http: bool,
    pub system_prompt: &'a str,
    pub user_prompt: &'a str,
}

pub(crate) fn build_chat_request_with_options(
    spec: &ChatRequestSpec<'_>,
    stream: bool,
    include_stream_options: bool,
) -> Result<PreparedHttpRequest, AiError> {
    let provider = spec.provider;
    let system_prompt = spec.system_prompt;
    let user_prompt = spec.user_prompt;
    let base = validate_base_url(spec.base_url, spec.allow_insecure_http)?;
    let model = spec.model.trim();
    if model.is_empty() {
        return Err(AiError::InvalidConfig(
            "model name must not be empty".to_string(),
        ));
    }
    let max_tokens = spec.max_tokens.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS);
    let temp_val = clean_temperature_f64(spec.temperature, provider.max_temperature());

    let non_empty_key = spec
        .api_key
        .map(|k| k.trim())
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()));

    if provider.requires_api_key() && non_empty_key.is_none() {
        return Err(AiError::MissingApiKey {
            provider: provider.slug(),
        });
    }

    let mut headers: Vec<(String, Zeroizing<String>)> = vec![(
        "content-type".to_string(),
        Zeroizing::new("application/json".to_string()),
    )];

    match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            let url = if base.ends_with("/chat/completions") {
                base
            } else {
                format!("{base}/chat/completions")
            };
            if stream {
                headers.push((
                    "accept".to_string(),
                    Zeroizing::new("text/event-stream".to_string()),
                ));
            }
            if let Some(key) = non_empty_key {
                headers.push((
                    "authorization".to_string(),
                    Zeroizing::new(format!("Bearer {}", key.as_str())),
                ));
            }
            let omit_temp = model_omits_temperature(provider, model);
            let mut body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            if let Some(obj) = body.as_object_mut() {
                if omit_temp {
                    obj.insert("max_completion_tokens".to_string(), json!(max_tokens));
                } else {
                    obj.insert("max_tokens".to_string(), json!(max_tokens));
                    obj.insert("temperature".to_string(), json!(temp_val));
                }
                if stream {
                    obj.insert("stream".to_string(), Value::Bool(true));
                    if include_stream_options {
                        obj.insert(
                            "stream_options".to_string(),
                            json!({ "include_usage": true }),
                        );
                    }
                }
            }
            Ok(PreparedHttpRequest { url, headers, body })
        }
        AiProviderKind::Anthropic => {
            let url = if base.ends_with("/v1/messages") {
                base
            } else if base.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            };
            if stream {
                headers.push((
                    "accept".to_string(),
                    Zeroizing::new("text/event-stream".to_string()),
                ));
            }
            if let Some(key) = non_empty_key {
                headers.push(("x-api-key".to_string(), key));
            }
            headers.push((
                "anthropic-version".to_string(),
                Zeroizing::new("2023-06-01".to_string()),
            ));
            let mut body = json!({
                "model": model,
                "max_tokens": max_tokens,
                "temperature": temp_val,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt }
                ]
            });
            if stream && let Some(obj) = body.as_object_mut() {
                obj.insert("stream".to_string(), Value::Bool(true));
            }
            Ok(PreparedHttpRequest { url, headers, body })
        }
        AiProviderKind::Gemini => {
            let encoded_model = model.trim_start_matches("models/");
            let url = if stream {
                format!("{base}/models/{encoded_model}:streamGenerateContent?alt=sse")
            } else {
                format!("{base}/models/{encoded_model}:generateContent")
            };
            if stream {
                headers.push((
                    "accept".to_string(),
                    Zeroizing::new("text/event-stream".to_string()),
                ));
            }
            // Pass API key via header instead of query parameter so it never leaks in proxy/URL logs.
            if let Some(key) = non_empty_key {
                headers.push(("x-goog-api-key".to_string(), key));
            }
            let body = json!({
                "systemInstruction": {
                    "parts": [{ "text": system_prompt }]
                },
                "contents": [
                    {
                        "role": "user",
                        "parts": [{ "text": user_prompt }]
                    }
                ],
                "generationConfig": {
                    "temperature": temp_val,
                    "maxOutputTokens": max_tokens
                }
            });
            Ok(PreparedHttpRequest { url, headers, body })
        }
        AiProviderKind::Ollama => {
            let url = if base.ends_with("/api/chat") {
                base
            } else {
                format!("{base}/api/chat")
            };
            if stream {
                headers.push((
                    "accept".to_string(),
                    Zeroizing::new("application/x-ndjson, application/json".to_string()),
                ));
            }
            let body = json!({
                "model": model,
                "stream": stream,
                "options": {
                    "temperature": temp_val,
                    "num_predict": max_tokens
                },
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            Ok(PreparedHttpRequest { url, headers, body })
        }
    }
}

/// Speaker role for a turn in a multi-turn AI chat conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    #[inline]
    pub const fn as_openai_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    #[inline]
    pub const fn as_gemini_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "model",
        }
    }
}

/// Single turn in a multi-turn conversation payload sent to an AI provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderChatMessage {
    pub role: ChatRole,
    pub content: String,
}

impl ProviderChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
        }
    }
}

/// Specification for building a multi-turn provider HTTP request across all 5 BYOK providers.
pub(crate) struct MultiTurnChatRequestSpec<'a> {
    pub provider: AiProviderKind,
    pub base_url: &'a str,
    pub model: &'a str,
    pub max_tokens: u32,
    pub temperature: f32,
    pub api_key: Option<&'a Zeroizing<String>>,
    pub allow_insecure_http: bool,
    pub system_prompt: &'a str,
    pub messages: &'a [ProviderChatMessage],
}

/// Builds a non-streaming multi-turn provider HTTP request for any of the 5 BYOK providers.
pub fn build_multi_turn_chat_request(
    provider: AiProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    messages: &[ProviderChatMessage],
) -> Result<PreparedHttpRequest, AiError> {
    build_multi_turn_chat_request_with_options(
        &MultiTurnChatRequestSpec {
            provider,
            base_url,
            model,
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: DEFAULT_TEMPERATURE,
            api_key,
            allow_insecure_http,
            system_prompt,
            messages,
        },
        false,
        false,
    )
}

/// Builds a streaming multi-turn provider HTTP request for any of the 5 BYOK providers.
pub fn build_streaming_multi_turn_chat_request(
    provider: AiProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    messages: &[ProviderChatMessage],
) -> Result<PreparedHttpRequest, AiError> {
    let profile = ProviderProfileConfig {
        base_url: base_url.to_string(),
        model: model.to_string(),
        max_tokens: DEFAULT_MAX_TOKENS,
        temperature: DEFAULT_TEMPERATURE,
    };
    build_streaming_multi_turn_chat_request_for_profile(
        provider,
        &profile,
        api_key,
        allow_insecure_http,
        system_prompt,
        messages,
    )
}

/// Builds a streaming multi-turn HTTP request honoring per-provider `max_tokens` and `temperature`.
pub fn build_streaming_multi_turn_chat_request_for_profile(
    provider: AiProviderKind,
    profile: &ProviderProfileConfig,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    messages: &[ProviderChatMessage],
) -> Result<PreparedHttpRequest, AiError> {
    let include_stream_options = matches!(
        provider,
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible
    );
    build_multi_turn_chat_request_with_options(
        &MultiTurnChatRequestSpec {
            provider,
            base_url: &profile.base_url,
            model: &profile.model,
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            api_key,
            allow_insecure_http,
            system_prompt,
            messages,
        },
        true,
        include_stream_options,
    )
}

pub(crate) fn build_multi_turn_chat_request_with_options(
    spec: &MultiTurnChatRequestSpec<'_>,
    stream: bool,
    include_stream_options: bool,
) -> Result<PreparedHttpRequest, AiError> {
    if spec.messages.is_empty() {
        return Err(AiError::InvalidConfig(
            "conversation must contain at least one message".to_string(),
        ));
    }

    let first_user = spec.messages.first().map_or("", |m| m.content.as_str());
    let mut prepared = build_chat_request_with_options(
        &ChatRequestSpec {
            provider: spec.provider,
            base_url: spec.base_url,
            model: spec.model,
            max_tokens: spec.max_tokens,
            temperature: spec.temperature,
            api_key: spec.api_key,
            allow_insecure_http: spec.allow_insecure_http,
            system_prompt: spec.system_prompt,
            user_prompt: first_user,
        },
        stream,
        include_stream_options,
    )?;

    if let Some(obj) = prepared.body.as_object_mut() {
        match spec.provider {
            AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible | AiProviderKind::Ollama => {
                let mut msgs = Vec::with_capacity(spec.messages.len() + 1);
                msgs.push(json!({ "role": "system", "content": spec.system_prompt }));
                for m in spec.messages {
                    msgs.push(json!({
                        "role": m.role.as_openai_str(),
                        "content": m.content
                    }));
                }
                obj.insert("messages".to_string(), Value::Array(msgs));
            }
            AiProviderKind::Anthropic => {
                let msgs: Vec<Value> = spec
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": m.role.as_openai_str(),
                            "content": m.content
                        })
                    })
                    .collect();
                obj.insert("messages".to_string(), Value::Array(msgs));
            }
            AiProviderKind::Gemini => {
                let contents: Vec<Value> = spec
                    .messages
                    .iter()
                    .map(|m| {
                        json!({
                            "role": m.role.as_gemini_str(),
                            "parts": [{ "text": m.content }]
                        })
                    })
                    .collect();
                obj.insert("contents".to_string(), Value::Array(contents));
            }
        }
    }

    Ok(prepared)
}

/// Parses a provider's raw HTTP status & JSON response body into the assistant's text reply.
pub fn parse_chat_response(
    provider: AiProviderKind,
    status: u16,
    raw_body: &str,
) -> Result<String, AiError> {
    parse_chat_response_with_usage(provider, status, raw_body).map(|(text, _)| text)
}

/// Parses a provider's raw HTTP status & JSON response body into `(text, usage)` across all
/// 5 providers so non-streaming callers also capture real prompt/completion/cached/reasoning tokens.
pub fn parse_chat_response_with_usage(
    provider: AiProviderKind,
    status: u16,
    raw_body: &str,
) -> Result<(String, Option<StreamUsage>), AiError> {
    if !(200..300).contains(&status) {
        let detail = extract_error_detail(raw_body);
        return Err(AiError::HttpStatus { status, detail });
    }

    let json: Value = serde_json::from_str(raw_body)
        .map_err(|e| AiError::InvalidResponse(format!("malformed JSON response: {e}")))?;
    let usage = extract_response_usage(provider, &json);

    let text = match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => {
            extract_openai_compatible_text(&json)
        }
        AiProviderKind::Anthropic => json
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|s| !s.is_empty()),
        AiProviderKind::Gemini => json
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|s| !s.is_empty()),
        AiProviderKind::Ollama => json
            .pointer("/message/content")
            .and_then(Value::as_str)
            .or_else(|| json.get("response").and_then(Value::as_str))
            .map(ToString::to_string),
    };

    let clean_text = text
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AiError::InvalidResponse(format!(
                "missing text content in {} response",
                provider.slug()
            ))
        })?;
    Ok((clean_text, usage))
}

pub(crate) fn extract_error_detail(raw_body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(raw_body) {
        for ptr in ["/error/message", "/error", "/message", "/detail"] {
            if let Some(msg) = v.pointer(ptr).and_then(Value::as_str)
                && !msg.trim().is_empty()
            {
                return msg.trim().chars().take(240).collect();
            }
        }
    }
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        "empty error body".to_string()
    } else {
        trimmed.chars().take(240).collect()
    }
}

/// Executes a [`PreparedHttpRequest`] using a lazy pure-Rust `reqwest` + `rustls` client
/// with automatic HTTP 429 / 5xx `Retry-After` exponential backoff.
///
/// Applies a final defense-in-depth secret redaction pass to `user_prompt` using
/// [`AiConfig::build_redactor`] so raw credentials can never be transmitted even if a caller
/// bypasses [`crate::service`] payload preparation.
pub async fn execute_chat_request(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, AiError> {
    let cancel = StreamCancelToken::new();
    execute_chat_request_with_usage(config, api_key, system_prompt, user_prompt, &cancel)
        .await
        .map(|(text, _)| text)
}

/// Non-streaming execution variant also returning captured [`StreamUsage`] and honoring
/// cooperative cancellation during `Retry-After` backoff waits and bounded response reads.
pub async fn execute_chat_request_with_usage(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
    cancel: &StreamCancelToken,
) -> Result<(String, Option<StreamUsage>), AiError> {
    execute_chat_request_with_bounds(
        config,
        api_key,
        system_prompt,
        user_prompt,
        cancel,
        MAX_STREAM_RESPONSE_BYTES,
    )
    .await
}

/// Bounded non-streaming execution helper used by [`execute_chat_request_with_usage`] and tests.
pub(crate) async fn execute_chat_request_with_bounds(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
    cancel: &StreamCancelToken,
    max_response_bytes: usize,
) -> Result<(String, Option<StreamUsage>), AiError> {
    let profile = config.active_profile();
    let safe_user_prompt = config.build_redactor().redact(user_prompt);
    let prepared = build_chat_request_with_options(
        &ChatRequestSpec {
            provider: config.provider,
            base_url: &profile.base_url,
            model: &profile.model,
            max_tokens: profile.max_tokens,
            temperature: profile.temperature,
            api_key,
            allow_insecure_http: config.allow_insecure_http,
            system_prompt,
            user_prompt: &safe_user_prompt,
        },
        false,
        false,
    )?;

    let is_loopback = Url::parse(&prepared.url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false);
    let client = build_http_client_inner(config.timeout_secs, is_loopback)?;
    let retry_policy = RetryPolicy::from_config(config);
    let overall = Duration::from_secs(config.timeout_secs.clamp(5, 180));
    let deadline = Instant::now() + overall;
    let jitter_seed = next_jitter_seed();
    let mut attempt: u32 = 0;

    loop {
        if cancel.is_cancelled() {
            return Err(AiError::Cancelled);
        }
        let rem = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| AiError::Timeout("overall AI request timeout exceeded".to_string()))?;

        let mut req = client.post(&prepared.url);
        for (k, v) in &prepared.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(AiError::Cancelled),
            res = tokio::time::timeout(rem, req.json(&prepared.body).send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        if attempt < retry_policy.max_retries && is_retryable_transport_error(&e) {
                            attempt += 1;
                            let delay = retry_policy.compute_delay(
                                attempt,
                                None,
                                SystemTime::now(),
                                jitter_seed,
                            );
                            let remaining = deadline.saturating_duration_since(Instant::now());
                            if delay.wait < remaining {
                                if !sleep_with_cancel(delay.wait, cancel).await {
                                    return Err(AiError::Cancelled);
                                }
                                continue;
                            }
                        }
                        return Err(AiError::Network(e.to_string()));
                    }
                    Err(_) => {
                        return Err(AiError::Timeout(
                            "timed out waiting for provider response".to_string(),
                        ));
                    }
                }
            }
        };

        let status = resp.status().as_u16();
        if is_retryable_status(status) && attempt < retry_policy.max_retries {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(ToString::to_string);
            let delay = retry_policy.compute_delay(
                attempt + 1,
                retry_after.as_deref(),
                SystemTime::now(),
                jitter_seed,
            );
            let remaining = deadline.saturating_duration_since(Instant::now());
            if delay.wait < remaining {
                drop(resp);
                attempt += 1;
                if !sleep_with_cancel(delay.wait, cancel).await {
                    return Err(AiError::Cancelled);
                }
                continue;
            }
        }

        let body_opt =
            read_bounded_body(resp, cancel, deadline, overall, max_response_bytes).await?;
        let Some(body) = body_opt else {
            return Err(AiError::Cancelled);
        };

        return parse_chat_response_with_usage(config.provider, status, &body);
    }
}

/// Extracts assistant text from OpenAI / OpenAI-compatible payloads, including:
/// - standard string `choices[0].message.content`
/// - multimodal array `choices[0].message.content: [{"type": "text", "text": "..."}]`
/// - legacy completions `choices[0].text`
/// - reasoning-model fallback `choices[0].message.reasoning_content` when `content` is empty/null
/// - Ollama-shaped `message.content` fallback
fn extract_openai_compatible_text(json: &Value) -> Option<String> {
    if let Some(content) = json.pointer("/choices/0/message/content") {
        if let Some(s) = content.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        if let Some(parts) = content.as_array() {
            let joined = parts
                .iter()
                .filter_map(|part| {
                    part.as_str().or_else(|| {
                        let ty = part.get("type").and_then(Value::as_str);
                        if matches!(ty, None | Some("text" | "output_text")) {
                            part.get("text").and_then(Value::as_str)
                        } else {
                            None
                        }
                    })
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !joined.is_empty() {
                return Some(joined);
            }
        }
    }

    for ptr in ["/choices/0/text", "/message/content"] {
        if let Some(s) = json
            .pointer(ptr)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

/// Extracts all markdown fenced code blocks as `(language, body, before_offset, after_offset)`.
fn extract_fenced_blocks(text: &str) -> Vec<(&str, &str, usize, usize)> {
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel_start) = text[cursor..].find("```") {
        let start = cursor + rel_start;
        let after_open = start + 3;
        let Some(nl_rel) = text[after_open..].find('\n') else {
            break;
        };
        let lang = text[after_open..after_open + nl_rel].trim();
        let body_start = after_open + nl_rel + 1;
        let Some(end_rel) = text[body_start..].find("```") else {
            break;
        };
        let body = text[body_start..body_start + end_rel].trim();
        let end = body_start + end_rel + 3;
        blocks.push((lang, body, start, end));
        cursor = end;
    }
    blocks
}

/// Extracts the best JSON object from raw model text, handling `<think>` tags, optional
/// ```` ```json ... ``` ```` fences, and surrounding prose containing curly braces (`{...}`).
fn extract_json_object(raw: &str, preferred_keys: &[&str]) -> Option<Value> {
    let stripped = strip_reasoning_blocks(raw);
    let trimmed = stripped.trim();

    if let Ok(v) = serde_json::from_str::<Value>(trimmed)
        && v.is_object()
    {
        return Some(v);
    }

    // 1. Prefer valid JSON objects inside fenced code blocks (```json ... ``` or ``` ... ```).
    let mut fallback_obj: Option<Value> = None;
    for (_, body, _, _) in extract_fenced_blocks(trimmed) {
        if let Ok(v) = serde_json::from_str::<Value>(body)
            && v.is_object()
        {
            if preferred_keys.iter().any(|k| v.get(*k).is_some()) {
                return Some(v);
            }
            if fallback_obj.is_none() {
                fallback_obj = Some(v);
            }
        }
    }

    // 2. Scan for balanced `{ ... }` objects respecting JSON string escapes so braces in prose
    //    (e.g. `Use {name}: {"command": "ls"}`) never corrupt extraction.
    let bytes = trimmed.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] != b'{' {
            idx += 1;
            continue;
        }
        let mut depth = 0usize;
        let mut in_str = false;
        let mut escaped = false;
        let mut end_idx = None;
        for (pos, &b) in bytes.iter().enumerate().skip(idx) {
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
                continue;
            }
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end_idx = Some(pos);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = end_idx {
            if let Ok(v) = serde_json::from_str::<Value>(&trimmed[idx..=end])
                && v.is_object()
            {
                if preferred_keys.iter().any(|k| v.get(*k).is_some()) {
                    return Some(v);
                }
                if fallback_obj.is_none() {
                    fallback_obj = Some(v);
                }
            }
            idx = end + 1;
        } else {
            idx += 1;
        }
    }

    fallback_obj
}

fn read_warnings_array(obj: &Value) -> Vec<String> {
    if let Some(arr) = obj.get("warnings").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    if let Some(single) = obj
        .get("warnings")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return vec![single.to_string()];
    }
    Vec::new()
}

/// Parses model output for NL-to-shell command synthesis into a preview-only [`AiCommandProposal`].
pub fn parse_command_synthesis_reply(
    raw: &str,
    env_tier: EnvironmentTier,
) -> Result<AiCommandProposal, AiError> {
    let stripped = strip_reasoning_blocks(raw);
    let trimmed = stripped.trim();

    if let Some(obj) = extract_json_object(trimmed, &["command", "cmd", "shell_command"])
        && let Some(cmd) = obj
            .get("command")
            .or_else(|| obj.get("cmd"))
            .or_else(|| obj.get("shell_command"))
            .or_else(|| obj.get("fix_command"))
            .and_then(Value::as_str)
        && !cmd.trim().is_empty()
    {
        let explanation = obj
            .get("explanation")
            .or_else(|| obj.get("description"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let warnings = read_warnings_array(&obj);
        return Ok(AiCommandProposal::new(cmd, explanation, warnings, env_tier));
    }

    // Graceful fallback: first non-JSON fenced code block, single inline backtick span, or first line.
    if trimmed.is_empty() {
        return Err(AiError::InvalidResponse(
            "model returned an empty command response".to_string(),
        ));
    }

    let blocks = extract_fenced_blocks(trimmed);
    if let Some((_, cmd, start, end)) = blocks
        .iter()
        .find(|(lang, body, _, _)| !lang.eq_ignore_ascii_case("json") && !body.is_empty())
        .or_else(|| blocks.iter().find(|(_, body, _, _)| !body.is_empty()))
    {
        let before = trimmed[..*start].trim();
        let after = trimmed[*end..].trim();
        let explanation = match (before.is_empty(), after.is_empty()) {
            (false, true) => before.to_string(),
            (true, false) => after.to_string(),
            (false, false) => format!("{before}\n{after}"),
            (true, true) => String::new(),
        };
        return Ok(AiCommandProposal::new(
            *cmd,
            explanation,
            Vec::new(),
            env_tier,
        ));
    }

    // Single inline backtick command embedded in prose (e.g. "Run `ls -la` to list files").
    if let Some(open) = trimmed.find('`')
        && let Some(rel_close) = trimmed[open + 1..].find('`')
    {
        let close = open + 1 + rel_close;
        let inline_cmd = trimmed[open + 1..close].trim();
        let rest_has_backtick = trimmed[close + 1..].contains('`');
        if !inline_cmd.is_empty() && !inline_cmd.contains('\n') && !rest_has_backtick {
            let explanation = if open > 0 || close + 1 < trimmed.len() {
                trimmed
            } else {
                ""
            };
            return Ok(AiCommandProposal::new(
                inline_cmd,
                explanation,
                Vec::new(),
                env_tier,
            ));
        }
    }

    let first_line = trimmed
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(trimmed);
    Ok(AiCommandProposal::new(first_line, "", Vec::new(), env_tier))
}

/// Parses model output for failed OSC 133 command diagnosis into a [`FailedCommandDiagnosis`].
pub fn parse_explain_fix_reply(
    failed_command: &str,
    exit_code: i32,
    raw: &str,
    env_tier: EnvironmentTier,
) -> Result<FailedCommandDiagnosis, AiError> {
    let stripped = strip_reasoning_blocks(raw);
    let trimmed = stripped.trim();

    if let Some(obj) =
        extract_json_object(trimmed, &["diagnosis", "fix_command", "suggested_command"])
    {
        let diagnosis = obj
            .get("diagnosis")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let fix_cmd = obj
            .get("fix_command")
            .or_else(|| obj.get("suggested_command"))
            .or_else(|| obj.get("command"))
            .or_else(|| obj.get("cmd"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let explanation = obj
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let warnings = read_warnings_array(&obj);

        let suggested_fix =
            fix_cmd.map(|c| AiCommandProposal::new(c, explanation, warnings, env_tier));

        if !diagnosis.is_empty() || suggested_fix.is_some() {
            return Ok(FailedCommandDiagnosis {
                failed_command: failed_command.to_string(),
                exit_code,
                diagnosis,
                suggested_fix,
            });
        }
    }

    if trimmed.is_empty() {
        return Err(AiError::InvalidResponse(
            "model returned an empty diagnosis".to_string(),
        ));
    }

    // Markdown fallback: extract a fenced fix command if present alongside diagnosis text.
    let blocks = extract_fenced_blocks(trimmed);
    let (diagnosis, suggested_fix) = if let Some((_, cmd, start, end)) = blocks
        .iter()
        .find(|(lang, body, _, _)| !lang.eq_ignore_ascii_case("json") && !body.is_empty())
    {
        let before = trimmed[..*start].trim();
        let after = trimmed[*end..].trim();
        let diag_text = match (before.is_empty(), after.is_empty()) {
            (false, true) => before.to_string(),
            (true, false) => after.to_string(),
            (false, false) => format!("{before}\n{after}"),
            (true, true) => trimmed.to_string(),
        };
        (
            diag_text,
            Some(AiCommandProposal::new(*cmd, "", Vec::new(), env_tier)),
        )
    } else {
        (trimmed.to_string(), None)
    };

    Ok(FailedCommandDiagnosis {
        failed_command: failed_command.to_string(),
        exit_code,
        diagnosis,
        suggested_fix,
    })
}

/// Parses model output for terminal log summarization into an [`OutputSummary`].
pub fn parse_output_summary_reply(raw: &str) -> Result<OutputSummary, AiError> {
    let stripped = strip_reasoning_blocks(raw);
    let trimmed = stripped.trim();

    if let Some(obj) = extract_json_object(trimmed, &["summary", "root_causes", "next_steps"]) {
        let summary = obj
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let read_list = |key: &str| -> Vec<String> {
            obj.get(key).and_then(Value::as_array).map_or_default(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
        };
        let root_causes = read_list("root_causes");
        let key_metrics = read_list("key_metrics");
        let next_steps = read_list("next_steps");

        if !summary.is_empty() || !root_causes.is_empty() || !next_steps.is_empty() {
            return Ok(OutputSummary {
                summary,
                root_causes,
                key_metrics,
                next_steps,
            });
        }
    }

    if trimmed.is_empty() {
        return Err(AiError::InvalidResponse(
            "model returned an empty summary".to_string(),
        ));
    }
    Ok(OutputSummary {
        summary: trimmed.to_string(),
        root_causes: Vec::new(),
        key_metrics: Vec::new(),
        next_steps: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_parses_all_five_provider_protocols_faithfully() {
        let key = Zeroizing::new("sk-secret-key-test".to_string());

        // 1. OpenAI
        let req = build_chat_request(
            AiProviderKind::OpenAi,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("openai req");
        assert_eq!(req.url, "https://api.openai.com/v1/chat/completions");
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v.as_str() == "Bearer sk-secret-key-test")
        );
        assert!(!format!("{req:?}").contains("sk-secret-key-test"));
        let openai_reply = parse_chat_response(
            AiProviderKind::OpenAi,
            200,
            r#"{"choices":[{"message":{"content":"{\"command\":\"ls -la\",\"explanation\":\"List files\"}"}}]}"#,
        )
        .expect("openai resp");
        let prop = parse_command_synthesis_reply(&openai_reply, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "ls -la");
        assert!(!prop.auto_execute());

        // 2. Anthropic Messages API
        let req = build_chat_request(
            AiProviderKind::Anthropic,
            "https://api.anthropic.com",
            "claude-sonnet-4-20250514",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("anthropic req");
        assert_eq!(req.url, "https://api.anthropic.com/v1/messages");
        assert!(req.headers.iter().any(|(k, _)| k == "x-api-key"));
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "anthropic-version" && v.as_str() == "2023-06-01")
        );
        assert_eq!(req.body["system"], "sys");
        assert_eq!(req.body["messages"][0]["content"], "usr");
        let ant_reply = parse_chat_response(
            AiProviderKind::Anthropic,
            200,
            r#"{"content":[{"type":"text","text":"{\"diagnosis\":\"Port busy\",\"fix_command\":\"lsof -i :8080\",\"explanation\":\"Inspect port\"}"}]}"#,
        )
        .expect("anthropic resp");
        let diag =
            parse_explain_fix_reply("npm start", 1, &ant_reply, EnvironmentTier::Prod).unwrap();
        assert_eq!(diag.diagnosis, "Port busy");
        let fix = diag.suggested_fix.expect("suggested fix");
        assert_eq!(fix.command, "lsof -i :8080");
        assert!(!fix.auto_execute());
        assert_eq!(fix.env_tier, EnvironmentTier::Prod);

        // 3. Google Gemini generateContent API
        let req = build_chat_request(
            AiProviderKind::Gemini,
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-flash",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("gemini req");
        assert_eq!(
            req.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
        // Key must be in x-goog-api-key header, NEVER embedded in URL query string!
        assert!(!req.url.contains("sk-secret-key-test"));
        assert!(req.headers.iter().any(|(k, _)| k == "x-goog-api-key"));
        assert_eq!(req.body["systemInstruction"]["parts"][0]["text"], "sys");
        assert_eq!(req.body["contents"][0]["parts"][0]["text"], "usr");
        let gem_reply = parse_chat_response(
            AiProviderKind::Gemini,
            200,
            r#"{"candidates":[{"content":{"parts":[{"text":"{\"summary\":\"3 tests failed\",\"root_causes\":[\"timeout\"],\"key_metrics\":[\"98% pass\"],\"next_steps\":[\"retry\"]}"}]}}]}"#,
        )
        .expect("gemini resp");
        let sum = parse_output_summary_reply(&gem_reply).unwrap();
        assert_eq!(sum.summary, "3 tests failed");
        assert_eq!(sum.root_causes, vec!["timeout"]);
        assert_eq!(sum.key_metrics, vec!["98% pass"]);
        assert_eq!(sum.next_steps, vec!["retry"]);

        // 4. OpenAI-Compatible Custom Endpoint (loopback HTTP allowed without key)
        let req = build_chat_request(
            AiProviderKind::OpenAiCompatible,
            "http://127.0.0.1:8080/v1",
            "deepseek-coder",
            None,
            false,
            "sys",
            "usr",
        )
        .expect("compat req");
        assert_eq!(req.url, "http://127.0.0.1:8080/v1/chat/completions");

        // 5. Local Ollama (/api/chat, no API key required!)
        let req = build_chat_request(
            AiProviderKind::Ollama,
            "http://127.0.0.1:11434",
            "llama3.2",
            None,
            false,
            "sys",
            "usr",
        )
        .expect("ollama req");
        assert_eq!(req.url, "http://127.0.0.1:11434/api/chat");
        assert_eq!(req.body["stream"], false);
        let ollama_reply = parse_chat_response(
            AiProviderKind::Ollama,
            200,
            r#"{"message":{"role":"assistant","content":"```bash\ndf -h\n```"}}"#,
        )
        .expect("ollama resp");
        let prop = parse_command_synthesis_reply(&ollama_reply, EnvironmentTier::Dev).unwrap();
        assert_eq!(prop.command, "df -h");
    }

    #[test]
    fn enforces_missing_api_key_and_https_for_remote_endpoints() {
        assert!(matches!(
            build_chat_request(
                AiProviderKind::OpenAi,
                "https://api.openai.com/v1",
                "gpt-4o-mini",
                None,
                false,
                "s",
                "u",
            ),
            Err(AiError::MissingApiKey { provider: "openai" })
        ));

        assert!(matches!(
            build_chat_request(
                AiProviderKind::OpenAiCompatible,
                "http://remote.example.com/v1",
                "model",
                None,
                false,
                "s",
                "u",
            ),
            Err(AiError::InvalidConfig(_))
        ));
    }

    #[test]
    fn parses_openai_compatible_reasoning_tags_arrays_and_markdown_fallbacks() {
        // 1. DeepSeek-style <think> block containing braces before JSON object
        let raw_think = "<think>Maybe use {foo} or something.\nLet's output JSON.</think>\n\
            ```json\n{\"command\": \"Get-NetTCPConnection -LocalPort 8080\", \"explanation\": \"Inspect port 8080\", \"warnings\": []}\n```";
        let prop = parse_command_synthesis_reply(raw_think, EnvironmentTier::Local)
            .expect("think + fenced json");
        assert_eq!(prop.command, "Get-NetTCPConnection -LocalPort 8080");
        assert_eq!(prop.explanation, "Inspect port 8080");

        // 2. OpenAI-compatible reasoning_content MUST NEVER leak as visible command text when content is empty
        let reasoning_only_body =
            r#"{"choices":[{"message":{"content":"","reasoning_content":"maybe run rm -rf /"}}]}"#;
        let _ = parse_chat_response(AiProviderKind::OpenAiCompatible, 200, reasoning_only_body)
            .expect_err("reasoning_content must never be returned as visible command output");
        // Unclosed or reasoning-only <think> MUST reject rather than turning thought prose into a command
        let _ = parse_command_synthesis_reply("<think>rm -rf /</think>", EnvironmentTier::Local)
            .expect_err("think-only reply must be rejected");
        let _ = parse_command_synthesis_reply("<think>unclosed rm -rf /", EnvironmentTier::Local)
            .expect_err("unclosed think reply must be rejected");

        // 3. Multimodal content parts array in OpenAI-compatible response
        let array_body = r#"{"choices":[{"message":{"content":[{"type":"text","text":"{\"command\":\"du -sh * | sort -h\",\"explanation\":\"Folder sizes\"}"}]}}]}"#;
        let text = parse_chat_response(AiProviderKind::OpenAiCompatible, 200, array_body)
            .expect("array content parts");
        let prop = parse_command_synthesis_reply(&text, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "du -sh * | sort -h");

        // 4. Prose with braces before valid JSON object
        let prose_braces = "Replace {port} if needed:\n{\"command\":\"lsof -i :8080\",\"explanation\":\"Check port\"}";
        let prop = parse_command_synthesis_reply(prose_braces, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "lsof -i :8080");

        // 5. Fenced PowerShell / bash without JSON + prompt prefix stripping
        let fenced_pwsh = "Use this command:\n```powershell\nPS C:\\Users\\dev> Get-Process | Sort-Object CPU -Descending\n```";
        let prop = parse_command_synthesis_reply(fenced_pwsh, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "Get-Process | Sort-Object CPU -Descending");
        assert_eq!(prop.explanation, "Use this command:");

        let fenced_bash = "```bash\n$ echo $HOME\n```";
        let prop = parse_command_synthesis_reply(fenced_bash, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "echo $HOME");

        // Preserves $env:PATH without stripping `$`
        let env_cmd = "{\"command\":\"$env:PATH -split ';'\"}";
        let prop = parse_command_synthesis_reply(env_cmd, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "$env:PATH -split ';'");

        // 6. Single inline backtick command embedded in prose
        let inline = "Run `netstat -ano | findstr :8080` to find the PID.";
        let prop = parse_command_synthesis_reply(inline, EnvironmentTier::Local).unwrap();
        assert_eq!(prop.command, "netstat -ano | findstr :8080");

        // 7. Markdown Explain & Fix fallback still extracts actionable suggested_fix
        let md_diag = "<think>Check perms</think>\nThe port is already in use.\n```bash\nsudo lsof -i :8080\n```";
        let diag =
            parse_explain_fix_reply("npm start", 1, md_diag, EnvironmentTier::Staging).unwrap();
        assert!(diag.diagnosis.contains("already in use"));
        let fix = diag.suggested_fix.expect("markdown fix extracted");
        assert_eq!(fix.command, "sudo lsof -i :8080");
        assert_eq!(fix.env_tier, EnvironmentTier::Staging);

        // 8. Gemini thought part is skipped in favor of final answer part
        let gem_thought = r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"thinking {x}"},{"text":"{\"summary\":\"All green\",\"root_causes\":[],\"key_metrics\":[\"0 errors\"],\"next_steps\":[]}"}]}}]}"#;
        let gem_text = parse_chat_response(AiProviderKind::Gemini, 200, gem_thought).unwrap();
        let summary = parse_output_summary_reply(&gem_text).unwrap();
        assert_eq!(summary.summary, "All green");
        assert_eq!(summary.key_metrics, vec!["0 errors"]);
    }

    #[test]
    fn builds_streaming_requests_for_all_five_providers() {
        let key = Zeroizing::new("sk-stream-key".to_string());

        let oai = build_streaming_chat_request(
            AiProviderKind::OpenAi,
            "https://api.openai.com/v1",
            "gpt-4o-mini",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("openai stream req");
        assert_eq!(oai.body["stream"], true);
        assert_eq!(oai.body["stream_options"]["include_usage"], true);

        let ant = build_streaming_chat_request(
            AiProviderKind::Anthropic,
            "https://api.anthropic.com",
            "claude-sonnet-4-20250514",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("anthropic stream req");
        assert_eq!(ant.url, "https://api.anthropic.com/v1/messages");
        assert_eq!(ant.body["stream"], true);

        let gem = build_streaming_chat_request(
            AiProviderKind::Gemini,
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-flash",
            Some(&key),
            false,
            "sys",
            "usr",
        )
        .expect("gemini stream req");
        assert_eq!(
            gem.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert!(!gem.url.contains("sk-stream-key"));

        let compat = build_streaming_chat_request(
            AiProviderKind::OpenAiCompatible,
            "http://127.0.0.1:8080/v1",
            "deepseek-r1",
            None,
            false,
            "sys",
            "usr",
        )
        .expect("compat stream req");
        assert_eq!(compat.body["stream"], true);
        assert_eq!(compat.body["stream_options"]["include_usage"], true);

        let ollama = build_streaming_chat_request(
            AiProviderKind::Ollama,
            "http://127.0.0.1:11434",
            "llama3.2",
            None,
            false,
            "sys",
            "usr",
        )
        .expect("ollama stream req");
        assert_eq!(ollama.url, "http://127.0.0.1:11434/api/chat");
        assert_eq!(ollama.body["stream"], true);
    }
}
