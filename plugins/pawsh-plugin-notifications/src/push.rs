//! Async pure-Rust Remote Push Channels for `pawsh.notifications`
//! (`ntfy`, `Generic Webhook`, `Slack`, and `Telegram`).
//!
//! ## Security & Reliability Guarantees
//! - **Pure-Rust TLS only**: `reqwest` backed by `rustls` + `ring` (zero OpenSSL / CMake).
//! - **Strict timeouts**: 10-second connect & overall request timeout.
//! - **Strict redirect rejection**: `reqwest::redirect::Policy::none()` so 3xx responses never
//!   forward auth headers, tokens, or payloads to untrusted redirect targets.
//! - **Bounded response reads**: response bodies are streamed with a hard 16 KiB cap.
//! - **OS Keychain ONLY**: ALL credentials (ntfy token, webhook auth secret, Slack webhook URL,
//!   Telegram bot token) live strictly in [`NotificationsCredentialVault`] and are wrapped in
//!   [`Zeroizing<String>`]. None of these fields exist on serialized config structs.
//! - **P1.5 Secret Redaction**: EVERY [`PushMessage`] is scrubbed through
//!   [`pawsh_core::redaction::SecretRedactor`] BEFORE constructing any channel payload!
//! - **Credential-scrubbed error surfacing**: errors are redacted against both P1.5 patterns and
//!   any in-flight secret material (such as Telegram bot tokens in URLs) before returning.
//! - **Per-channel rate limiting / debouncing**: prevents runaway log/trigger storms from
//!   flooding remote push endpoints.

use crate::credentials::{NotificationsCredentialVault, PushSecretSlot};
use jiff::Timestamp;
use parking_lot::Mutex;
use pawsh_core::redaction::SecretRedactor;
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Once;
use std::time::{Duration, Instant};
use thiserror::Error;
use zeroize::Zeroizing;

/// Strict HTTP connect & total request timeout for all remote push channels (10 seconds).
pub const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Hard upper bound on response body bytes read from any remote push server (16 KiB).
pub const MAX_PUSH_RESPONSE_BYTES: usize = 16 * 1024;

/// Minimum interval between consecutive automatic pushes on the same channel.
pub const PUSH_MIN_INTERVAL: Duration = Duration::from_secs(2);

/// Sliding 60-second burst cap per remote push channel.
pub const MAX_PUSHES_PER_MINUTE: u32 = 15;

/// Default ntfy server base URL.
pub const DEFAULT_NTFY_SERVER_URL: &str = "https://ntfy.sh";

/// Default Telegram Bot API base URL.
pub const DEFAULT_TELEGRAM_API_BASE: &str = "https://api.telegram.org";

static RUSTLS_RING_INIT: Once = Once::new();

/// Installs `rustls`'s pure-Rust `ring` crypto provider once before building any HTTP client.
#[expect(
    deprecated,
    reason = "pure-Rust ring provider avoids aws-lc-sys/CMake/NASM across all CI targets"
)]
pub fn ensure_rustls_ring_provider() {
    RUSTLS_RING_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Supported remote push delivery channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushChannelKind {
    #[default]
    Ntfy,
    Webhook,
    Slack,
    Telegram,
}

impl PushChannelKind {
    pub const ALL: [Self; 4] = [Self::Ntfy, Self::Webhook, Self::Slack, Self::Telegram];

    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Ntfy => "ntfy",
            Self::Webhook => "webhook",
            Self::Slack => "slack",
            Self::Telegram => "telegram",
        }
    }

    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Ntfy => "ntfy",
            Self::Webhook => "Webhook",
            Self::Slack => "Slack",
            Self::Telegram => "Telegram",
        }
    }

    #[inline]
    pub const fn secret_slot(self) -> PushSecretSlot {
        match self {
            Self::Ntfy => PushSecretSlot::NtfyToken,
            Self::Webhook => PushSecretSlot::WebhookAuthToken,
            Self::Slack => PushSecretSlot::SlackWebhookUrl,
            Self::Telegram => PushSecretSlot::TelegramBotToken,
        }
    }
}

/// Event classification routed to remote push channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushEventKind {
    CommandFinished,
    TriggerMatch,
    SilenceAlert,
    ActivityAlert,
    Test,
}

impl PushEventKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CommandFinished => "command_finished",
            Self::TriggerMatch => "trigger_match",
            Self::SilenceAlert => "silence_alert",
            Self::ActivityAlert => "activity_alert",
            Self::Test => "test",
        }
    }
}

/// Priority levels supported by `ntfy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NtfyPriority {
    Min,
    Low,
    #[default]
    Default,
    High,
    Urgent,
}

impl NtfyPriority {
    pub const ALL: [Self; 5] = [
        Self::Min,
        Self::Low,
        Self::Default,
        Self::High,
        Self::Urgent,
    ];

    #[inline]
    pub const fn as_header_value(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Low => "low",
            Self::Default => "default",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Min => 0,
            Self::Low => 1,
            Self::Default => 2,
            Self::High => 3,
            Self::Urgent => 4,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Min),
            1 => Some(Self::Low),
            2 => Some(Self::Default),
            3 => Some(Self::High),
            4 => Some(Self::Urgent),
            _ => None,
        }
    }
}

const fn default_true() -> bool {
    true
}

fn default_ntfy_server_url() -> String {
    DEFAULT_NTFY_SERVER_URL.to_string()
}

fn default_ntfy_tags() -> String {
    "pawsh,terminal".to_string()
}

fn default_webhook_auth_header() -> String {
    "Authorization".to_string()
}

/// Per-event-kind routing switches controlling which notification events fan out to enabled
/// remote push channels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PushRoutingConfig {
    #[serde(default = "default_true")]
    pub on_command_finished: bool,
    #[serde(default = "default_true")]
    pub on_trigger_match: bool,
    #[serde(default = "default_true")]
    pub on_silence_alert: bool,
    #[serde(default = "default_true")]
    pub on_activity_alert: bool,
}

impl Default for PushRoutingConfig {
    fn default() -> Self {
        Self {
            on_command_finished: true,
            on_trigger_match: true,
            on_silence_alert: true,
            on_activity_alert: true,
        }
    }
}

impl PushRoutingConfig {
    #[inline]
    pub const fn allows(&self, event: PushEventKind) -> bool {
        match event {
            PushEventKind::CommandFinished => self.on_command_finished,
            PushEventKind::TriggerMatch => self.on_trigger_match,
            PushEventKind::SilenceAlert => self.on_silence_alert,
            PushEventKind::ActivityAlert => self.on_activity_alert,
            PushEventKind::Test => true,
        }
    }
}

/// Non-secret configuration for `ntfy` (optional Bearer token is stored ONLY in OS keychain).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NtfyChannelConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_ntfy_server_url")]
    pub server_url: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub priority: NtfyPriority,
    #[serde(default = "default_ntfy_tags")]
    pub tags: String,
}

impl Default for NtfyChannelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: default_ntfy_server_url(),
            topic: String::new(),
            priority: NtfyPriority::Default,
            tags: default_ntfy_tags(),
        }
    }
}

/// Non-secret configuration for Generic Webhook (optional auth secret is stored ONLY in OS keychain).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebhookChannelConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_webhook_auth_header")]
    pub auth_header_name: String,
    #[serde(default = "default_true")]
    pub use_bearer_prefix: bool,
}

impl Default for WebhookChannelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            auth_header_name: default_webhook_auth_header(),
            use_bearer_prefix: true,
        }
    }
}

/// Non-secret configuration for Slack (Incoming Webhook URL is stored EXCLUSIVELY in OS keychain!).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlackChannelConfig {
    #[serde(default)]
    pub enabled: bool,
}

/// Non-secret configuration for Telegram (Bot Token is stored EXCLUSIVELY in OS keychain!).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelegramChannelConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub chat_id: String,
}

/// Persisted remote push configuration stored under `[plugins.settings."pawsh.notifications".push]`.
///
/// Contains **ZERO** secret fields: tokens and Slack webhook URLs live strictly in OS keychain.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemotePushConfig {
    #[serde(default)]
    pub routing: PushRoutingConfig,
    #[serde(default)]
    pub ntfy: NtfyChannelConfig,
    #[serde(default)]
    pub webhook: WebhookChannelConfig,
    #[serde(default)]
    pub slack: SlackChannelConfig,
    #[serde(default)]
    pub telegram: TelegramChannelConfig,
}

impl RemotePushConfig {
    #[inline]
    pub const fn is_channel_enabled(&self, channel: PushChannelKind) -> bool {
        match channel {
            PushChannelKind::Ntfy => self.ntfy.enabled,
            PushChannelKind::Webhook => self.webhook.enabled,
            PushChannelKind::Slack => self.slack.enabled,
            PushChannelKind::Telegram => self.telegram.enabled,
        }
    }

    pub fn enabled_channels(&self) -> Vec<PushChannelKind> {
        PushChannelKind::ALL
            .into_iter()
            .filter(|&c| self.is_channel_enabled(c))
            .collect()
    }

    #[inline]
    pub fn has_any_enabled_channel(&self) -> bool {
        self.ntfy.enabled || self.webhook.enabled || self.slack.enabled || self.telegram.enabled
    }
}

/// Raw unredacted push notification payload prior to mandatory P1.5 secret scrubbing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushMessage {
    pub event: PushEventKind,
    pub title: String,
    pub body: String,
    pub session: String,
    pub timestamp: String,
    pub urgent: bool,
}

impl PushMessage {
    /// Creates a push message stamped with the current UTC RFC 3339 timestamp.
    pub fn new(
        event: PushEventKind,
        title: impl Into<String>,
        body: impl Into<String>,
        session: impl Into<String>,
        urgent: bool,
    ) -> Self {
        Self {
            event,
            title: title.into(),
            body: body.into(),
            session: session.into(),
            timestamp: Timestamp::now().to_string(),
            urgent,
        }
    }

    /// Scrubs title, body, and session label through Pawsh's P1.5 [`SecretRedactor`] so
    /// terminal credentials NEVER leave the workstation via remote push channels.
    pub fn redact_with_p15(&self) -> RedactedPushMessage {
        let redactor = SecretRedactor::builtin_only();
        RedactedPushMessage {
            event: self.event,
            title: redactor.redact(&self.title),
            body: redactor.redact(&self.body),
            session: redactor.redact(&self.session),
            timestamp: self.timestamp.clone(),
            urgent: self.urgent,
        }
    }
}

/// Type-enforced P1.5-redacted push message; only this type is accepted by channel encoders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedactedPushMessage {
    pub event: PushEventKind,
    pub title: String,
    pub body: String,
    pub session: String,
    pub timestamp: String,
    pub urgent: bool,
}

/// Receipt returned on successful HTTP 2xx delivery to a remote push channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushDeliveryReceipt {
    pub channel: PushChannelKind,
    pub status_code: u16,
}

/// Explicit delivery errors surfaced to users in Settings banners/toasts and logs.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PushError {
    #[error("channel {0} is disabled")]
    Disabled(&'static str),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("required credential missing in OS keychain ({0})")]
    MissingCredential(&'static str),
    #[error("OS keychain error: {0}")]
    CredentialStore(String),
    #[error("rate limited (retry in {retry_after_ms}ms)")]
    RateLimited { retry_after_ms: u64 },
    #[error("redirect rejected (HTTP {status}) for security")]
    RedirectRejected {
        status: u16,
        location: Option<String>,
    },
    #[error("HTTP {status}: {detail}")]
    HttpStatus { status: u16, detail: String },
    #[error("remote API rejected message: {0}")]
    ApiRejected(String),
    #[error("request timed out after 10s")]
    Timeout,
    #[error("network error: {0}")]
    Network(String),
}

/// Per-channel debounce + sliding-window burst rate limiter preventing remote push storms.
#[derive(Debug)]
pub struct PushRateLimiter {
    min_interval: Duration,
    max_per_minute: u32,
    state: Mutex<HashMap<PushChannelKind, ChannelRateState>>,
}

#[derive(Clone, Copy, Debug)]
struct ChannelRateState {
    last_sent: Instant,
    window_start: Instant,
    window_count: u32,
}

impl Default for PushRateLimiter {
    fn default() -> Self {
        Self::new(PUSH_MIN_INTERVAL, MAX_PUSHES_PER_MINUTE)
    }
}

impl PushRateLimiter {
    pub fn new(min_interval: Duration, max_per_minute: u32) -> Self {
        Self {
            min_interval,
            max_per_minute,
            state: Mutex::new(HashMap::new()),
        }
    }

    /// Checks and records an attempt for `channel` at `now`.
    pub fn check_and_record(&self, channel: PushChannelKind, now: Instant) -> Result<(), u64> {
        let mut guard = self.state.lock();
        if let Some(entry) = guard.get_mut(&channel) {
            let since_last = now.saturating_duration_since(entry.last_sent);
            if since_last < self.min_interval {
                let rem = self.min_interval.saturating_sub(since_last);
                return Err(u64::try_from(rem.as_millis()).unwrap_or(u64::MAX).max(1));
            }
            if now.saturating_duration_since(entry.window_start) >= Duration::from_secs(60) {
                entry.window_start = now;
                entry.window_count = 0;
            }
            if entry.window_count >= self.max_per_minute {
                let rem = Duration::from_secs(60)
                    .saturating_sub(now.saturating_duration_since(entry.window_start));
                return Err(u64::try_from(rem.as_millis()).unwrap_or(u64::MAX).max(1));
            }
            entry.last_sent = now;
            entry.window_count = entry.window_count.saturating_add(1);
            return Ok(());
        }
        guard.insert(
            channel,
            ChannelRateState {
                last_sent: now,
                window_start: now,
                window_count: 1,
            },
        );
        Ok(())
    }

    /// Resets all rate-limit windows (e.g. on deactivation).
    pub fn clear(&self) {
        self.state.lock().clear();
    }
}

/// Async pure-Rust remote push dispatcher for ntfy, Generic Webhook, Slack, and Telegram.
#[derive(Debug)]
pub struct PushDispatcher {
    vault: NotificationsCredentialVault,
    rate_limiter: PushRateLimiter,
    timeout: Duration,
    telegram_api_base: String,
}

impl PushDispatcher {
    /// Creates a production dispatcher using `vault`, 10s timeouts, and `https://api.telegram.org`.
    pub fn new(vault: NotificationsCredentialVault) -> Self {
        Self {
            vault,
            rate_limiter: PushRateLimiter::default(),
            timeout: PUSH_HTTP_TIMEOUT,
            telegram_api_base: DEFAULT_TELEGRAM_API_BASE.to_string(),
        }
    }

    /// Returns a reference to the backing OS keychain vault.
    #[inline]
    pub fn vault(&self) -> &NotificationsCredentialVault {
        &self.vault
    }

    /// Overrides timeout and Telegram API base URL for deterministic loopback testing.
    #[cfg(test)]
    pub fn with_test_overrides(mut self, timeout: Duration, telegram_api_base: String) -> Self {
        self.timeout = timeout;
        self.telegram_api_base = telegram_api_base;
        self
    }

    /// Overrides the rate limiter parameters for deterministic tests.
    #[cfg(test)]
    pub fn with_rate_limiter(mut self, limiter: PushRateLimiter) -> Self {
        self.rate_limiter = limiter;
        self
    }

    /// Clears rate-limiter state.
    pub fn reset_rate_limits(&self) {
        self.rate_limiter.clear();
    }

    /// Delivers `message` to all enabled channels allowed by `config.routing`.
    pub async fn dispatch_routed(
        &self,
        config: &RemotePushConfig,
        message: &PushMessage,
    ) -> Vec<(PushChannelKind, Result<PushDeliveryReceipt, PushError>)> {
        if !config.routing.allows(message.event) {
            return Vec::new();
        }
        let channels = config.enabled_channels();
        if channels.is_empty() {
            return Vec::new();
        }
        let redacted = message.redact_with_p15();
        let mut results = Vec::with_capacity(channels.len());
        for channel in channels {
            let res = self
                .send_redacted_to_channel(config, channel, &redacted, false)
                .await;
            results.push((channel, res));
        }
        results
    }

    /// Delivers a single notification to `channel` (used by Settings "Send Test Notification"
    /// buttons and targeted tests). When `bypass_rate_limit` is `true`, manual user test clicks
    /// bypass the automatic event rate limiter and `enabled` check.
    pub async fn send_to_channel(
        &self,
        config: &RemotePushConfig,
        channel: PushChannelKind,
        message: &PushMessage,
        bypass_rate_limit: bool,
    ) -> Result<PushDeliveryReceipt, PushError> {
        if !bypass_rate_limit && !config.is_channel_enabled(channel) {
            return Err(PushError::Disabled(channel.display_name()));
        }
        let redacted = message.redact_with_p15();
        self.send_redacted_to_channel(config, channel, &redacted, bypass_rate_limit)
            .await
    }

    async fn send_redacted_to_channel(
        &self,
        config: &RemotePushConfig,
        channel: PushChannelKind,
        msg: &RedactedPushMessage,
        bypass_rate_limit: bool,
    ) -> Result<PushDeliveryReceipt, PushError> {
        if !bypass_rate_limit
            && let Err(retry_after_ms) = self.rate_limiter.check_and_record(channel, Instant::now())
        {
            return Err(PushError::RateLimited { retry_after_ms });
        }

        match channel {
            PushChannelKind::Ntfy => self.send_ntfy(&config.ntfy, msg).await,
            PushChannelKind::Webhook => self.send_webhook(&config.webhook, msg).await,
            PushChannelKind::Slack => self.send_slack(msg).await,
            PushChannelKind::Telegram => self.send_telegram(&config.telegram, msg).await,
        }
    }

    async fn send_ntfy(
        &self,
        cfg: &NtfyChannelConfig,
        msg: &RedactedPushMessage,
    ) -> Result<PushDeliveryReceipt, PushError> {
        let server = validate_base_http_url(&cfg.server_url, true)?;
        let topic = cfg.topic.trim().trim_matches('/');
        if topic.is_empty() {
            return Err(PushError::InvalidConfig(
                "ntfy topic must not be empty".to_string(),
            ));
        }
        if topic
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\\'))
        {
            return Err(PushError::InvalidConfig(
                "ntfy topic contains invalid URL characters".to_string(),
            ));
        }

        let target_url = format!("{server}/{topic}");
        let client = build_push_http_client(&target_url, self.timeout)?;

        let token = self
            .vault
            .get_secret(PushSecretSlot::NtfyToken)
            .await
            .map_err(|e| PushError::CredentialStore(e.to_string()))?;

        let priority = if msg.urgent {
            NtfyPriority::Urgent
        } else {
            cfg.priority
        };

        let sanitized_title = sanitize_header_value(&msg.title, 200);
        let (title_header, body_text) = if sanitized_title.is_empty() {
            let trimmed_raw = msg.title.trim();
            let body = if trimmed_raw.is_empty() {
                msg.body.clone()
            } else if msg.body.is_empty() {
                trimmed_raw.to_string()
            } else {
                format!("{trimmed_raw}\n{}", msg.body)
            };
            ("Pawsh".to_string(), body)
        } else {
            (sanitized_title, msg.body.clone())
        };

        let mut req = client
            .post(&target_url)
            .header("Title", title_header)
            .header("Priority", priority.as_header_value())
            .body(body_text);

        let clean_tags = sanitize_header_value(&cfg.tags, 160);
        if !clean_tags.is_empty() {
            req = req.header("Tags", clean_tags);
        }

        let mut active_secrets: Vec<&str> = Vec::new();
        let auth_header = token.as_ref().and_then(|t| format_bearer_value(t.as_str()));
        if let Some(ref bearer) = auth_header {
            active_secrets.push(bearer.as_str());
            if let Some(ref raw_tok) = token {
                active_secrets.push(raw_tok.as_str());
            }
            let header_val = HeaderValue::from_str(bearer.as_str()).map_err(|_| {
                PushError::InvalidConfig(
                    "ntfy token contains invalid header characters".to_string(),
                )
            })?;
            req = req.header(reqwest::header::AUTHORIZATION, header_val);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| map_reqwest_error(&e, &active_secrets))?;

        let (status, _body) = finish_response(resp, &active_secrets).await?;
        Ok(PushDeliveryReceipt {
            channel: PushChannelKind::Ntfy,
            status_code: status,
        })
    }

    async fn send_webhook(
        &self,
        cfg: &WebhookChannelConfig,
        msg: &RedactedPushMessage,
    ) -> Result<PushDeliveryReceipt, PushError> {
        let target_url = validate_http_url(&cfg.url, true)?;
        let client = build_push_http_client(&target_url, self.timeout)?;

        let secret = self
            .vault
            .get_secret(PushSecretSlot::WebhookAuthToken)
            .await
            .map_err(|e| PushError::CredentialStore(e.to_string()))?;

        let payload = json!({
            "event": msg.event.as_str(),
            "title": msg.title,
            "body": msg.body,
            "session": msg.session,
            "timestamp": msg.timestamp,
        });

        let mut req = client.post(&target_url).json(&payload);
        let mut active_secrets: Vec<&str> = Vec::new();
        let formatted_auth = secret.as_ref().and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if cfg.use_bearer_prefix && !trimmed.to_ascii_lowercase().starts_with("bearer ")
            {
                Some(Zeroizing::new(format!("Bearer {trimmed}")))
            } else {
                Some(Zeroizing::new(trimmed.to_string()))
            }
        });

        if let Some(ref val) = formatted_auth {
            active_secrets.push(val.as_str());
            if let Some(ref raw) = secret {
                active_secrets.push(raw.as_str());
            }
            let header_name_str = if cfg.auth_header_name.trim().is_empty() {
                "Authorization"
            } else {
                cfg.auth_header_name.trim()
            };
            let header_name = HeaderName::from_bytes(header_name_str.as_bytes()).map_err(|_| {
                PushError::InvalidConfig(format!("invalid auth header name `{header_name_str}`"))
            })?;
            let header_val = HeaderValue::from_str(val.as_str()).map_err(|_| {
                PushError::InvalidConfig(
                    "webhook auth secret contains invalid header characters".to_string(),
                )
            })?;
            req = req.header(header_name, header_val);
        }

        let resp = req
            .send()
            .await
            .map_err(|e| map_reqwest_error(&e, &active_secrets))?;

        let (status, _body) = finish_response(resp, &active_secrets).await?;
        Ok(PushDeliveryReceipt {
            channel: PushChannelKind::Webhook,
            status_code: status,
        })
    }

    async fn send_slack(
        &self,
        msg: &RedactedPushMessage,
    ) -> Result<PushDeliveryReceipt, PushError> {
        let webhook_url = self
            .vault
            .get_secret(PushSecretSlot::SlackWebhookUrl)
            .await
            .map_err(|e| PushError::CredentialStore(e.to_string()))?
            .ok_or(PushError::MissingCredential("Slack Incoming Webhook URL"))?;

        let validated_url = Zeroizing::new(validate_http_url(webhook_url.as_str(), false)?);
        let client = build_push_http_client(validated_url.as_str(), self.timeout)?;

        let payload = build_slack_payload(msg);
        let active_secrets = [webhook_url.as_str(), validated_url.as_str()];

        let resp = client
            .post(validated_url.as_str())
            .json(&payload)
            .send()
            .await
            .map_err(|e| map_reqwest_error(&e, &active_secrets))?;

        let (status, _body) = finish_response(resp, &active_secrets).await?;
        Ok(PushDeliveryReceipt {
            channel: PushChannelKind::Slack,
            status_code: status,
        })
    }

    async fn send_telegram(
        &self,
        cfg: &TelegramChannelConfig,
        msg: &RedactedPushMessage,
    ) -> Result<PushDeliveryReceipt, PushError> {
        let chat_id = cfg.chat_id.trim();
        if chat_id.is_empty() {
            return Err(PushError::InvalidConfig(
                "Telegram chat_id must not be empty".to_string(),
            ));
        }

        let bot_token = self
            .vault
            .get_secret(PushSecretSlot::TelegramBotToken)
            .await
            .map_err(|e| PushError::CredentialStore(e.to_string()))?
            .ok_or(PushError::MissingCredential("Telegram Bot Token"))?;

        let trimmed_token = bot_token.trim();
        if trimmed_token.is_empty()
            || trimmed_token
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\\'))
        {
            return Err(PushError::InvalidConfig(
                "Telegram bot token contains invalid characters".to_string(),
            ));
        }

        let base = validate_base_http_url(&self.telegram_api_base, false)?;
        let endpoint = Zeroizing::new(format!("{base}/bot{trimmed_token}/sendMessage"));
        let client = build_push_http_client(endpoint.as_str(), self.timeout)?;

        let text = format_telegram_text(msg);
        let payload = json!({
            "chat_id": chat_id,
            "text": text,
            "disable_web_page_preview": true,
        });

        let active_secrets = [trimmed_token, endpoint.as_str()];
        let resp = client
            .post(endpoint.as_str())
            .json(&payload)
            .send()
            .await
            .map_err(|e| map_reqwest_error(&e, &active_secrets))?;

        let (status, body) = finish_response(resp, &active_secrets).await?;
        // Telegram API may return HTTP 200 with `{"ok": false, "description": "..."}`.
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&body)
            && parsed.get("ok").and_then(serde_json::Value::as_bool) == Some(false)
        {
            let desc = parsed
                .get("description")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Telegram API returned ok=false");
            return Err(PushError::ApiRejected(scrub_error_text(
                desc,
                &active_secrets,
            )));
        }

        Ok(PushDeliveryReceipt {
            channel: PushChannelKind::Telegram,
            status_code: status,
        })
    }
}

/// Builds a Slack Block Kit JSON payload `{ text, blocks }` from a P1.5-redacted message.
pub fn build_slack_payload(msg: &RedactedPushMessage) -> serde_json::Value {
    let header_text = truncate_chars(&msg.title, 150);
    let fallback_text = format!("[Pawsh] {} — {} ({})", msg.title, msg.body, msg.session);
    let body_md = escape_slack_mrkdwn(&msg.body);
    let session_md = escape_slack_mrkdwn(&msg.session);
    let context_md = format!(
        "*Event:* `{}`  |  *Session:* {}  |  *Time:* {}",
        msg.event.as_str(),
        session_md,
        msg.timestamp
    );
    json!({
        "text": fallback_text,
        "blocks": [
            {
                "type": "header",
                "text": {
                    "type": "plain_text",
                    "text": header_text,
                    "emoji": true
                }
            },
            {
                "type": "section",
                "text": {
                    "type": "mrkdwn",
                    "text": body_md
                }
            },
            {
                "type": "context",
                "elements": [
                    {
                        "type": "mrkdwn",
                        "text": context_md
                    }
                ]
            }
        ]
    })
}

fn format_telegram_text(msg: &RedactedPushMessage) -> String {
    format!(
        "[Pawsh · {}]\n{}\n{}\nSession: {}\n{}",
        msg.event.as_str(),
        msg.title,
        msg.body,
        msg.session,
        msg.timestamp
    )
}

fn escape_slack_mrkdwn(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        input.to_string()
    } else {
        let mut out: String = input.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn format_bearer_value(raw: &str) -> Option<Zeroizing<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.to_ascii_lowercase().starts_with("bearer ") {
        Some(Zeroizing::new(trimmed.to_string()))
    } else {
        Some(Zeroizing::new(format!("Bearer {trimmed}")))
    }
}

/// Strips CR/LF/control and non-ASCII bytes so HTTP header construction never fails or injects
/// headers, and truncates to `max_chars` using pure ASCII `"..."`.
fn sanitize_header_value(raw: &str, max_chars: usize) -> String {
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || !c.is_ascii() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.len() <= max_chars {
        collapsed
    } else if max_chars <= 3 {
        collapsed.chars().take(max_chars).collect()
    } else {
        let mut out: String = collapsed.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    }
}

#[inline]
fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Validates a full HTTP(S) endpoint URL while preserving any trailing path slash.
///
/// - Rejects empty strings, control characters, embedded `user:pass@` URL credentials, and
///   unsupported schemes.
/// - Always permits `https://` and loopback `http://` (`127.0.0.1` / `localhost` / `[::1]`).
/// - When `allow_self_hosted_http` is `false` (Slack / Telegram), non-loopback `http://` is rejected.
pub fn validate_http_url(raw: &str, allow_self_hosted_http: bool) -> Result<String, PushError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PushError::InvalidConfig(
            "URL must not be empty".to_string(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(PushError::InvalidConfig(
            "URL contains control characters".to_string(),
        ));
    }
    let parsed =
        Url::parse(trimmed).map_err(|e| PushError::InvalidConfig(format!("invalid URL: {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PushError::InvalidConfig(
            "URL must not contain embedded username or password; store credentials in the OS keychain"
                .to_string(),
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| PushError::InvalidConfig("URL is missing host".to_string()))?;

    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback_host(host) || allow_self_hosted_http => {}
        "http" => {
            return Err(PushError::InvalidConfig(
                "HTTPS is required for remote push endpoints".to_string(),
            ));
        }
        other => {
            return Err(PushError::InvalidConfig(format!(
                "unsupported URL scheme `{other}`"
            )));
        }
    }

    Ok(trimmed.to_string())
}

/// Validates a base HTTP(S) server URL (such as `ntfy.server_url` or Telegram API base) and
/// trims any trailing `/` so path segments can be appended cleanly without double slashes.
pub fn validate_base_http_url(
    raw: &str,
    allow_self_hosted_http: bool,
) -> Result<String, PushError> {
    let validated = validate_http_url(raw, allow_self_hosted_http)?;
    Ok(validated.trim_end_matches('/').to_string())
}

fn build_push_http_client(url: &str, timeout: Duration) -> Result<Client, PushError> {
    ensure_rustls_ring_provider();
    let is_loopback = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false);

    let mut builder = Client::builder()
        .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(timeout)
        .timeout(timeout);
    if is_loopback {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| PushError::Network(format!("failed to initialize HTTP client: {e}")))
}

async fn read_bounded_body(
    mut response: reqwest::Response,
    active_secrets: &[&str],
) -> Result<String, PushError> {
    let mut buf = Vec::with_capacity(512);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| map_reqwest_error(&e, active_secrets))?
    {
        let remaining = MAX_PUSH_RESPONSE_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= MAX_PUSH_RESPONSE_BYTES {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

async fn finish_response(
    response: reqwest::Response,
    active_secrets: &[&str],
) -> Result<(u16, String), PushError> {
    let status = response.status();
    if status.is_redirection() {
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|s| scrub_error_text(s, active_secrets));
        return Err(PushError::RedirectRejected {
            status: status.as_u16(),
            location,
        });
    }

    let body = read_bounded_body(response, active_secrets).await?;
    if !status.is_success() {
        let snippet = truncate_chars(body.trim(), 200);
        let detail = if snippet.is_empty() {
            status
                .canonical_reason()
                .unwrap_or("request failed")
                .to_string()
        } else {
            scrub_error_text(&snippet, active_secrets)
        };
        return Err(PushError::HttpStatus {
            status: status.as_u16(),
            detail,
        });
    }
    Ok((status.as_u16(), body))
}

fn map_reqwest_error(err: &reqwest::Error, active_secrets: &[&str]) -> PushError {
    if err.is_timeout() {
        return PushError::Timeout;
    }
    PushError::Network(scrub_error_text(&err.to_string(), active_secrets))
}

/// Scrubs both in-flight channel secrets (e.g. Telegram bot token or Slack webhook URL) AND P1.5
/// redaction patterns from any error string before surfacing to UI or logs.
pub fn scrub_error_text(raw: &str, active_secrets: &[&str]) -> String {
    let mut cleaned = raw.to_string();
    for secret in active_secrets {
        if !secret.is_empty() && cleaned.contains(secret) {
            cleaned = cleaned.replace(secret, "[REDACTED_CREDENTIAL]");
        }
    }
    SecretRedactor::builtin_only().redact(&cleaned)
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
