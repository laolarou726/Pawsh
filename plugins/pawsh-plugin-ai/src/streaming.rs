//! Pure-Rust incremental SSE / NDJSON streaming transport, bounded buffer protection,
//! cancellation handles, and reusable streaming domain types for `pawsh.ai`.
//!
//! Built directly on `reqwest::Response::chunk().await` (`rustls` + `ring`, zero OpenSSL / C
//! dependencies) with:
//! - Strict line, SSE event, and total response size caps ([`StreamLimits`]).
//! - Per-chunk idle timeout + overall request deadline ([`StreamTimeouts`]).
//! - Defense-in-depth P1.5 [`pawsh_core::SecretRedactor`] scrubbing on every outbound request.
//! - Automatic OpenAI-compatible fallback when a server rejects `stream_options` (HTTP 400/422)
//!   or responds with non-SSE `application/json`.
//! - Inline `<think>...</think>` / `<thinking>...</thinking>` separation routed through
//!   [`ThinkStreamParser`] alongside structured provider reasoning channels.
//! - Immediate cooperative + abortive cancellation via [`StreamingHandle`] & [`StreamCancelToken`].

use crate::config::{AiConfig, AiProviderKind};
use crate::providers::{
    AiError, ChatRequestSpec, MultiTurnChatRequestSpec, ProviderChatMessage,
    build_chat_request_with_options, build_multi_turn_chat_request_with_options,
    build_streaming_http_client, extract_error_detail, is_loopback_host,
};
use crate::retry::{
    RetryPolicy, RetryStatus, is_retryable_status, is_retryable_transport_error, next_jitter_seed,
    sleep_with_cancel,
};
use crate::state::AiOverlayMode;
use crate::streaming_parsers::{ProviderStreamDecoder, parse_non_sse_json_fallback};
use crate::thinking::ThinkStreamParser;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use zeroize::Zeroizing;

/// Default maximum byte length of any single SSE or NDJSON line (256 KiB).
pub const MAX_SSE_LINE_BYTES: usize = 256 * 1024;
/// Default maximum byte length of an assembled multi-line SSE `data:` frame (512 KiB).
pub const MAX_SSE_EVENT_BYTES: usize = 512 * 1024;
/// Default maximum cumulative raw bytes accepted from a single AI stream (4 MiB).
pub const MAX_STREAM_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// Hard byte-size limits protecting against malformed or runaway provider streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamLimits {
    /// Maximum byte length of any single SSE or NDJSON line.
    pub line: usize,
    /// Maximum byte length of an assembled multi-line SSE `data:` frame.
    pub event: usize,
    /// Maximum cumulative raw bytes accepted from a single AI stream.
    pub response: usize,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            line: MAX_SSE_LINE_BYTES,
            event: MAX_SSE_EVENT_BYTES,
            response: MAX_STREAM_RESPONSE_BYTES,
        }
    }
}

/// Overall request deadline and per-chunk idle timeout for an AI streaming request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamTimeouts {
    pub overall: Duration,
    pub chunk_idle: Duration,
}

impl StreamTimeouts {
    pub fn from_config(config: &AiConfig) -> Self {
        let overall_secs = config.timeout_secs.clamp(5, 180);
        let idle_secs = (overall_secs / 2).clamp(5, 30).min(overall_secs);
        Self {
            overall: Duration::from_secs(overall_secs),
            chunk_idle: Duration::from_secs(idle_secs),
        }
    }

    /// Computes streaming timeouts for an AI Agent planning turn from `config.max_agent_timeout_secs`.
    ///
    /// Both the overall turn deadline and the per-header / per-chunk wait honor the configured
    /// agent max timeout so slow reasoning or local models are not prematurely cut off at 30s
    /// while guaranteeing every planning turn terminates within `max_agent_timeout_secs`.
    pub fn for_agent(config: &AiConfig) -> Self {
        let overall = config.max_agent_timeout();
        Self {
            overall,
            chunk_idle: overall,
        }
    }
}

/// Incremental visible text or reasoning delta emitted during an AI streaming response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamDelta {
    /// Visible assistant output token(s), stripped of inline `<think>` / `<thinking>` tags.
    Text(String),
    /// Structured or inline `<think>` reasoning/thinking token(s).
    Reasoning(String),
}

/// Normalized token usage counts reported by providers (reusable by P3.2 / P3.3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamUsage {
    /// Prompt / input token count (includes cached input tokens when reported).
    pub input: Option<u64>,
    /// Generated / completion token count.
    pub output: Option<u64>,
    /// Reasoning / thinking token count when separately reported.
    pub reasoning: Option<u64>,
    /// Cached / prompt-cache read input token count when reported.
    #[serde(default)]
    pub cached_input: Option<u64>,
    /// Total combined token count.
    pub total: Option<u64>,
}

impl StreamUsage {
    pub fn merge_from(&mut self, other: &Self) {
        if other.input.is_some() {
            self.input = other.input;
        }
        if other.output.is_some() {
            self.output = other.output;
        }
        if other.reasoning.is_some() {
            self.reasoning = other.reasoning;
        }
        if other.cached_input.is_some() {
            self.cached_input = other.cached_input;
        }
        if other.total.is_some() {
            self.total = other.total;
        } else if let (Some(i), Some(o)) = (self.input, self.output) {
            self.total = Some(i.saturating_add(o));
        }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.input.is_none()
            && self.output.is_none()
            && self.reasoning.is_none()
            && self.cached_input.is_none()
            && self.total.is_none()
    }
}

/// Normalized events emitted incrementally during a streaming AI provider call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    /// Request encountered a retryable pre-stream HTTP 429 / 5xx or transport failure and is
    /// sleeping before retrying (never emitted after streaming tokens begin arriving).
    Retrying(RetryStatus),
    /// Incremental visible text or reasoning delta.
    Delta(StreamDelta),
    /// Token usage update (may arrive at stream start, stream end, or both).
    Usage(StreamUsage),
    /// Provider finished streaming cleanly.
    Done { finish_reason: Option<String> },
    /// Provider emitted an in-stream error event (e.g. Anthropic `event: error`).
    Error(AiError),
}

/// Accumulated result of a completed or cancelled streaming request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamCompletion {
    /// Accumulated visible response text (guaranteed free of `<think>` reasoning blocks).
    pub text: String,
    /// Accumulated structured + inline reasoning text.
    pub reasoning: String,
    /// Aggregated token usage metadata when reported by the provider.
    pub usage: Option<StreamUsage>,
    /// Provider finish/stop reason when available.
    pub finish_reason: Option<String>,
    /// `true` when cancelled early via [`StreamCancelToken`] / [`StreamingHandle`].
    pub cancelled: bool,
}

/// Lifecycle phase of the AI overlay's live streaming view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiStreamPhase {
    #[default]
    Idle,
    Streaming,
    Stopped,
    Completed,
}

/// UI-facing streaming & collapsible reasoning state captured into [`crate::overlay::AiOverlaySnapshot`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiStreamViewState {
    pub phase: AiStreamPhase,
    pub mode: Option<AiOverlayMode>,
    pub visible_text: String,
    pub reasoning_text: String,
    pub is_thinking_active: bool,
    pub reasoning_expanded: bool,
    pub retry_status: Option<RetryStatus>,
    pub usage: Option<StreamUsage>,
    pub finish_reason: Option<String>,
}

impl AiStreamViewState {
    pub fn reset_for_stream(&mut self, mode: AiOverlayMode) {
        self.phase = AiStreamPhase::Streaming;
        self.mode = Some(mode);
        self.visible_text.clear();
        self.reasoning_text.clear();
        self.is_thinking_active = false;
        self.reasoning_expanded = false;
        self.retry_status = None;
        self.usage = None;
        self.finish_reason = None;
    }

    pub fn has_reasoning(&self) -> bool {
        !self.reasoning_text.trim().is_empty()
            || (self.phase == AiStreamPhase::Streaming && self.is_thinking_active)
    }

    pub fn reasoning_char_count(&self) -> usize {
        self.reasoning_text.chars().count()
    }
}

/// Cloneable cooperative cancellation token passed into [`execute_chat_stream`].
#[derive(Clone, Debug, Default)]
pub struct StreamCancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl StreamCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// Triggers cancellation and wakes any task awaiting [`Self::cancelled`].
    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Resolves immediately if already cancelled, or as soon as [`Self::cancel`] is called.
    ///
    /// Pins and enables the `Notify` waiter BEFORE checking the atomic flag so no wakeup can
    /// ever be lost across concurrent threads.
    pub async fn cancelled(&self) {
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// Unique RAII handle owning an in-flight streaming request and its Tokio [`AbortHandle`].
///
/// Calling [`Self::cancel`] or dropping the handle immediately signals cooperative cancellation
/// AND aborts the spawned task so zero orphaned HTTP streams or Tokio tasks remain.
#[derive(Debug)]
pub struct StreamingHandle {
    request_id: u64,
    token: StreamCancelToken,
    abort_handle: Option<AbortHandle>,
    disarmed: bool,
}

impl StreamingHandle {
    pub fn new(
        request_id: u64,
        token: StreamCancelToken,
        abort_handle: Option<AbortHandle>,
    ) -> Self {
        Self {
            request_id,
            token,
            abort_handle,
            disarmed: false,
        }
    }

    #[inline]
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Immediately cancels the in-flight stream and aborts the backing Tokio task (if any).
    pub fn cancel(&self) {
        self.token.cancel();
        if let Some(abort) = &self.abort_handle {
            abort.abort();
        }
    }

    /// Disarms both cooperative cancellation and task abort after the task finishes naturally so
    /// dropping the handle from within the task never cancels or self-aborts subsequent steps.
    pub fn disarm_on_completion(mut self) {
        self.disarmed = true;
        self.abort_handle = None;
    }
}

impl Drop for StreamingHandle {
    fn drop(&mut self) {
        if !self.disarmed {
            self.cancel();
        }
    }
}

/// Bundled limits, timeout, and retry policies passed to [`execute_chat_stream_with_options`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamExecOptions {
    pub limits: StreamLimits,
    pub timeouts: StreamTimeouts,
    pub retry: RetryPolicy,
}

impl StreamExecOptions {
    pub fn from_config(config: &AiConfig) -> Self {
        Self {
            limits: StreamLimits::default(),
            timeouts: StreamTimeouts::from_config(config),
            retry: RetryPolicy::from_config(config),
        }
    }

    /// Builds streaming execution options for an AI Agent planning turn using
    /// [`StreamTimeouts::for_agent`].
    pub fn for_agent(config: &AiConfig) -> Self {
        Self {
            limits: StreamLimits::default(),
            timeouts: StreamTimeouts::for_agent(config),
            retry: RetryPolicy::from_config(config),
        }
    }
}

/// Executes a streaming chat completion request across any of the 5 BYOK providers using
/// `reqwest::Response::chunk().await` with default [`StreamLimits`] and config-derived timeouts.
///
/// Applies a final defense-in-depth P1.5 [`pawsh_core::SecretRedactor`] pass on `user_prompt`
/// before transmitting any bytes over the network.
pub async fn execute_chat_stream<F>(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
    cancel: &StreamCancelToken,
    on_event: F,
) -> Result<StreamCompletion, AiError>
where
    F: FnMut(StreamEvent),
{
    execute_chat_stream_with_options(
        config,
        api_key,
        system_prompt,
        user_prompt,
        cancel,
        StreamExecOptions::from_config(config),
        on_event,
    )
    .await
}

/// Full-control variant of [`execute_chat_stream`] accepting custom [`StreamExecOptions`]
/// (ideal for P3.3 limits/retry orchestration and deterministic tests).
pub async fn execute_chat_stream_with_options<F>(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    user_prompt: &str,
    cancel: &StreamCancelToken,
    options: StreamExecOptions,
    on_event: F,
) -> Result<StreamCompletion, AiError>
where
    F: FnMut(StreamEvent),
{
    if cancel.is_cancelled() {
        return Ok(StreamCompletion {
            cancelled: true,
            ..StreamCompletion::default()
        });
    }
    let profile = config.active_profile();
    let safe_user_prompt = config.build_redactor().redact(user_prompt);
    execute_prepared_stream_with_options(
        config.provider,
        cancel,
        options,
        |include_stream_options| {
            build_chat_request_with_options(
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
                true,
                include_stream_options,
            )
        },
        on_event,
    )
    .await
}

/// Executes a streaming multi-turn chat completion request across any of the 5 BYOK providers.
///
/// Applies a final defense-in-depth P1.5 [`pawsh_core::SecretRedactor`] pass on EVERY turn in
/// `messages` before transmitting any bytes over the network, and inherits P3.3 per-provider
/// `max_tokens`/`temperature` limits and pre-stream 429/5xx `Retry-After` backoff.
pub async fn execute_multi_turn_chat_stream<F>(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    messages: &[ProviderChatMessage],
    cancel: &StreamCancelToken,
    on_event: F,
) -> Result<StreamCompletion, AiError>
where
    F: FnMut(StreamEvent),
{
    execute_multi_turn_chat_stream_with_options(
        config,
        api_key,
        system_prompt,
        messages,
        cancel,
        StreamExecOptions::from_config(config),
        on_event,
    )
    .await
}

/// Full-control variant of [`execute_multi_turn_chat_stream`] accepting custom [`StreamExecOptions`].
pub async fn execute_multi_turn_chat_stream_with_options<F>(
    config: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    system_prompt: &str,
    messages: &[ProviderChatMessage],
    cancel: &StreamCancelToken,
    options: StreamExecOptions,
    on_event: F,
) -> Result<StreamCompletion, AiError>
where
    F: FnMut(StreamEvent),
{
    if cancel.is_cancelled() {
        return Ok(StreamCompletion {
            cancelled: true,
            ..StreamCompletion::default()
        });
    }
    if messages.is_empty() {
        return Err(AiError::InvalidConfig(
            "conversation must contain at least one message".to_string(),
        ));
    }

    let profile = config.active_profile();
    let redactor = config.build_redactor();
    let safe_messages: Vec<ProviderChatMessage> = messages
        .iter()
        .map(|m| ProviderChatMessage {
            role: m.role,
            content: redactor.redact(&m.content),
        })
        .collect();

    execute_prepared_stream_with_options(
        config.provider,
        cancel,
        options,
        |include_stream_options| {
            build_multi_turn_chat_request_with_options(
                &MultiTurnChatRequestSpec {
                    provider: config.provider,
                    base_url: &profile.base_url,
                    model: &profile.model,
                    max_tokens: profile.max_tokens,
                    temperature: profile.temperature,
                    api_key,
                    allow_insecure_http: config.allow_insecure_http,
                    system_prompt,
                    messages: &safe_messages,
                },
                true,
                include_stream_options,
            )
        },
        on_event,
    )
    .await
}

async fn execute_prepared_stream_with_options<B, F>(
    provider: AiProviderKind,
    cancel: &StreamCancelToken,
    options: StreamExecOptions,
    mut build_request: B,
    mut on_event: F,
) -> Result<StreamCompletion, AiError>
where
    B: FnMut(bool) -> Result<crate::providers::PreparedHttpRequest, AiError>,
    F: FnMut(StreamEvent),
{
    let limits = options.limits;
    let timeouts = options.timeouts;
    let retry_policy = options.retry;
    let started = Instant::now();
    let deadline = started + timeouts.overall;
    let jitter_seed = next_jitter_seed();

    let mut include_stream_options = matches!(
        provider,
        AiProviderKind::OpenAi | AiProviderKind::OpenAiCompatible
    );
    let mut retry_attempt: u32 = 0;

    let resp = loop {
        let prepared = build_request(include_stream_options)?;

        let is_loopback = Url::parse(&prepared.url)
            .ok()
            .and_then(|u| u.host_str().map(is_loopback_host))
            .unwrap_or(false);
        let client = build_streaming_http_client(is_loopback)?;

        let mut req = client.post(&prepared.url);
        for (k, v) in &prepared.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let remaining = remaining_until(deadline)?;
        let send_wait = timeouts.chunk_idle.min(remaining);
        let response = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                return Ok(StreamCompletion {
                    cancelled: true,
                    ..StreamCompletion::default()
                });
            }
            res = tokio::time::timeout(send_wait, req.json(&prepared.body).send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        if retry_attempt < retry_policy.max_retries
                            && is_retryable_transport_error(&e)
                        {
                            retry_attempt += 1;
                            let delay = retry_policy.compute_delay(
                                retry_attempt,
                                None,
                                SystemTime::now(),
                                jitter_seed,
                            );
                            let rem = deadline.saturating_duration_since(Instant::now());
                            if delay.wait < rem {
                                on_event(StreamEvent::Retrying(RetryStatus {
                                    attempt: retry_attempt,
                                    max_retries: retry_policy.max_retries,
                                    wait: delay.wait,
                                    status_code: None,
                                    from_retry_after: false,
                                }));
                                if !sleep_with_cancel(delay.wait, cancel).await {
                                    return Ok(StreamCompletion {
                                        cancelled: true,
                                        ..StreamCompletion::default()
                                    });
                                }
                                continue;
                            }
                        }
                        return Err(AiError::Network(e.to_string()));
                    }
                    Err(_) => {
                        return Err(AiError::Timeout(
                            "timed out waiting for provider response headers".to_string(),
                        ));
                    }
                }
            }
        };

        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            break response;
        }

        // Transient HTTP 429 / 5xx retry with Retry-After + exponential backoff + jitter
        // (strictly pre-stream: never retried once 2xx streaming tokens start arriving).
        if is_retryable_status(status) && retry_attempt < retry_policy.max_retries {
            let retry_after_header = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(ToString::to_string);
            let delay = retry_policy.compute_delay(
                retry_attempt + 1,
                retry_after_header.as_deref(),
                SystemTime::now(),
                jitter_seed,
            );
            let rem = deadline.saturating_duration_since(Instant::now());
            if delay.wait < rem {
                drop(response);
                retry_attempt += 1;
                on_event(StreamEvent::Retrying(RetryStatus {
                    attempt: retry_attempt,
                    max_retries: retry_policy.max_retries,
                    wait: delay.wait,
                    status_code: Some(status),
                    from_retry_after: delay.from_retry_after,
                }));
                if !sleep_with_cancel(delay.wait, cancel).await {
                    return Ok(StreamCompletion {
                        cancelled: true,
                        ..StreamCompletion::default()
                    });
                }
                continue;
            }
        }

        let err_body = read_bounded_body(
            response,
            cancel,
            deadline,
            timeouts.chunk_idle,
            limits.event.min(64 * 1024),
        )
        .await?;

        let Some(err_text) = err_body else {
            return Ok(StreamCompletion {
                cancelled: true,
                ..StreamCompletion::default()
            });
        };

        // Graceful fallback for OpenAI-compatible servers that reject `stream_options`.
        let lower_err = err_text.to_ascii_lowercase();
        let rejected_stream_options = lower_err.contains("stream_options")
            || lower_err.contains("stream options")
            || lower_err.contains("additional properties")
            || lower_err.contains("unknown field")
            || lower_err.contains("extra_forbidden");
        if provider == AiProviderKind::OpenAiCompatible
            && include_stream_options
            && matches!(status, 400 | 422)
            && rejected_stream_options
        {
            include_stream_options = false;
            continue;
        }

        let detail = extract_error_detail(&err_text);
        return Err(AiError::HttpStatus { status, detail });
    };

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut completion = StreamCompletion::default();
    let mut think_parser = ThinkStreamParser::new();

    // Non-SSE JSON fallback (for OpenAI-compatible gateways/servers ignoring `"stream": true`).
    // Ollama uses NDJSON where single JSON objects are already valid NDJSON lines.
    if provider != AiProviderKind::Ollama
        && content_type.contains("json")
        && !content_type.contains("event-stream")
    {
        let body_opt =
            read_bounded_body(resp, cancel, deadline, timeouts.chunk_idle, limits.response).await?;
        let Some(raw_body) = body_opt else {
            completion.cancelled = true;
            return Ok(completion);
        };
        let raw_events = parse_non_sse_json_fallback(provider, &raw_body)?;
        dispatch_raw_events(
            raw_events,
            &mut think_parser,
            &mut completion,
            &mut on_event,
        )?;
        flush_think_parser(&mut think_parser, &mut completion, &mut on_event);
        return Ok(completion);
    }

    let mut decoder = ProviderStreamDecoder::new(provider, limits);
    let mut total_bytes = 0usize;
    let mut resp = resp;

    loop {
        if cancel.is_cancelled() {
            completion.cancelled = true;
            drop(resp);
            flush_think_parser(&mut think_parser, &mut completion, &mut on_event);
            return Ok(completion);
        }

        let remaining = remaining_until(deadline)?;
        let wait = timeouts.chunk_idle.min(remaining);

        let chunk_opt = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                completion.cancelled = true;
                drop(resp);
                flush_think_parser(&mut think_parser, &mut completion, &mut on_event);
                return Ok(completion);
            }
            res = tokio::time::timeout(wait, resp.chunk()) => {
                match res {
                    Ok(Ok(opt)) => opt,
                    Ok(Err(e)) => return Err(AiError::Network(e.to_string())),
                    Err(_) => {
                        let msg = if Instant::now() >= deadline {
                            "overall AI stream timeout exceeded"
                        } else {
                            "AI stream idle timeout waiting for next chunk"
                        };
                        return Err(AiError::Timeout(msg.to_string()));
                    }
                }
            }
        };

        let Some(chunk) = chunk_opt else {
            break;
        };

        total_bytes = total_bytes.saturating_add(chunk.len());
        if total_bytes > limits.response {
            return Err(AiError::StreamLimitExceeded(format!(
                "stream exceeded maximum response size of {} bytes",
                limits.response
            )));
        }

        let raw_events = decoder.push_bytes(&chunk)?;
        let done = dispatch_raw_events(
            raw_events,
            &mut think_parser,
            &mut completion,
            &mut on_event,
        )?;
        if done {
            drop(resp);
            return Ok(completion);
        }
    }

    let tail_events = decoder.finish()?;
    dispatch_raw_events(
        tail_events,
        &mut think_parser,
        &mut completion,
        &mut on_event,
    )?;
    flush_think_parser(&mut think_parser, &mut completion, &mut on_event);
    Ok(completion)
}

fn remaining_until(deadline: Instant) -> Result<Duration, AiError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| AiError::Timeout("overall AI stream timeout exceeded".to_string()))
}

pub(crate) async fn read_bounded_body(
    mut resp: reqwest::Response,
    cancel: &StreamCancelToken,
    deadline: Instant,
    chunk_idle: Duration,
    max_bytes: usize,
) -> Result<Option<String>, AiError> {
    let mut buf = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let remaining = remaining_until(deadline)?;
        let wait = chunk_idle.min(remaining);
        let chunk_opt = tokio::select! {
            biased;
            () = cancel.cancelled() => return Ok(None),
            res = tokio::time::timeout(wait, resp.chunk()) => {
                match res {
                    Ok(Ok(opt)) => opt,
                    Ok(Err(e)) => return Err(AiError::Network(e.to_string())),
                    Err(_) => {
                        return Err(AiError::Timeout(
                            "timed out reading provider response body".to_string(),
                        ));
                    }
                }
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AiError::StreamLimitExceeded(format!(
                "provider response exceeded maximum size of {max_bytes} bytes"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

/// Applies inline `<think>` filtering to raw provider events, updates `completion`, and invokes
/// `on_event`. Returns `Ok(true)` once [`StreamEvent::Done`] has been emitted.
fn dispatch_raw_events<F>(
    raw_events: Vec<StreamEvent>,
    think_parser: &mut ThinkStreamParser,
    completion: &mut StreamCompletion,
    on_event: &mut F,
) -> Result<bool, AiError>
where
    F: FnMut(StreamEvent),
{
    for ev in raw_events {
        match ev {
            StreamEvent::Retrying(rs) => {
                on_event(StreamEvent::Retrying(rs));
            }
            StreamEvent::Delta(StreamDelta::Reasoning(r)) => {
                let split = think_parser.push_reasoning(&r);
                if !split.reasoning.is_empty() {
                    completion.reasoning.push_str(&split.reasoning);
                    on_event(StreamEvent::Delta(StreamDelta::Reasoning(split.reasoning)));
                }
            }
            StreamEvent::Delta(StreamDelta::Text(t)) => {
                let split = think_parser.push_text(&t);
                if !split.reasoning.is_empty() {
                    completion.reasoning.push_str(&split.reasoning);
                    on_event(StreamEvent::Delta(StreamDelta::Reasoning(split.reasoning)));
                }
                if !split.visible.is_empty() {
                    completion.text.push_str(&split.visible);
                    on_event(StreamEvent::Delta(StreamDelta::Text(split.visible)));
                }
            }
            StreamEvent::Usage(u) => {
                completion
                    .usage
                    .get_or_insert_with(StreamUsage::default)
                    .merge_from(&u);
                on_event(StreamEvent::Usage(u));
            }
            StreamEvent::Done { finish_reason } => {
                flush_think_parser(think_parser, completion, on_event);
                if finish_reason.is_some() {
                    completion.finish_reason.clone_from(&finish_reason);
                }
                on_event(StreamEvent::Done { finish_reason });
                return Ok(true);
            }
            StreamEvent::Error(err) => {
                on_event(StreamEvent::Error(err.clone()));
                return Err(err);
            }
        }
    }
    Ok(false)
}

fn flush_think_parser<F>(
    think_parser: &mut ThinkStreamParser,
    completion: &mut StreamCompletion,
    on_event: &mut F,
) where
    F: FnMut(StreamEvent),
{
    let flushed = think_parser.finish();
    if !flushed.reasoning.is_empty() {
        completion.reasoning.push_str(&flushed.reasoning);
        on_event(StreamEvent::Delta(StreamDelta::Reasoning(
            flushed.reasoning,
        )));
    }
    if !flushed.visible.is_empty() {
        completion.text.push_str(&flushed.visible);
        on_event(StreamEvent::Delta(StreamDelta::Text(flushed.visible)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn loopback_streaming_delivers_incremental_chunks_and_redacts_secrets_on_wire() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let gate = Arc::new(Notify::new());
        let gate_srv = Arc::clone(&gate);

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.expect("read req");
            let wire = String::from_utf8_lossy(&buf[..n]).into_owned();

            // Write HTTP headers + first SSE chunk containing split `<th` + reasoning + partial JSON
            let head = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Cache-Control: no-cache\r\n",
                "Connection: close\r\n\r\n"
            );
            sock.write_all(head.as_bytes()).await.expect("write head");
            sock.write_all(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"<th\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ink>plan</think>{\\\"command\\\":\\\"ls\"}}]}\n\n",
            )
            .await
            .expect("write chunk 1");
            sock.flush().await.expect("flush chunk 1");

            // Wait until client confirms chunk 1 arrived BEFORE sending chunk 2!
            gate_srv.notified().await;

            sock.write_all(
                b"data: {\"choices\":[{\"delta\":{\"content\":\" -la\\\"}\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":8,\"total_tokens\":20}}\n\ndata: [DONE]\n\n",
            )
            .await
            .expect("write chunk 2");
            sock.flush().await.expect("flush chunk 2");
            wire
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let cancel = StreamCancelToken::new();
        let mut seen_events = Vec::new();
        let gate_client = Arc::clone(&gate);
        let mut released_gate = false;

        let completion = execute_chat_stream(
            &cfg,
            None,
            "sys",
            "list files ignoring password=TopSecretStream99 and AKIAIOSFODNN7EXAMPLE",
            &cancel,
            |ev| {
                if let StreamEvent::Delta(StreamDelta::Text(ref t)) = ev
                    && t.contains("ls")
                    && !released_gate
                {
                    released_gate = true;
                    gate_client.notify_one();
                }
                seen_events.push(ev);
            },
        )
        .await
        .expect("stream succeeds");

        let wire = server.await.expect("server join");
        assert!(
            released_gate,
            "chunk 1 must arrive incrementally before chunk 2 is sent"
        );
        assert!(!completion.cancelled);
        assert_eq!(completion.reasoning, "plan");
        assert_eq!(completion.text, r#"{"command":"ls -la"}"#);
        assert_eq!(completion.finish_reason.as_deref(), Some("stop"));
        assert_eq!(
            completion.usage,
            Some(StreamUsage {
                input: Some(12),
                output: Some(8),
                reasoning: None,
                cached_input: None,
                total: Some(20),
            })
        );
        assert!(
            seen_events
                .iter()
                .any(|ev| matches!(ev, StreamEvent::Done { .. })),
            "callback should observe terminal Done event"
        );
        // Verify P1.5 redaction ran on the wire request
        assert!(!wire.contains("TopSecretStream99"));
        assert!(!wire.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(wire.contains("\"stream\":true"));
    }

    #[tokio::test]
    async fn loopback_cancellation_aborts_mid_stream_without_hanging_and_preserves_partial_text() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let _server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;

            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock
                .write_all(
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"partial answer <think>unclosed secret thought\"}}]}\n\n",
                )
                .await;
            let _ = sock.flush().await;
            // Hold the TCP connection open indefinitely to prove Stop aborts immediately!
            tokio::time::sleep(Duration::from_secs(30)).await;
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let cancel = StreamCancelToken::new();
        let cancel_clone = cancel.clone();
        let started = Instant::now();

        let completion =
            execute_chat_stream(&cfg, None, "sys", "long stream", &cancel, move |ev| {
                if matches!(ev, StreamEvent::Delta(StreamDelta::Reasoning(_))) {
                    cancel_clone.cancel();
                }
            })
            .await
            .expect("cancelled cleanly");

        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancellation must abort immediately without waiting for server timeout"
        );
        assert!(completion.cancelled);
        assert_eq!(completion.text, "partial answer ");
        assert_eq!(completion.reasoning, "unclosed secret thought");
    }

    #[tokio::test]
    async fn openai_compatible_retries_without_stream_options_and_supports_non_sse_json_fallback() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            // Request 1: reject `stream_options` with HTTP 400
            let (mut s1, _) = listener.accept().await.expect("accept 1");
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.expect("read 1");
            let req1 = String::from_utf8_lossy(&b1[..n1]).into_owned();
            assert!(req1.contains("stream_options"));
            let err_body = r#"{"error":{"message":"Unknown parameter: stream_options"}}"#;
            let r1 = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err_body.len(),
                err_body
            );
            s1.write_all(r1.as_bytes()).await.expect("write 400");

            // Request 2: succeeds without `stream_options` AND returns non-SSE JSON fallback
            let (mut s2, _) = listener.accept().await.expect("accept 2");
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.expect("read 2");
            let req2 = String::from_utf8_lossy(&b2[..n2]).into_owned();
            assert!(!req2.contains("stream_options"));
            let ok_body = r#"{"choices":[{"message":{"content":"uname -a","reasoning_content":"check kernel"},"finish_reason":"stop"}]}"#;
            let r2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                ok_body.len(),
                ok_body
            );
            s2.write_all(r2.as_bytes()).await.expect("write 200");
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let cancel = StreamCancelToken::new();
        let completion = execute_chat_stream(&cfg, None, "sys", "kernel info", &cancel, |_| {})
            .await
            .expect("retry + json fallback succeeds");

        server.await.expect("server join");
        assert_eq!(completion.text, "uname -a");
        assert_eq!(completion.reasoning, "check kernel");
        assert_eq!(completion.finish_reason.as_deref(), Some("stop"));
    }

    #[tokio::test]
    async fn enforces_per_chunk_idle_timeout_and_max_response_bytes_cap() {
        // 1. Per-chunk idle timeout
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind idle");
        let addr = listener.local_addr().expect("addr");
        let _stalled = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                .await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let cancel = StreamCancelToken::new();
        let err = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "prompt",
            &cancel,
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(2),
                    chunk_idle: Duration::from_millis(80),
                },
                retry: RetryPolicy::default(),
            },
            |_| {},
        )
        .await
        .expect_err("must idle timeout");
        assert!(matches!(err, AiError::Timeout(_)));

        // 2. Max response bytes cap
        let listener2 = TcpListener::bind("127.0.0.1:0").await.expect("bind cap");
        let addr2 = listener2.local_addr().expect("addr2");
        let _flood = tokio::spawn(async move {
            let (mut sock, _) = listener2.accept().await.expect("accept 2");
            let mut buf = vec![0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let payload = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"{}\"}}}}]}}\n\n",
                "a".repeat(2048)
            );
            let _ = sock.write_all(payload.as_bytes()).await;
        });
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr2}/v1");
        let err2 = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "prompt",
            &cancel,
            StreamExecOptions {
                limits: StreamLimits {
                    line: 4096,
                    event: 4096,
                    response: 512,
                },
                timeouts: StreamTimeouts::from_config(&cfg),
                retry: RetryPolicy::default(),
            },
            |_| {},
        )
        .await
        .expect_err("must reject oversized response");
        assert!(matches!(err2, AiError::StreamLimitExceeded(_)));
    }

    #[tokio::test]
    async fn loopback_streaming_succeeds_across_openai_anthropic_gemini_and_ollama_protocols() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind all-5 loopback");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            let responses = [
                // 1. OpenAI SSE
                (
                    "/v1/chat/completions",
                    "text/event-stream",
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"echo ok\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2,\"total_tokens\":7}}\n\n",
                        "data: [DONE]\n\n"
                    ),
                ),
                // 2. Anthropic SSE
                (
                    "/v1/messages",
                    "text/event-stream",
                    concat!(
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"ant-plan\"}}\n\n",
                        "event: content_block_delta\n",
                        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"pwd\"}}\n\n",
                        "event: message_delta\n",
                        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\n",
                        "event: message_stop\n",
                        "data: {\"type\":\"message_stop\"}\n\n"
                    ),
                ),
                // 3. Gemini SSE
                (
                    ":streamGenerateContent?alt=sse",
                    "text/event-stream",
                    concat!(
                        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"gem-plan\"}]}}]}\n\n",
                        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"whoami\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":4,\"candidatesTokenCount\":2,\"totalTokenCount\":6}}\n\n"
                    ),
                ),
                // 4. Ollama NDJSON
                (
                    "/api/chat",
                    "application/x-ndjson",
                    concat!(
                        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"oll-plan\"},\"done\":false}\n",
                        "{\"message\":{\"role\":\"assistant\",\"content\":\"uptime\"},\"done\":false}\n",
                        "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":9,\"eval_count\":4}\n"
                    ),
                ),
            ];

            for (expected_path_sub, content_type, body) in responses {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.expect("read");
                let wire = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    wire.contains(expected_path_sub),
                    "expected request path containing `{expected_path_sub}`, got:\n{wire}"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}"
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
            }
        });

        let key = Zeroizing::new("sk-loopback-key".to_string());
        let cancel = StreamCancelToken::new();

        // 1. OpenAI
        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAi,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAi).base_url = format!("http://{addr}/v1");
        let r = execute_chat_stream(&cfg, Some(&key), "sys", "usr", &cancel, |_| {})
            .await
            .expect("openai");
        assert_eq!(r.text, "echo ok");
        assert_eq!(r.usage.and_then(|u| u.total), Some(7));

        // 2. Anthropic
        cfg.provider = AiProviderKind::Anthropic;
        cfg.profile_mut(AiProviderKind::Anthropic).base_url = format!("http://{addr}");
        let r = execute_chat_stream(&cfg, Some(&key), "sys", "usr", &cancel, |_| {})
            .await
            .expect("anthropic");
        assert_eq!(r.reasoning, "ant-plan");
        assert_eq!(r.text, "pwd");
        assert_eq!(r.finish_reason.as_deref(), Some("end_turn"));

        // 3. Gemini
        cfg.provider = AiProviderKind::Gemini;
        cfg.profile_mut(AiProviderKind::Gemini).base_url = format!("http://{addr}/v1beta");
        let r = execute_chat_stream(&cfg, Some(&key), "sys", "usr", &cancel, |_| {})
            .await
            .expect("gemini");
        assert_eq!(r.reasoning, "gem-plan");
        assert_eq!(r.text, "whoami");
        assert_eq!(r.finish_reason.as_deref(), Some("STOP"));

        // 4. Ollama
        cfg.provider = AiProviderKind::Ollama;
        cfg.profile_mut(AiProviderKind::Ollama).base_url = format!("http://{addr}");
        let r = execute_chat_stream(&cfg, None, "sys", "usr", &cancel, |_| {})
            .await
            .expect("ollama");
        assert_eq!(r.reasoning, "oll-plan");
        assert_eq!(r.text, "uptime");
        assert_eq!(r.usage.and_then(|u| u.total), Some(13));

        server.await.expect("server join");
    }

    #[test]
    fn agent_stream_timeouts_honor_clamped_max_agent_timeout_independently_of_request_timeout() {
        use crate::config::{
            DEFAULT_MAX_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS, MIN_AGENT_TIMEOUT_SECS,
        };

        let def_cfg = AiConfig::default();
        let def_t = StreamTimeouts::for_agent(&def_cfg);
        assert_eq!(
            def_t.overall,
            Duration::from_secs(DEFAULT_MAX_AGENT_TIMEOUT_SECS)
        );
        assert_eq!(
            def_t.chunk_idle,
            Duration::from_secs(DEFAULT_MAX_AGENT_TIMEOUT_SECS)
        );

        // Agent timeout is independent of regular request `timeout_secs` and allows > 180s
        let long_agent_cfg = AiConfig {
            timeout_secs: 10,
            max_agent_timeout_secs: 240,
            ..AiConfig::default()
        };
        let opts = StreamExecOptions::for_agent(&long_agent_cfg);
        assert_eq!(opts.timeouts.overall, Duration::from_secs(240));
        assert_eq!(opts.timeouts.chunk_idle, Duration::from_secs(240));

        // Out-of-bounds values clamp cleanly
        let low_cfg = AiConfig {
            max_agent_timeout_secs: 0,
            ..AiConfig::default()
        };
        assert_eq!(
            StreamTimeouts::for_agent(&low_cfg).overall,
            Duration::from_secs(MIN_AGENT_TIMEOUT_SECS)
        );

        let high_cfg = AiConfig {
            max_agent_timeout_secs: 9_999,
            ..AiConfig::default()
        };
        assert_eq!(
            StreamTimeouts::for_agent(&high_cfg).overall,
            Duration::from_secs(MAX_AGENT_TIMEOUT_SECS)
        );
    }
}
