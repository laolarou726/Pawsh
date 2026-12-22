//! Pure-Rust provider-agnostic BYOK HTTP client (`reqwest` + `rustls` + `ring`) supporting:
//! 1. **OpenAI** (`/chat/completions`)
//! 2. **Anthropic** (Messages API `/v1/messages`)
//! 3. **Google Gemini** (`generateContent` API `/models/{model}:generateContent`)
//! 4. **OpenAI-Compatible Custom Endpoint** (`/chat/completions`)
//! 5. **Local Ollama** (`/api/chat`, no API key required)
//!
//! Request formatting and response parsing are pure functions so all 5 providers are
//! deterministically unit-tested offline.

use crate::config::{AiConfig, AiProviderKind, EnvironmentTier};
use crate::safety::AiCommandProposal;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::sync::Once;
use std::time::Duration;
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
            "HTTPS is required for non-loopback endpoints (enable 'Allow insecure HTTP' only for trusted LAN servers)".to_string(),
        )),
        other => Err(AiError::InvalidConfig(format!(
            "unsupported URL scheme '{other}'"
        ))),
    }
}

/// Builds the exact provider-specific HTTP request URL, auth headers, and JSON body for any of
/// the 5 supported BYOK providers.
pub fn build_chat_request(
    provider: AiProviderKind,
    base_url: &str,
    model: &str,
    api_key: Option<&Zeroizing<String>>,
    allow_insecure_http: bool,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<PreparedHttpRequest, AiError> {
    let base = validate_base_url(base_url, allow_insecure_http)?;
    let model = model.trim();
    if model.is_empty() {
        return Err(AiError::InvalidConfig(
            "model name must not be empty".to_string(),
        ));
    }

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
            if let Some(key) = non_empty_key {
                headers.push((
                    "authorization".to_string(),
                    Zeroizing::new(format!("Bearer {}", key.as_str())),
                ));
            }
            let body = json!({
                "model": model,
                "temperature": 0.2,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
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
            if let Some(key) = non_empty_key {
                headers.push(("x-api-key".to_string(), key));
            }
            headers.push((
                "anthropic-version".to_string(),
                Zeroizing::new("2023-06-01".to_string()),
            ));
            let body = json!({
                "model": model,
                "max_tokens": 1024,
                "temperature": 0.2,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt }
                ]
            });
            Ok(PreparedHttpRequest { url, headers, body })
        }
        AiProviderKind::Gemini => {
            let encoded_model = model.trim_start_matches("models/");
            let url = format!("{base}/models/{encoded_model}:generateContent");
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
                    "temperature": 0.2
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
            let body = json!({
                "model": model,
                "stream": false,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            Ok(PreparedHttpRequest { url, headers, body })
        }
    }
}

/// Parses a provider's raw HTTP status & JSON response body into the assistant's text reply.
pub fn parse_chat_response(
    provider: AiProviderKind,
    status: u16,
    raw_body: &str,
) -> Result<String, AiError> {
    if !(200..300).contains(&status) {
        let detail = extract_error_detail(raw_body);
        return Err(AiError::HttpStatus { status, detail });
    }

    let json: Value = serde_json::from_str(raw_body)
        .map_err(|e| AiError::InvalidResponse(format!("malformed JSON response: {e}")))?;

    let text = match provider {
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible => json
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .map(ToString::to_string),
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
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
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

    text.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AiError::InvalidResponse(format!(
                "missing text content in {} response",
                provider.slug()
            ))
        })
}

fn extract_error_detail(raw_body: &str) -> String {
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

/// Executes a [`PreparedHttpRequest`] using a lazy pure-Rust `reqwest` + `rustls` client.
pub async fn execute_chat_request(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, AiError> {
    let profile = config.active_profile();
    let prepared = build_chat_request(
        config.provider,
        &profile.base_url,
        &profile.model,
        api_key,
        config.allow_insecure_http,
        system_prompt,
        user_prompt,
    )?;

    let is_loopback = Url::parse(&prepared.url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false);
    let client = build_http_client_inner(config.timeout_secs, is_loopback)?;
    let mut req = client.post(&prepared.url);
    for (k, v) in &prepared.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req
        .json(&prepared.body)
        .send()
        .await
        .map_err(|e| AiError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    let body = resp
        .text()
        .await
        .map_err(|e| AiError::Network(e.to_string()))?;

    parse_chat_response(config.provider, status, &body)
}

/// Extracts JSON payload from raw model text (handling optional ```json ... ``` markdown fences).
fn extract_json_object(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed)
        && v.is_object()
    {
        return Some(v);
    }
    if let Some(start) = trimmed.find('{')
        && let Some(end) = trimmed.rfind('}')
        && end > start
        && let Ok(v) = serde_json::from_str::<Value>(&trimmed[start..=end])
        && v.is_object()
    {
        return Some(v);
    }
    None
}

/// Parses model output for NL-to-shell command synthesis into a preview-only [`AiCommandProposal`].
pub fn parse_command_synthesis_reply(
    raw: &str,
    env_tier: EnvironmentTier,
) -> Result<AiCommandProposal, AiError> {
    if let Some(obj) = extract_json_object(raw)
        && let Some(cmd) = obj.get("command").and_then(Value::as_str)
        && !cmd.trim().is_empty()
    {
        let explanation = obj
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let warnings: Vec<String> = obj
            .get("warnings")
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            });
        return Ok(AiCommandProposal::new(cmd, explanation, warnings, env_tier));
    }

    // Graceful fallback: first fenced code block or first non-empty line.
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::InvalidResponse(
            "model returned an empty command response".to_string(),
        ));
    }
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        if let Some(nl) = after.find('\n') {
            let body = &after[nl + 1..];
            if let Some(end) = body.find("```") {
                let cmd = body[..end].trim();
                let explanation = trimmed[..start].trim();
                if !cmd.is_empty() {
                    return Ok(AiCommandProposal::new(
                        cmd,
                        explanation,
                        Vec::new(),
                        env_tier,
                    ));
                }
            }
        }
    }
    let first_line = trimmed.lines().next().unwrap_or(trimmed);
    Ok(AiCommandProposal::new(first_line, "", Vec::new(), env_tier))
}

/// Parses model output for failed OSC 133 command diagnosis into a [`FailedCommandDiagnosis`].
pub fn parse_explain_fix_reply(
    failed_command: &str,
    exit_code: i32,
    raw: &str,
    env_tier: EnvironmentTier,
) -> Result<FailedCommandDiagnosis, AiError> {
    if let Some(obj) = extract_json_object(raw) {
        let diagnosis = obj
            .get("diagnosis")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let fix_cmd = obj
            .get("fix_command")
            .or_else(|| obj.get("suggested_command"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let explanation = obj
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let warnings: Vec<String> = obj
            .get("warnings")
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            });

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

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AiError::InvalidResponse(
            "model returned an empty diagnosis".to_string(),
        ));
    }
    Ok(FailedCommandDiagnosis {
        failed_command: failed_command.to_string(),
        exit_code,
        diagnosis: trimmed.to_string(),
        suggested_fix: None,
    })
}

/// Parses model output for terminal log summarization into an [`OutputSummary`].
pub fn parse_output_summary_reply(raw: &str) -> Result<OutputSummary, AiError> {
    if let Some(obj) = extract_json_object(raw) {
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

    let trimmed = raw.trim();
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
}
