//! Pure-Rust async Webhook trigger action (`reqwest` + `rustls` + `ring`) with OS Keychain-only
//! auth secrets, P1.5 `SecretRedactor` payload scrubbing, redirect-safety, 10s timeout, and
//! per-rule debounce / rate-limiting to protect webhooks from terminal log floods.

use jiff::Timestamp;
use parking_lot::Mutex;
use pawsh_core::{SecretRedactor, SessionId};
use pawsh_ssh::credentials::{
    CredentialError, CredentialKey, CredentialReadOptions, CredentialStore, SecretString,
    SystemCredentialStore,
};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

pub const DEFAULT_WEBHOOK_TIMEOUT_SECS: u64 = 10;
pub const DEFAULT_WEBHOOK_DEBOUNCE_MS: u64 = 5_000;
pub const MIN_WEBHOOK_DEBOUNCE_MS: u64 = 1_000;
pub const MAX_WEBHOOK_DEBOUNCE_MS: u64 = 300_000;
pub const MAX_CONCURRENT_WEBHOOKS: usize = 4;

const WEBHOOK_VAULT_HOST: &str = "triggers-webhook.pawsh.local";
const WEBHOOK_VAULT_PORT: u16 = 443;

/// Authentication scheme for [`crate::engine::TriggerAction::SendWebhook`].
///
/// The actual bearer token or header secret is NEVER stored in `config.toml` or logs;
/// it lives exclusively in the OS Credential Store via [`WebhookCredentialVault`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WebhookAuthMode {
    #[default]
    None,
    /// Sends `Authorization: Bearer <secret-from-keychain>`.
    BearerToken,
    /// Sends `<header_name>: <secret-from-keychain>`.
    CustomHeader { header_name: String },
}

impl WebhookAuthMode {
    pub fn kind_index(&self) -> usize {
        match self {
            Self::None => 0,
            Self::BearerToken => 1,
            Self::CustomHeader { .. } => 2,
        }
    }

    pub fn from_kind_index(idx: usize, header_name: &str) -> Self {
        match idx {
            1 => Self::BearerToken,
            2 => Self::CustomHeader {
                header_name: if header_name.trim().is_empty() {
                    "X-Webhook-Token".to_string()
                } else {
                    header_name.trim().to_string()
                },
            },
            _ => Self::None,
        }
    }

    pub fn requires_secret(&self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Structured JSON POST body emitted by `TriggerAction::SendWebhook`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookPayload {
    pub event: String,
    pub rule_id: String,
    pub trigger_name: String,
    pub session_title: String,
    pub matched_text: String,
    pub line_excerpt: String,
    pub redacted: bool,
    pub redacted_secret_count: usize,
    pub timestamp_unix_ms: u64,
    pub timestamp_iso8601: String,
}

/// Errors surfaced from webhook validation, keychain lookup, rate limiting, or HTTP delivery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebhookError {
    InvalidUrl(String),
    InvalidHeaderName(String),
    MissingAuthSecret,
    KeychainError(String),
    RateLimited { retry_after_ms: u64 },
    TimedOut { timeout_secs: u64 },
    HttpStatus { status: u16, reason: String },
    Transport(String),
}

impl std::fmt::Display for WebhookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl(msg) => write!(f, "Invalid webhook URL: {msg}"),
            Self::InvalidHeaderName(msg) => write!(f, "Invalid webhook auth header name: {msg}"),
            Self::MissingAuthSecret => {
                write!(f, "Webhook auth secret is not saved in the OS keychain")
            }
            Self::KeychainError(msg) => write!(f, "OS keychain error: {msg}"),
            Self::RateLimited { retry_after_ms } => {
                write!(f, "Webhook rate-limited ({retry_after_ms}ms remaining)")
            }
            Self::TimedOut { timeout_secs } => {
                write!(f, "Webhook POST timed out after {timeout_secs}s")
            }
            Self::HttpStatus { status, reason } => {
                write!(f, "Webhook returned HTTP {status}: {reason}")
            }
            Self::Transport(msg) => write!(f, "Webhook network error: {msg}"),
        }
    }
}

impl std::error::Error for WebhookError {}

/// Deterministic OS Credential Store key for a trigger rule's webhook auth secret.
pub fn webhook_credential_key(rule_id: &str) -> CredentialKey {
    let clean: String = rule_id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect();
    CredentialKey::password(
        WEBHOOK_VAULT_HOST,
        WEBHOOK_VAULT_PORT,
        &format!("pawsh-trigger-webhook-{clean}"),
    )
}

/// OS Credential Store wrapper isolating webhook bearer/header secrets from `config.toml`.
#[derive(Clone)]
pub struct WebhookCredentialVault {
    store: Arc<dyn CredentialStore>,
}

impl Default for WebhookCredentialVault {
    fn default() -> Self {
        Self::system()
    }
}

impl WebhookCredentialVault {
    pub fn system() -> Self {
        Self {
            store: SystemCredentialStore::default_store(),
        }
    }

    pub fn with_store(store: Arc<dyn CredentialStore>) -> Self {
        Self { store }
    }

    pub async fn has_secret(&self, rule_id: &str) -> Result<bool, CredentialError> {
        if rule_id.trim().is_empty() {
            return Ok(false);
        }
        self.store.has(&webhook_credential_key(rule_id)).await
    }

    pub async fn store_secret(
        &self,
        rule_id: &str,
        secret_value: Zeroizing<String>,
    ) -> Result<(), CredentialError> {
        if rule_id.trim().is_empty() {
            return Ok(());
        }
        let trimmed = Zeroizing::new(secret_value.trim().to_string());
        if trimmed.is_empty() {
            return self.delete_secret(rule_id).await;
        }
        let secret = SecretString::new(trimmed.as_str());
        self.store
            .store(&webhook_credential_key(rule_id), &secret)
            .await
    }

    pub async fn get_secret(
        &self,
        rule_id: &str,
    ) -> Result<Option<Zeroizing<String>>, CredentialError> {
        if rule_id.trim().is_empty() {
            return Ok(None);
        }
        let opts = CredentialReadOptions {
            require_user_verification: false,
            verification_reason: Some(format!("Read Pawsh trigger webhook secret ({rule_id})")),
        };
        let secret = self
            .store
            .get(&webhook_credential_key(rule_id), &opts)
            .await?;
        Ok(secret.map(|s| Zeroizing::new(s.expose().to_string())))
    }

    pub async fn delete_secret(&self, rule_id: &str) -> Result<(), CredentialError> {
        if rule_id.trim().is_empty() {
            return Ok(());
        }
        self.store.delete(&webhook_credential_key(rule_id)).await
    }
}

/// Per-rule debounce tracker preventing terminal output floods from DDoSing remote webhooks.
#[derive(Debug)]
pub struct WebhookRateLimiter {
    last_sent_ms: Mutex<HashMap<String, u64>>,
    concurrency: Arc<Semaphore>,
}

impl Default for WebhookRateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl WebhookRateLimiter {
    pub fn new() -> Self {
        Self {
            last_sent_ms: Mutex::new(HashMap::new()),
            concurrency: Arc::new(Semaphore::new(MAX_CONCURRENT_WEBHOOKS)),
        }
    }

    /// Checks debounce window for `rule_id` at `now_ms`. If allowed, atomically records `now_ms`.
    pub fn check_and_record(
        &self,
        rule_id: &str,
        debounce_ms: u64,
        now_ms: u64,
    ) -> Result<(), u64> {
        let clamped = debounce_ms.clamp(MIN_WEBHOOK_DEBOUNCE_MS, MAX_WEBHOOK_DEBOUNCE_MS);
        let mut map = self.last_sent_ms.lock();
        if let Some(&prev) = map.get(rule_id) {
            let elapsed = now_ms.saturating_sub(prev);
            if elapsed < clamped {
                return Err(clamped - elapsed);
            }
        }
        map.insert(rule_id.to_string(), now_ms);
        Ok(())
    }

    pub fn clear(&self) {
        self.last_sent_ms.lock().clear();
    }

    pub fn concurrency(&self) -> Arc<Semaphore> {
        Arc::clone(&self.concurrency)
    }
}

/// Validates a webhook URL: strictly `http://` or `https://`, no control chars, no embedded
/// `user:pass@` credentials in the URL itself.
pub fn validate_webhook_url(raw: &str) -> Result<String, WebhookError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WebhookError::InvalidUrl("URL cannot be empty".to_string()));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(WebhookError::InvalidUrl(
            "URL contains whitespace or control characters".to_string(),
        ));
    }
    let after_scheme = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        rest
    } else {
        return Err(WebhookError::InvalidUrl(
            "URL must start with https:// or http://".to_string(),
        ));
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(WebhookError::InvalidUrl(
            "URL is missing a host".to_string(),
        ));
    }
    if authority.contains('@') {
        return Err(WebhookError::InvalidUrl(
            "Do not embed credentials in webhook URL; store auth secrets in the OS keychain"
                .to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Constructs a structured [`WebhookPayload`], applying P1.5 [`SecretRedactor`] by default.
pub fn build_webhook_payload(
    rule_id: &str,
    trigger_name: &str,
    session_title: &str,
    matched_text: &str,
    line_excerpt: &str,
    redact_secrets: bool,
    timestamp_unix_ms: u64,
) -> WebhookPayload {
    let (final_match, final_line, redacted_count) = if redact_secrets {
        let redactor = SecretRedactor::builtin_only();
        let m_red = redactor.redact_detailed(matched_text);
        let l_red = redactor.redact_detailed(line_excerpt);
        (
            m_red.text,
            l_red.text,
            m_red.redacted_count.saturating_add(l_red.redacted_count),
        )
    } else {
        (matched_text.to_string(), line_excerpt.to_string(), 0)
    };

    let ts_i64 = i64::try_from(timestamp_unix_ms).unwrap_or(i64::MAX);
    let iso = Timestamp::from_millisecond(ts_i64)
        .map_or_else(|_| timestamp_unix_ms.to_string(), |t| t.to_string());

    WebhookPayload {
        event: "pawsh.trigger.matched".to_string(),
        rule_id: rule_id.to_string(),
        trigger_name: trigger_name.to_string(),
        session_title: session_title.to_string(),
        matched_text: final_match,
        line_excerpt: final_line,
        redacted: redact_secrets,
        redacted_secret_count: redacted_count,
        timestamp_unix_ms,
        timestamp_iso8601: iso,
    }
}

static RUSTLS_PROVIDER_INIT: OnceLock<()> = OnceLock::new();

#[expect(
    deprecated,
    reason = "pure-Rust ring provider avoids aws-lc-sys/CMake/NASM across all CI targets"
)]
fn ensure_rustls_ring_provider() {
    RUSTLS_PROVIDER_INIT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn is_loopback_webhook_url(url: &str) -> bool {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn build_pure_rust_http_client(
    timeout: Duration,
    loopback: bool,
) -> Result<reqwest::Client, WebhookError> {
    ensure_rustls_ring_provider();
    let mut builder = reqwest::Client::builder()
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Pawsh/", env!("CARGO_PKG_VERSION")));
    if loopback {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| WebhookError::Transport(e.to_string()))
}

/// Complete validated webhook delivery request dispatched asynchronously off the UI thread.
#[derive(Clone, Debug)]
pub struct WebhookDispatchRequest {
    pub session_id: SessionId,
    pub url: String,
    pub auth_mode: WebhookAuthMode,
    pub payload: WebhookPayload,
    pub timeout: Duration,
}

/// Sends `req` via pure-Rust `reqwest` (`rustls` + `ring`, redirect-safe, bounded timeout),
/// resolving any authentication secret EXCLUSIVELY from `vault` (never logged!).
pub async fn send_webhook_request(
    req: &WebhookDispatchRequest,
    vault: &WebhookCredentialVault,
    limiter: &WebhookRateLimiter,
) -> Result<u16, WebhookError> {
    let url = validate_webhook_url(&req.url)?;

    let _permit = limiter
        .concurrency()
        .acquire_owned()
        .await
        .map_err(|_| WebhookError::Transport("webhook limiter closed".to_string()))?;

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    match &req.auth_mode {
        WebhookAuthMode::None => {}
        WebhookAuthMode::BearerToken => {
            let secret = vault
                .get_secret(&req.payload.rule_id)
                .await
                .map_err(|e| WebhookError::KeychainError(e.to_string()))?
                .ok_or(WebhookError::MissingAuthSecret)?;
            let header_val = Zeroizing::new(format!("Bearer {}", secret.as_str()));
            let val = HeaderValue::from_str(header_val.as_str())
                .map_err(|_| WebhookError::InvalidHeaderName("invalid bearer value".to_string()))?;
            headers.insert(AUTHORIZATION, val);
        }
        WebhookAuthMode::CustomHeader { header_name } => {
            let clean_name = header_name.trim();
            let hname = HeaderName::from_bytes(clean_name.as_bytes())
                .map_err(|e| WebhookError::InvalidHeaderName(e.to_string()))?;
            let secret = vault
                .get_secret(&req.payload.rule_id)
                .await
                .map_err(|e| WebhookError::KeychainError(e.to_string()))?
                .ok_or(WebhookError::MissingAuthSecret)?;
            let val = HeaderValue::from_str(secret.as_str())
                .map_err(|_| WebhookError::InvalidHeaderName("invalid header value".to_string()))?;
            headers.insert(hname, val);
        }
    }

    let timeout = if req.timeout.is_zero() {
        Duration::from_secs(DEFAULT_WEBHOOK_TIMEOUT_SECS)
    } else {
        req.timeout
    };
    let client = build_pure_rust_http_client(timeout, is_loopback_webhook_url(&url))?;

    let response = client
        .post(&url)
        .headers(headers)
        .json(&req.payload)
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                WebhookError::TimedOut {
                    timeout_secs: timeout.as_secs().max(1),
                }
            } else {
                WebhookError::Transport(err.without_url().to_string())
            }
        })?;

    let status = response.status();
    if status.is_success() {
        Ok(status.as_u16())
    } else {
        let reason = status
            .canonical_reason()
            .unwrap_or("unexpected status")
            .to_string();
        Err(WebhookError::HttpStatus {
            status: status.as_u16(),
            reason,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::credentials::InMemoryCredentialStore;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_http_server(
        status_line: &'static str,
        extra_headers: &'static str,
        delay: Duration,
    ) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback mock");
        let addr = listener.local_addr().expect("local addr");
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let mut total = 0usize;
                loop {
                    let n = stream.read(&mut buf[total..]).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    total += n;
                    let text = String::from_utf8_lossy(&buf[..total]);
                    if let Some(hdr_end) = text.find("\r\n\r\n") {
                        let cl = text[..hdr_end]
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                if k.eq_ignore_ascii_case("content-length") {
                                    v.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(0);
                        if total >= hdr_end + 4 + cl {
                            break;
                        }
                    }
                    if total >= buf.len() {
                        break;
                    }
                }
                let raw_req = String::from_utf8_lossy(&buf[..total]).into_owned();
                let _ = tx.send(raw_req);
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\n{extra_headers}Content-Length: 2\r\nConnection: close\r\n\r\nok"
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://127.0.0.1:{}/hook", addr.port()), rx)
    }

    #[tokio::test]
    async fn webhook_posts_redacted_json_with_keychain_bearer_header_and_surfaces_errors() {
        let mem = Arc::new(InMemoryCredentialStore::new());
        let vault =
            WebhookCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);
        let limiter = WebhookRateLimiter::new();
        let sid = SessionId::new();

        vault
            .store_secret("rule-wh-1", Zeroizing::new("secret-token-xyz".to_string()))
            .await
            .expect("store webhook secret");

        let (url, rx) = spawn_mock_http_server("200 OK", "", Duration::ZERO).await;
        let payload = build_webhook_payload(
            "rule-wh-1",
            "Deploy Alert",
            "prod-web-01",
            "token=ghp_1234567890abcdefghij1234567890",
            "FATAL: token=ghp_1234567890abcdefghij1234567890",
            true,
            1_735_000_000_000,
        );
        assert!(payload.redacted);
        assert!(payload.redacted_secret_count >= 2);
        assert!(!payload.matched_text.contains("ghp_1234567890"));

        let req = WebhookDispatchRequest {
            session_id: sid,
            url,
            auth_mode: WebhookAuthMode::BearerToken,
            payload: payload.clone(),
            timeout: Duration::from_secs(5),
        };
        let status = send_webhook_request(&req, &vault, &limiter)
            .await
            .expect("webhook POST 200");
        assert_eq!(status, 200);

        let raw_http = rx.await.expect("received HTTP request");
        assert!(
            raw_http
                .to_ascii_lowercase()
                .contains("authorization: bearer secret-token-xyz"),
            "expected keychain bearer header in HTTP request"
        );
        let body = raw_http.split("\r\n\r\n").nth(1).unwrap_or("");
        let parsed: WebhookPayload = serde_json::from_str(body).expect("valid JSON body");
        assert_eq!(parsed.trigger_name, "Deploy Alert");
        assert_eq!(parsed.session_title, "prod-web-01");
        assert!(!parsed.matched_text.contains("ghp_1234567890"));

        // 3xx redirects must be rejected without following (Policy::none)
        let (redir_url, _rx_redir) = spawn_mock_http_server(
            "302 Found",
            "Location: http://127.0.0.1:1/should-not-follow\r\n",
            Duration::ZERO,
        )
        .await;
        let redir_req = WebhookDispatchRequest {
            session_id: sid,
            url: redir_url,
            auth_mode: WebhookAuthMode::None,
            payload: payload.clone(),
            timeout: Duration::from_secs(5),
        };
        assert!(matches!(
            send_webhook_request(&redir_req, &vault, &limiter).await,
            Err(WebhookError::HttpStatus { status: 302, .. })
        ));

        // Non-2xx status surfaces HttpStatus error
        let (err_url, _rx2) = spawn_mock_http_server("502 Bad Gateway", "", Duration::ZERO).await;
        let err_req = WebhookDispatchRequest {
            session_id: sid,
            url: err_url,
            auth_mode: WebhookAuthMode::None,
            payload: payload.clone(),
            timeout: Duration::from_secs(5),
        };
        assert!(matches!(
            send_webhook_request(&err_req, &vault, &limiter).await,
            Err(WebhookError::HttpStatus { status: 502, .. })
        ));

        // Timeout surfaces TimedOut error cleanly
        let (slow_url, _rx3) =
            spawn_mock_http_server("200 OK", "", Duration::from_millis(700)).await;
        let slow_req = WebhookDispatchRequest {
            session_id: sid,
            url: slow_url,
            auth_mode: WebhookAuthMode::None,
            payload,
            timeout: Duration::from_millis(120),
        };
        assert!(matches!(
            send_webhook_request(&slow_req, &vault, &limiter).await,
            Err(WebhookError::TimedOut { .. })
        ));
    }

    #[test]
    fn webhook_url_validation_and_rate_limiter_enforce_guards() {
        validate_webhook_url("https://hooks.example.com/abc").expect("https valid");
        validate_webhook_url("http://127.0.0.1:8080/hook").expect("http valid");
        let _ = validate_webhook_url("ftp://example.com").expect_err("ftp rejected");
        let _ = validate_webhook_url("https://user:pass@example.com/hook")
            .expect_err("embedded creds rejected");

        let limiter = WebhookRateLimiter::new();
        limiter
            .check_and_record("r1", 5_000, 10_000)
            .expect("first fire allowed");
        assert_eq!(limiter.check_and_record("r1", 5_000, 12_000), Err(3_000));
        limiter
            .check_and_record("r1", 5_000, 15_000)
            .expect("post-debounce fire allowed");
    }
}
