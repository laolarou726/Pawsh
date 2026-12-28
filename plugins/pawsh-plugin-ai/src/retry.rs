//! HTTP 429 & 5xx exponential backoff with bounded jitter, RFC 9110 `Retry-After` parsing
//! (integer delta-seconds AND HTTP-date / IMF-fixdate), and cancellation-aware sleep for `pawsh.ai`.
//!
//! Design invariants:
//! - Retries ONLY transient pre-stream failures: HTTP `429`, HTTP `5xx` (`500`, `502`, `503`,
//!   `504`, `529` Anthropic overloaded), and transient pre-response transport errors.
//! - NEVER retries `400`/`401`/`403`/`404`/`422` or mid-stream failures once tokens have begun
//!   streaming to the user.
//! - Caps every wait (including `Retry-After`) at [`MAX_RETRY_AFTER_WAIT`] (60s) and respects the
//!   overall request deadline so a hostile or misconfigured server cannot stall the client.
//! - Aborts retry sleep immediately when [`StreamCancelToken`] is cancelled (Stop / Esc / disable).

use crate::config::{AiConfig, DEFAULT_MAX_RETRIES, MAX_RETRIES_CAP};
use crate::streaming::StreamCancelToken;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// Default base backoff delay before exponential scaling (`1s -> 2s -> 4s ...`).
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// Default upper cap for computed exponential backoff (without `Retry-After`).
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Hard upper cap applied to any single retry wait, including `Retry-After` headers (60s).
pub const MAX_RETRY_AFTER_WAIT: Duration = Duration::from_secs(60);
/// Default symmetric jitter magnitude in basis points (`2500` = ±25%).
pub const DEFAULT_JITTER_BPS: u32 = 2_500;

static JITTER_COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

/// Configurable retry policy for pre-stream transient HTTP 429 / 5xx and connection errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Maximum retry attempts after the initial request (`0` disables retries).
    pub max_retries: u32,
    /// Initial exponential backoff delay for retry attempt #1 when `Retry-After` is absent.
    pub initial_backoff: Duration,
    /// Maximum exponential backoff delay when `Retry-After` is absent.
    pub max_backoff: Duration,
    /// Hard cap on any single retry wait, including server `Retry-After` headers.
    pub max_retry_after: Duration,
    /// Symmetric bounded jitter in basis points (`0..=5000`; `2500` = ±25%).
    pub jitter_bps: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_MAX_RETRIES,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            max_retry_after: MAX_RETRY_AFTER_WAIT,
            jitter_bps: DEFAULT_JITTER_BPS,
        }
    }
}

impl RetryPolicy {
    pub fn from_config(config: &AiConfig) -> Self {
        Self {
            max_retries: config.max_retries.clamp(0, MAX_RETRIES_CAP),
            ..Self::default()
        }
    }

    /// Computes the retry delay for 1-indexed `attempt`, honoring `Retry-After` when valid.
    pub fn compute_delay(
        &self,
        attempt: u32,
        retry_after_header: Option<&str>,
        now: SystemTime,
        jitter_seed: u64,
    ) -> RetryDelay {
        if let Some(raw) = retry_after_header
            && let Some(parsed) = parse_retry_after(raw, now, self.max_retry_after)
        {
            return RetryDelay {
                wait: parsed,
                from_retry_after: true,
            };
        }

        let shift = attempt.saturating_sub(1).min(16);
        let factor = 1_u128 << shift;
        let base_ms = self
            .initial_backoff
            .as_millis()
            .saturating_mul(factor)
            .min(self.max_backoff.as_millis());
        let jittered_ms = apply_bounded_jitter_ms(base_ms, self.jitter_bps, jitter_seed, attempt);
        let capped_ms = jittered_ms.min(self.max_retry_after.as_millis());
        let wait = Duration::from_millis(u64::try_from(capped_ms).unwrap_or(u64::MAX));
        RetryDelay {
            wait,
            from_retry_after: false,
        }
    }
}

/// Output of [`RetryPolicy::compute_delay`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryDelay {
    pub wait: Duration,
    pub from_retry_after: bool,
}

/// UI-facing retry status event emitted whenever a request enters backoff sleep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryStatus {
    /// 1-indexed retry attempt number (e.g. `1` of `3`).
    pub attempt: u32,
    /// Maximum configured retries.
    pub max_retries: u32,
    /// Wait duration before retrying.
    pub wait: Duration,
    /// HTTP status code if triggered by 429/5xx, or `None` for transient transport errors.
    pub status_code: Option<u16>,
    /// `true` when `wait` came from a server `Retry-After` header.
    pub from_retry_after: bool,
}

impl RetryStatus {
    /// Rounded display seconds (minimum `1` when wait is non-zero so `400ms` displays as `1s`).
    #[inline]
    pub fn display_secs(&self) -> u64 {
        if self.wait.is_zero() {
            0
        } else {
            let ms = u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX);
            ms.div_ceil(1_000).max(1)
        }
    }
}

/// Returns a monotonic-mixed pseudo-random seed for bounded backoff jitter (no external RNG crate).
pub fn next_jitter_seed() -> u64 {
    let n = JITTER_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0_u64, |d| u64::from(d.subsec_nanos()));
    splitmix64(n ^ nanos.rotate_left(17))
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn apply_bounded_jitter_ms(base_ms: u128, jitter_bps: u32, seed: u64, attempt: u32) -> u128 {
    let bps = u128::from(jitter_bps.min(5_000));
    if base_ms == 0 || bps == 0 {
        return base_ms;
    }
    let delta = base_ms.saturating_mul(bps) / 10_000;
    if delta == 0 {
        return base_ms;
    }
    let span = delta.saturating_mul(2).saturating_add(1);
    let mixed = u128::from(splitmix64(
        seed ^ u64::from(attempt).wrapping_mul(0x517C_C1B7),
    ));
    let offset = mixed % span;
    base_ms.saturating_sub(delta).saturating_add(offset)
}

/// Returns `true` for transient HTTP status codes eligible for automatic retry:
/// `429 Too Many Requests` and `5xx` (`500`, `502`, `503`, `504`, `529` Anthropic overloaded, etc.).
///
/// Never returns `true` for client errors (`400`, `401`, `403`, `404`, `422`).
#[inline]
pub const fn is_retryable_status(status: u16) -> bool {
    status == 429 || (status >= 500 && status <= 599)
}

/// Returns `true` when a pre-stream `reqwest::Error` represents a transient connection/transport
/// failure eligible for retry (excluding TLS certificate verification or URL builder failures).
pub fn is_retryable_transport_error(err: &reqwest::Error) -> bool {
    if err.is_builder() || err.is_redirect() || err.is_decode() {
        return false;
    }
    let mut chain = err.to_string().to_ascii_lowercase();
    let mut has_retryable_io_kind = false;
    let mut src = std::error::Error::source(err);
    while let Some(cause) = src {
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>()
            && matches!(
                io_err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::Interrupted
            )
        {
            has_retryable_io_kind = true;
        }
        chain.push(' ');
        chain.push_str(&cause.to_string().to_ascii_lowercase());
        src = cause.source();
    }
    if chain.contains("certificate")
        || chain.contains("unknown issuer")
        || chain.contains("invalid peer")
        || chain.contains("handshake failure")
    {
        return false;
    }
    has_retryable_io_kind
        || err.is_connect()
        || err.is_timeout()
        || chain.contains("connection reset")
        || chain.contains("connection closed")
        || chain.contains("connection refused")
        || chain.contains("forcibly closed")
        || chain.contains("connection was aborted")
        || chain.contains("broken pipe")
        || chain.contains("unexpected eof")
        || chain.contains("early eof")
        || chain.contains("incomplete message")
        || chain.contains("channel closed")
}

/// Parses an HTTP `Retry-After` header value in either RFC 9110 format:
/// 1. Non-negative integer delta-seconds (e.g. `"5"`, `"0"`, `"120"`).
/// 2. HTTP-date (`IMF-fixdate`: `"Wed, 21 Oct 2015 07:28:00 GMT"`, plus obsolete RFC 850 & asctime).
///
/// - Past HTTP-dates clamp to `Duration::ZERO`.
/// - Huge delta-seconds or far-future dates clamp to `max_wait`.
/// - Negative numbers or unparseable values return `None` (caller falls back to exponential backoff).
pub fn parse_retry_after(
    header_value: &str,
    now: SystemTime,
    max_wait: Duration,
) -> Option<Duration> {
    let trimmed = header_value.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Format 1: RFC 9110 `delay-seconds = 1*DIGIT`
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let secs = trimmed.parse::<u64>().unwrap_or(u64::MAX);
        return Some(Duration::from_secs(secs).min(max_wait));
    }

    // Explicitly reject negative delta-seconds (invalid per RFC 9110)
    if trimmed.starts_with('-') || trimmed.starts_with('+') {
        return None;
    }

    // Format 2: HTTP-date (IMF-fixdate / RFC 850 / asctime)
    let target_ts = parse_http_date(trimmed)?;
    let now_ts = jiff::Timestamp::try_from(now).ok()?;
    let delta_secs = target_ts.as_second() - now_ts.as_second();
    if delta_secs <= 0 {
        return Some(Duration::ZERO);
    }
    let delta = Duration::from_secs(u64::try_from(delta_secs).unwrap_or(u64::MAX));
    Some(delta.min(max_wait))
}

/// Parses an RFC 9110 HTTP-date (`IMF-fixdate`, obsolete RFC 850, or ANSI C `asctime()`) into a
/// UTC [`jiff::Timestamp`].
pub fn parse_http_date(raw: &str) -> Option<jiff::Timestamp> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. IMF-fixdate: `Wed, 21 Oct 2015 07:28:00 GMT`
    if let Some(ts) = parse_imf_fixdate(trimmed) {
        return Some(ts);
    }
    // 2. Obsolete RFC 850: `Sunday, 06-Nov-94 08:49:37 GMT`
    if let Some(ts) = parse_rfc850_date(trimmed) {
        return Some(ts);
    }
    // 3. ANSI C asctime(): `Sun Nov  6 08:49:37 1994`
    parse_asctime_date(trimmed)
}

fn parse_imf_fixdate(s: &str) -> Option<jiff::Timestamp> {
    let (dow, rest) = s.split_once(',')?;
    if !is_short_weekday(dow.trim()) {
        return None;
    }
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 5 {
        return None;
    }
    if !matches!(parts[4], "GMT" | "UTC") {
        return None;
    }
    let day = parse_two_digit_u8(parts[0])?;
    let month = parse_month_name(parts[1])?;
    let year = parse_four_digit_i16(parts[2])?;
    let (hour, minute, second) = parse_hms(parts[3])?;
    build_utc_timestamp(year, month, day, hour, minute, second)
}

fn parse_rfc850_date(s: &str) -> Option<jiff::Timestamp> {
    let (_, rest) = s.split_once(',')?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 3 || !matches!(parts[2], "GMT" | "UTC") {
        return None;
    }
    let mut date_parts = parts[0].split('-');
    let day = parse_two_digit_u8(date_parts.next()?)?;
    let month = parse_month_name(date_parts.next()?)?;
    let yy = parse_two_digit_u8(date_parts.next()?)?;
    if date_parts.next().is_some() {
        return None;
    }
    let year = if yy >= 70 {
        1900_i16 + i16::from(yy)
    } else {
        2000_i16 + i16::from(yy)
    };
    let (hour, minute, second) = parse_hms(parts[1])?;
    build_utc_timestamp(year, month, day, hour, minute, second)
}

fn parse_asctime_date(s: &str) -> Option<jiff::Timestamp> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() != 5 || !is_short_weekday(parts[0]) {
        return None;
    }
    let month = parse_month_name(parts[1])?;
    let day: u8 = parts[2].parse().ok()?;
    let (hour, minute, second) = parse_hms(parts[3])?;
    let year = parse_four_digit_i16(parts[4])?;
    build_utc_timestamp(year, month, day, hour, minute, second)
}

fn is_short_weekday(s: &str) -> bool {
    matches!(s, "Mon" | "Tue" | "Wed" | "Thu" | "Fri" | "Sat" | "Sun")
}

fn parse_month_name(s: &str) -> Option<i8> {
    match s {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

fn parse_two_digit_u8(s: &str) -> Option<u8> {
    if s.len() != 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_four_digit_i16(s: &str) -> Option<i16> {
    if s.len() != 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_hms(s: &str) -> Option<(i8, i8, i8)> {
    let mut parts = s.split(':');
    let h = i8::try_from(parse_two_digit_u8(parts.next()?)?).ok()?;
    let m = i8::try_from(parse_two_digit_u8(parts.next()?)?).ok()?;
    let sec = i8::try_from(parse_two_digit_u8(parts.next()?)?).ok()?;
    if parts.next().is_some() {
        return None;
    }
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) || !(0..=59).contains(&sec) {
        return None;
    }
    Some((h, m, sec))
}

fn build_utc_timestamp(
    year: i16,
    month: i8,
    day: u8,
    hour: i8,
    minute: i8,
    second: i8,
) -> Option<jiff::Timestamp> {
    let day_i8 = i8::try_from(day).ok()?;
    let dt = jiff::civil::DateTime::new(year, month, day_i8, hour, minute, second, 0).ok()?;
    jiff::tz::offset(0).to_timestamp(dt).ok()
}

/// Sleeps for `delay` while racing against [`StreamCancelToken::cancelled`].
///
/// Returns `true` when the full sleep elapsed without cancellation, or `false` immediately upon
/// cancellation so Stop / Esc / plugin hot-disable never waits on backoff timers.
pub async fn sleep_with_cancel(delay: Duration, cancel: &StreamCancelToken) -> bool {
    if cancel.is_cancelled() {
        return false;
    }
    if delay.is_zero() {
        return true;
    }
    tokio::select! {
        biased;
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(delay) => !cancel.is_cancelled(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AiConfig, AiProviderKind};
    use crate::providers::AiError;
    use crate::streaming::{
        StreamEvent, StreamExecOptions, StreamLimits, StreamTimeouts,
        execute_chat_stream_with_options,
    };
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_retry_after_delta_seconds_http_dates_and_clamps_extremes() {
        let base_ts = parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT").expect("parse base date");
        let now = SystemTime::UNIX_EPOCH
            + Duration::from_secs(u64::try_from(base_ts.as_second()).expect("positive epoch"));
        let cap = Duration::from_secs(60);

        // Delta-seconds
        assert_eq!(
            parse_retry_after("5", now, cap),
            Some(Duration::from_secs(5))
        );
        assert_eq!(parse_retry_after("  0  ", now, cap), Some(Duration::ZERO));
        assert_eq!(parse_retry_after("120", now, cap), Some(cap));
        assert_eq!(
            parse_retry_after("99999999999999999999999999999", now, cap),
            Some(cap)
        );

        // Invalid / negative values return None
        assert_eq!(parse_retry_after("", now, cap), None);
        assert_eq!(parse_retry_after("-5", now, cap), None);
        assert_eq!(parse_retry_after("+5", now, cap), None);
        assert_eq!(parse_retry_after("not-a-date", now, cap), None);
        assert_eq!(
            parse_retry_after("Wed, 31 Feb 2015 07:28:00 GMT", now, cap),
            None
        );

        // IMF-fixdate in the future (15 seconds ahead)
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:28:15 GMT", now, cap),
            Some(Duration::from_secs(15))
        );
        // Far-future IMF-fixdate clamps to cap
        assert_eq!(
            parse_retry_after("Thu, 22 Oct 2015 07:28:00 GMT", now, cap),
            Some(cap)
        );
        // Past IMF-fixdate clamps to 0s
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:27:00 GMT", now, cap),
            Some(Duration::ZERO)
        );
        // Leap day valid
        assert!(parse_http_date("Thu, 29 Feb 2024 12:00:00 GMT").is_some());
        // Obsolete RFC 850 and asctime formats also work
        assert!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT").is_some());
        assert!(parse_http_date("Sun Nov  6 08:49:37 1994").is_some());
    }

    #[test]
    fn exponential_backoff_schedule_respects_bounds_and_jitter() {
        let deterministic = RetryPolicy {
            max_retries: 4,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(10),
            max_retry_after: Duration::from_secs(60),
            jitter_bps: 0,
        };
        let now = SystemTime::UNIX_EPOCH;
        assert_eq!(
            deterministic.compute_delay(1, None, now, 42).wait,
            Duration::from_secs(1)
        );
        assert_eq!(
            deterministic.compute_delay(2, None, now, 42).wait,
            Duration::from_secs(2)
        );
        assert_eq!(
            deterministic.compute_delay(3, None, now, 42).wait,
            Duration::from_secs(4)
        );
        assert_eq!(
            deterministic.compute_delay(4, None, now, 42).wait,
            Duration::from_secs(8)
        );
        assert_eq!(
            deterministic.compute_delay(5, None, now, 42).wait,
            Duration::from_secs(10)
        );

        // Bounded ±25% jitter stays strictly inside [0.75 * base, 1.25 * base]
        let jittered = RetryPolicy {
            jitter_bps: 2_500,
            ..deterministic
        };
        for seed in 0..64 {
            let d = jittered.compute_delay(2, None, now, seed).wait;
            assert!(
                d >= Duration::from_millis(1_500) && d <= Duration::from_millis(2_500),
                "jittered delay out of bounds: {d:?}"
            );
        }

        // Retry-After overrides exponential backoff
        let ra = jittered.compute_delay(1, Some("7"), now, 99);
        assert!(ra.from_retry_after);
        assert_eq!(ra.wait, Duration::from_secs(7));

        // Status classification
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(502));
        assert!(is_retryable_status(503));
        assert!(is_retryable_status(504));
        assert!(is_retryable_status(529));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(401));
        assert!(!is_retryable_status(403));
        assert!(!is_retryable_status(404));
        assert!(!is_retryable_status(422));
    }

    #[tokio::test]
    async fn cancellation_mid_backoff_aborts_immediately() {
        let cancel = StreamCancelToken::new();
        let cancel_bg = cancel.clone();
        let started = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            cancel_bg.cancel();
        });
        let completed = sleep_with_cancel(Duration::from_secs(30), &cancel).await;
        assert!(!completed, "sleep_with_cancel must report cancelled");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "backoff sleep must abort immediately on cancellation"
        );
    }

    #[tokio::test]
    async fn loopback_mock_retries_429_and_503_does_not_retry_401_and_aborts_on_cancel() {
        async fn spawn_sequence_server(
            responses: Vec<&'static str>,
        ) -> (
            std::net::SocketAddr,
            Arc<AtomicUsize>,
            tokio::task::JoinHandle<()>,
        ) {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind loopback");
            let addr = listener.local_addr().expect("local addr");
            let hits = Arc::new(AtomicUsize::new(0));
            let hits_srv = Arc::clone(&hits);
            let handle = tokio::spawn(async move {
                for resp in responses {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut buf = vec![0u8; 4096];
                    let _ = sock.read(&mut buf).await;
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.flush().await;
                }
            });
            (addr, hits, handle)
        }

        let fast_retry = RetryPolicy {
            max_retries: 3,
            initial_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(60),
            max_retry_after: Duration::from_secs(60),
            jitter_bps: 0,
        };

        // 1. 429 (Retry-After: 0) -> 429 (no header) -> 200 SSE succeeds!
        let (addr, hits, srv) = spawn_sequence_server(vec![
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"error\":\"slow 1\"}",
            "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"error\":\"slow 2\"}",
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"echo ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ])
        .await;
        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let mut retry_events = Vec::new();
        let cancel = StreamCancelToken::new();
        let completion = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &cancel,
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(10),
                    chunk_idle: Duration::from_secs(5),
                },
                retry: fast_retry,
            },
            |ev| {
                if let StreamEvent::Retrying(rs) = ev {
                    retry_events.push(rs);
                }
            },
        )
        .await
        .expect("429 -> 429 -> 200 should succeed");
        srv.await.expect("server join");
        assert_eq!(completion.text, "echo ok");
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        assert_eq!(retry_events.len(), 2);
        assert_eq!(retry_events[0].status_code, Some(429));
        assert!(retry_events[0].from_retry_after);
        assert_eq!(retry_events[0].attempt, 1);
        assert_eq!(retry_events[1].attempt, 2);
        assert!(!retry_events[1].from_retry_after);

        // 2. 503 -> 200 succeeds!
        let (addr2, hits2, srv2) = spawn_sequence_server(vec![
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"error\":\"busy\"}",
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"ls\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ])
        .await;
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr2}/v1");
        let completion2 = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &StreamCancelToken::new(),
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(10),
                    chunk_idle: Duration::from_secs(5),
                },
                retry: fast_retry,
            },
            |_| {},
        )
        .await
        .expect("503 -> 200 should succeed");
        srv2.await.expect("server2 join");
        assert_eq!(completion2.text, "ls");
        assert_eq!(hits2.load(Ordering::SeqCst), 2);

        // 3. 401 Unauthorized MUST NOT retry!
        let (addr3, hits3, _srv3) = spawn_sequence_server(vec![
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 23\r\nConnection: close\r\n\r\n{\"error\":\"invalid key\"}",
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: [DONE]\n\n",
        ])
        .await;
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr3}/v1");
        let err = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &StreamCancelToken::new(),
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(10),
                    chunk_idle: Duration::from_secs(5),
                },
                retry: fast_retry,
            },
            |_| {},
        )
        .await
        .expect_err("401 must fail immediately without retry");
        assert!(matches!(err, AiError::HttpStatus { status: 401, .. }));
        assert_eq!(hits3.load(Ordering::SeqCst), 1);

        // 4. Cancel during Retry-After sleep aborts immediately!
        let (addr4, hits4, _srv4) = spawn_sequence_server(vec![
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nContent-Length: 17\r\nConnection: close\r\n\r\n{\"error\":\"limit\"}",
        ])
        .await;
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr4}/v1");
        let cancel4 = StreamCancelToken::new();
        let cancel4_bg = cancel4.clone();
        let started4 = Instant::now();
        let comp4 = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &cancel4,
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(60),
                    chunk_idle: Duration::from_secs(15),
                },
                retry: RetryPolicy::default(),
            },
            |ev| {
                if matches!(ev, StreamEvent::Retrying(_)) {
                    cancel4_bg.cancel();
                }
            },
        )
        .await
        .expect("cancel during Retry-After returns cancelled completion");
        assert!(comp4.cancelled);
        assert_eq!(hits4.load(Ordering::SeqCst), 1);
        assert!(
            started4.elapsed() < Duration::from_secs(2),
            "cancel mid Retry-After must abort immediately"
        );

        // 5. Anthropic 529 Overloaded with IMF-fixdate Retry-After -> 200 succeeds!
        let (addr5, hits5, srv5) = spawn_sequence_server(vec![
            "HTTP/1.1 529 Overloaded\r\nRetry-After: Wed, 21 Oct 2015 07:28:00 GMT\r\nContent-Length: 22\r\nConnection: close\r\n\r\n{\"error\":\"overloaded\"}",
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"pwd\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ])
        .await;
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr5}/v1");
        let comp5 = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &StreamCancelToken::new(),
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(10),
                    chunk_idle: Duration::from_secs(5),
                },
                retry: fast_retry,
            },
            |_| {},
        )
        .await
        .expect("529 with HTTP-date Retry-After should retry and succeed");
        srv5.await.expect("server5 join");
        assert_eq!(comp5.text, "pwd");
        assert_eq!(hits5.load(Ordering::SeqCst), 2);

        // 6. Transient pre-stream TCP disconnect retries and succeeds on next attempt!
        let drop_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind drop listener");
        let drop_addr = drop_listener.local_addr().expect("drop addr");
        let drop_hits = Arc::new(AtomicUsize::new(0));
        let drop_hits_srv = Arc::clone(&drop_hits);
        let drop_srv = tokio::spawn(async move {
            // Attempt 1: accept TCP and immediately drop without sending headers
            let (sock1, _) = drop_listener.accept().await.expect("accept drop 1");
            drop_hits_srv.fetch_add(1, Ordering::SeqCst);
            drop(sock1);
            // Attempt 2: succeed cleanly
            let (mut sock2, _) = drop_listener.accept().await.expect("accept drop 2");
            drop_hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = vec![0u8; 4096];
            let _ = sock2.read(&mut buf).await;
            let _ = sock2
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"uname\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                )
                .await;
        });
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url =
            format!("http://{drop_addr}/v1");
        let comp6 = execute_chat_stream_with_options(
            &cfg,
            None,
            "sys",
            "usr",
            &StreamCancelToken::new(),
            StreamExecOptions {
                limits: StreamLimits::default(),
                timeouts: StreamTimeouts {
                    overall: Duration::from_secs(10),
                    chunk_idle: Duration::from_secs(5),
                },
                retry: fast_retry,
            },
            |_| {},
        )
        .await
        .expect("pre-stream TCP drop should retry and succeed");
        drop_srv.await.expect("drop srv join");
        assert_eq!(comp6.text, "uname");
        assert_eq!(drop_hits.load(Ordering::SeqCst), 2);
    }
}
