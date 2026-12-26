//! OpenSSH X11 forwarding (`ForwardX11` / `ForwardX11Trusted` / `ForwardX11Timeout`)
//! local display resolution, X11 connection-setup packet validation & cookie substitution,
//! incoming X11 channel proxy stream, and `SetEnv` / `SendEnv` environment variable resolution.

use crate::ssh_config::glob_match_ci;
use crate::transport::x11_auth::resolve_x11_cookie_for_mode;
pub use crate::transport::x11_auth::{
    XAuthorityEntry, default_xauthority_path, find_xauthority_cookie, parse_xauth_list_output,
    parse_xauthority_bytes, read_xauthority_file_async,
};
pub(crate) use crate::transport::x11_proto::{
    MAX_X11_AUTH_DATA_LEN, MAX_X11_AUTH_NAME_LEN, decode_hex_zeroizing, encode_hex_zeroizing,
};
pub use crate::transport::x11_proto::{
    X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE, X11ByteOrder, X11Error, X11SetupPacket,
    constant_time_cookie_eq, x11_pad4,
};
use russh::keys::key::safe_rng;
use russh::keys::ssh_key::rand_core::Rng;
use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, ReadBuf};
use tokio::net::TcpStream;
use zeroize::Zeroizing;

/// Default OpenSSH `ForwardX11Timeout` in seconds for untrusted X11 forwarding (20 minutes).
pub const DEFAULT_FORWARD_X11_TIMEOUT_SECS: u64 = 1200;

/// Default timeout for reading the initial X11 connection-setup packet on an incoming channel.
pub const X11_SETUP_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Default timeout for connecting to the local X11 display server after cookie validation.
pub const X11_LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Local X11 display server target resolved from `$DISPLAY`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum X11DisplayTarget {
    /// TCP X11 listener (`127.0.0.1:6000 + display_num` or explicit remote host).
    Tcp { host: String, port: u16 },
    /// Unix domain socket (e.g. `/tmp/.X11-unix/X0` or macOS XQuartz launchd socket).
    UnixSocket { path: PathBuf },
}

/// Detailed components parsed from an X11 `DISPLAY` specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedX11Display {
    pub host: Option<String>,
    pub display_number: String,
    pub screen: u32,
    pub target: X11DisplayTarget,
    pub is_local: bool,
    pub unix_socket_path: Option<PathBuf>,
}

/// Active X11 forwarding parameters attached to an SSH session & channel.
///
/// Fake and real `MIT-MAGIC-COOKIE-1` buffers are stored inside [`Zeroizing`] containers
/// and redacted from [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct X11ForwardingConfig {
    pub display: String,
    pub screen: u32,
    pub target: X11DisplayTarget,
    pub auth_protocol: String,
    /// Hex-encoded random fake cookie sent to the remote SSH server in `x11-req`.
    pub auth_cookie_hex: Zeroizing<String>,
    /// Raw binary bytes of the random fake cookie expected in incoming X11 setup packets.
    pub fake_cookie: Zeroizing<Vec<u8>>,
    /// Real (or untrusted `xauth generate`) local X11 cookie substituted before forwarding
    /// to the local X11 display. `None` if no local cookie was found (fake auth is stripped).
    pub real_cookie: Option<Zeroizing<Vec<u8>>>,
    pub trusted: bool,
    /// Expiry deadline for untrusted X11 forwarding (`ForwardX11Timeout`).
    /// `None` when `trusted == true` or when `ForwardX11Timeout` is explicitly `0`.
    pub expires_at: Option<Instant>,
}

impl fmt::Debug for X11ForwardingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X11ForwardingConfig")
            .field("display", &self.display)
            .field("screen", &self.screen)
            .field("target", &self.target)
            .field("auth_protocol", &self.auth_protocol)
            .field("auth_cookie_hex", &"[REDACTED]")
            .field("fake_cookie_len", &self.fake_cookie.len())
            .field(
                "real_cookie",
                &self
                    .real_cookie
                    .as_ref()
                    .map(|c| format!("[REDACTED {}B]", c.len())),
            )
            .field("trusted", &self.trusted)
            .field("has_expiry", &self.expires_at.is_some())
            .finish()
    }
}

impl X11ForwardingConfig {
    /// Computes the `ForwardX11Timeout` expiry deadline for an X11 forwarding session.
    ///
    /// - Trusted mode (`trusted == true`): never expires (`None`).
    /// - Untrusted mode with `timeout_secs == Some(0)`: timeout disabled (`None`).
    /// - Untrusted mode with `timeout_secs == Some(n)`: `now + n` seconds.
    /// - Untrusted mode with `timeout_secs == None`: `now + 1200` seconds (OpenSSH 20-minute default).
    pub fn compute_expiry_deadline(
        trusted: bool,
        timeout_secs: Option<u64>,
        now: Instant,
    ) -> Option<Instant> {
        if trusted {
            return None;
        }
        let secs = timeout_secs.unwrap_or(DEFAULT_FORWARD_X11_TIMEOUT_SECS);
        if secs == 0 {
            return None;
        }
        now.checked_add(Duration::from_secs(secs))
    }

    /// Returns `true` when untrusted `ForwardX11Timeout` has elapsed at the current instant.
    #[inline]
    pub fn is_expired(&self) -> bool {
        self.is_expired_at(Instant::now())
    }

    /// Returns `true` when untrusted `ForwardX11Timeout` has elapsed at `now`.
    #[inline]
    pub fn is_expired_at(&self, now: Instant) -> bool {
        self.expires_at.is_some_and(|deadline| now >= deadline)
    }

    /// Resolves a local [`X11ForwardingConfig`] synchronously without invoking external `xauth`
    /// (useful for deterministic construction/tests; production SSH sessions use [`Self::resolve_async`]).
    pub fn from_display(display: Option<&str>, trusted: bool) -> Option<Self> {
        Self::from_display_with_options(display, trusted, None, None)
    }

    /// Constructs an [`X11ForwardingConfig`] with explicit `timeout_secs` and optional `real_cookie`.
    pub fn from_display_with_options(
        display: Option<&str>,
        trusted: bool,
        timeout_secs: Option<u64>,
        real_cookie: Option<Zeroizing<Vec<u8>>>,
    ) -> Option<Self> {
        let raw = resolve_display_string(display);
        let (target, screen) = parse_x11_display(&raw)?;
        let (fake_cookie, auth_cookie_hex) = generate_x11_cookie_pair();
        let expires_at = Self::compute_expiry_deadline(trusted, timeout_secs, Instant::now());
        Some(Self {
            display: raw,
            screen,
            target,
            auth_protocol: X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.to_string(),
            auth_cookie_hex,
            fake_cookie,
            real_cookie,
            trusted,
            expires_at,
        })
    }

    /// Asynchronously resolves X11 forwarding configuration including the local real/untrusted
    /// `MIT-MAGIC-COOKIE-1` cookie (via pure-Rust `.Xauthority` parsing, `xauth generate` in
    /// untrusted mode, and `xauth list` fallback) without blocking the UI thread.
    pub async fn resolve_async(
        display: Option<&str>,
        trusted: bool,
        timeout_secs: Option<u64>,
    ) -> Option<Self> {
        let raw = resolve_display_string(display);
        let (target, screen) = parse_x11_display(&raw)?;
        let (fake_cookie, auth_cookie_hex) = generate_x11_cookie_pair();
        let real_cookie = resolve_x11_cookie_for_mode(&raw, trusted, timeout_secs).await;
        if real_cookie.is_none() {
            tracing::warn!(
                display = %raw,
                trusted,
                "no local MIT-MAGIC-COOKIE-1 X11 cookie found; incoming X11 channels will require fake cookie verification and forward without local auth data"
            );
        }
        let expires_at = Self::compute_expiry_deadline(trusted, timeout_secs, Instant::now());
        Some(Self {
            display: raw,
            screen,
            target,
            auth_protocol: X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.to_string(),
            auth_cookie_hex,
            fake_cookie,
            real_cookie,
            trusted,
            expires_at,
        })
    }
}

fn resolve_display_string(display: Option<&str>) -> String {
    display
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            std::env::var("DISPLAY")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| ":0".to_string())
}

/// Validates the incoming X11 connection-setup packet from `remote_stream`, verifies the
/// fake cookie in constant time, and returns the rebuilt setup packet containing the real
/// local cookie (or stripped empty auth if no local cookie exists).
pub async fn validate_and_rewrite_x11_setup<R>(
    remote_stream: &mut R,
    config: &X11ForwardingConfig,
    setup_read_timeout: Duration,
) -> Result<Zeroizing<Vec<u8>>, X11Error>
where
    R: AsyncRead + Unpin,
{
    if config.is_expired() {
        return Err(X11Error::Expired);
    }

    let packet = X11SetupPacket::read_from_async(remote_stream, setup_read_timeout).await?;
    packet.verify_mit_magic_cookie(&config.fake_cookie)?;

    match config.real_cookie.as_deref() {
        Some(real_cookie) if !real_cookie.is_empty() => {
            packet.encode_with_auth(X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.as_bytes(), real_cookie)
        }
        _ => packet.encode_with_auth(&[], &[]),
    }
}

/// Performs X11 connection-setup cookie validation & substitution between `remote_stream` and an
/// already-connected `local_stream`, then bidirectionally relays all remaining stream bytes.
pub async fn relay_x11_streams<R, L>(
    remote_stream: &mut R,
    local_stream: &mut L,
    config: &X11ForwardingConfig,
    setup_read_timeout: Duration,
) -> Result<(u64, u64), X11Error>
where
    R: AsyncRead + AsyncWrite + Unpin,
    L: AsyncRead + AsyncWrite + Unpin,
{
    let rewritten_setup =
        validate_and_rewrite_x11_setup(remote_stream, config, setup_read_timeout).await?;
    local_stream.write_all(&rewritten_setup).await?;
    local_stream.flush().await?;
    drop(rewritten_setup);

    let counts = tokio::io::copy_bidirectional(remote_stream, local_stream).await?;
    Ok(counts)
}

/// Validates an incoming forwarded X11 SSH channel's fake cookie BEFORE dialing the local X11
/// display server, writes the rebuilt setup packet containing the real cookie, and proxies all
/// subsequent bytes bidirectionally.
pub async fn proxy_x11_channel<R>(
    remote_stream: &mut R,
    config: &X11ForwardingConfig,
    setup_read_timeout: Duration,
    connect_timeout: Duration,
) -> Result<(u64, u64), X11Error>
where
    R: AsyncRead + AsyncWrite + Unpin,
{
    let rewritten_setup =
        validate_and_rewrite_x11_setup(remote_stream, config, setup_read_timeout).await?;

    let mut local_x11 = tokio::time::timeout(connect_timeout, connect_x11_target(&config.target))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "timed out connecting to local X11 display '{}' after {}ms",
                    config.display,
                    connect_timeout.as_millis()
                ),
            )
        })??;

    local_x11.write_all(&rewritten_setup).await?;
    local_x11.flush().await?;
    drop(rewritten_setup);

    let counts = tokio::io::copy_bidirectional(remote_stream, &mut local_x11).await?;
    Ok(counts)
}

/// Parses an X11 `DISPLAY` string (`:0`, `:0.1`, `unix:0`, `localhost:10.0`, `[::1]:0.0`, or
/// macOS launchd `/private/tmp/...:0`) into a local [`X11DisplayTarget`] and screen number.
pub fn parse_x11_display(display: &str) -> Option<(X11DisplayTarget, u32)> {
    parse_x11_display_details(display).map(|d| (d.target, d.screen))
}

pub(crate) fn parse_x11_display_details(display: &str) -> Option<ParsedX11Display> {
    let trimmed = display.trim();
    if trimmed.is_empty() {
        return None;
    }

    // macOS XQuartz launchd socket paths look like `/private/tmp/com.apple.launchd.../org.xquartz:0`
    // (or with an optional `.screen` suffix such as `:0.1`, where the socket path itself omits `.1`).
    if trimmed.starts_with('/') {
        let (path_part, display_number, screen) =
            if let Some((base, suffix)) = trimmed.rsplit_once(':') {
                if let Some((disp, scr)) = suffix.split_once('.') {
                    let scr_num = scr.parse::<u32>().ok()?;
                    (format!("{base}:{disp}"), disp.to_string(), scr_num)
                } else {
                    (trimmed.to_string(), suffix.to_string(), 0)
                }
            } else {
                (trimmed.to_string(), String::new(), 0)
            };
        let path = PathBuf::from(path_part);
        return Some(ParsedX11Display {
            host: None,
            display_number,
            screen,
            target: X11DisplayTarget::UnixSocket { path: path.clone() },
            is_local: true,
            unix_socket_path: Some(path),
        });
    }

    let (host_part, display_and_screen) = if let Some(rest) = trimmed.strip_prefix('[') {
        let (ipv6, after) = rest.split_once(']')?;
        let after_colon = after.strip_prefix(':')?;
        (ipv6, after_colon)
    } else {
        trimmed.rsplit_once(':')?
    };

    let (display_str, screen_str) = match display_and_screen.split_once('.') {
        Some((d, s)) => (d, Some(s)),
        None => (display_and_screen, None),
    };
    let display_num = display_str.parse::<u16>().ok()?;
    let screen = match screen_str {
        Some(s) => s.parse::<u32>().ok()?,
        None => 0,
    };
    let port = 6000u16.checked_add(display_num)?;

    let host_clean = host_part.trim();
    if host_clean.is_empty() || host_clean.eq_ignore_ascii_case("unix") {
        #[cfg(unix)]
        {
            let path = PathBuf::from(format!("/tmp/.X11-unix/X{display_num}"));
            return Some(ParsedX11Display {
                host: None,
                display_number: display_num.to_string(),
                screen,
                target: X11DisplayTarget::UnixSocket { path: path.clone() },
                is_local: true,
                unix_socket_path: Some(path),
            });
        }
        #[cfg(not(unix))]
        {
            return Some(ParsedX11Display {
                host: None,
                display_number: display_num.to_string(),
                screen,
                target: X11DisplayTarget::Tcp {
                    host: "127.0.0.1".to_string(),
                    port,
                },
                is_local: true,
                unix_socket_path: None,
            });
        }
    }

    let is_local = host_clean.eq_ignore_ascii_case("localhost")
        || host_clean == "127.0.0.1"
        || host_clean == "::1";
    let tcp_host = if host_clean.eq_ignore_ascii_case("localhost") {
        "127.0.0.1".to_string()
    } else {
        host_clean.to_string()
    };
    Some(ParsedX11Display {
        host: Some(host_clean.to_string()),
        display_number: display_num.to_string(),
        screen,
        target: X11DisplayTarget::Tcp {
            host: tcp_host,
            port,
        },
        is_local,
        unix_socket_path: None,
    })
}

/// Generates a cryptographically random 128-bit MIT-MAGIC-COOKIE-1 as `(raw_bytes, hex_string)`
/// stored in zeroizing buffers.
fn generate_x11_cookie_pair() -> (Zeroizing<Vec<u8>>, Zeroizing<String>) {
    let mut bytes = Zeroizing::new(vec![0u8; 16]);
    let mut rng = safe_rng();
    rng.fill_bytes(&mut bytes);
    let hex = encode_hex_zeroizing(&bytes);
    (bytes, hex)
}

/// Generates a cryptographically random 128-bit MIT-MAGIC-COOKIE-1 encoded as 32 lowercase hex chars.
pub fn generate_x11_cookie_hex() -> String {
    let mut bytes = Zeroizing::new([0u8; 16]);
    let mut rng = safe_rng();
    rng.fill_bytes(&mut *bytes);
    let mut out = String::with_capacity(32);
    for byte in bytes.iter() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Unified async stream connecting an incoming SSH `"x11"` channel to a local TCP or Unix X11 server.
pub enum X11LocalStream {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
}

impl AsyncRead for X11LocalStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for X11LocalStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Dials the local X11 display server described by `target`.
pub async fn connect_x11_target(target: &X11DisplayTarget) -> io::Result<X11LocalStream> {
    match target {
        X11DisplayTarget::Tcp { host, port } => {
            let addr = crate::transport::proxy::format_socket_addr(host, *port);
            let tcp = TcpStream::connect(&addr).await?;
            let _ = tcp.set_nodelay(true);
            Ok(X11LocalStream::Tcp(tcp))
        }
        X11DisplayTarget::UnixSocket { path } => {
            #[cfg(unix)]
            {
                let unix = tokio::net::UnixStream::connect(path).await?;
                Ok(X11LocalStream::Unix(unix))
            }
            #[cfg(not(unix))]
            {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!(
                        "Unix domain X11 socket '{}' is unsupported on this platform",
                        path.display()
                    ),
                ))
            }
        }
    }
}

/// Resolves OpenSSH `SetEnv` and `SendEnv` directives against `local_env` into an ordered list of
/// `(name, value)` pairs to transmit via SSH `env` channel requests before starting a shell.
///
/// Honors OpenSSH `SendEnv -pattern` removals and gives explicit `SetEnv` entries precedence over
/// `SendEnv` entries with the same variable name.
pub fn resolve_channel_env_vars<'a, I>(
    set_env: &[(String, String)],
    send_env: &[String],
    local_env: I,
) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    // Build effective SendEnv pattern list honoring `-pattern` removals per ssh_config(5).
    let mut active_patterns: Vec<String> = Vec::new();
    for raw_pat in send_env {
        let pat = raw_pat.trim();
        if pat.is_empty() {
            continue;
        }
        if let Some(neg) = pat.strip_prefix('-') {
            active_patterns.retain(|existing| !glob_match_ci(neg, existing));
        } else if !active_patterns.iter().any(|p| p == pat) {
            active_patterns.push(pat.to_string());
        }
    }

    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // Explicit SetEnv pairs take precedence (first occurrence wins, matching OpenSSH).
    for (k, v) in set_env {
        let key = k.trim();
        if key.is_empty() || key.contains('=') || key.contains('\0') {
            continue;
        }
        if seen.insert(key.to_string()) {
            out.push((key.to_string(), v.clone()));
        }
    }

    if !active_patterns.is_empty() {
        let mut matched_local: Vec<(String, String)> = local_env
            .into_iter()
            .filter(|(k, _)| {
                !k.is_empty()
                    && !seen.contains(*k)
                    && active_patterns.iter().any(|pat| glob_match_ci(pat, k))
            })
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        matched_local.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in matched_local {
            if seen.insert(k.clone()) {
                out.push((k, v));
            }
        }
    }

    out
}

/// Drops non-UTF-8 or non-portable bare `"UTF-8"` locale values (such as macOS GUI
/// `LC_CTYPE=UTF-8` or POSIX `LANG=C`) and non-UTF-8 `LESSCHARSET` values that came from
/// `SendEnv` rather than explicit `SetEnv`, preventing remote servers from falling back to `C`
/// locale or escaping UTF-8 bytes as `<E6><B7><BB>` in `less` / `git diff` / `git log` / `vim`.
pub fn sanitize_forwarded_locale_env(
    set_env: &[(String, String)],
    resolved: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let explicit_keys: HashSet<&str> = set_env.iter().map(|(k, _)| k.trim()).collect();
    resolved
        .into_iter()
        .filter(|(k, v)| {
            if explicit_keys.contains(k.as_str()) {
                return true;
            }
            if k == "LESSCHARSET" {
                return pawsh_core::is_utf8_lesscharset(v);
            }
            let is_locale_var = k == "LANG" || k.starts_with("LC_");
            if !is_locale_var {
                return true;
            }
            if pawsh_core::is_bare_utf8_locale(v) {
                return false;
            }
            if matches!(k.as_str(), "LANG" | "LC_ALL" | "LC_CTYPE") {
                return pawsh_core::is_valid_utf8_locale(v);
            }
            true
        })
        .collect()
}

/// Returns `true` when `send_env` explicitly suppresses `name` via a leading `-pattern`
/// negation without a subsequent matching positive pattern.
fn is_env_negated_by_send_env(send_env: &[String], name: &str) -> bool {
    let mut negated = false;
    for raw_pat in send_env {
        let pat = raw_pat.trim();
        if pat.is_empty() {
            continue;
        }
        if let Some(neg) = pat.strip_prefix('-') {
            if glob_match_ci(neg, name) {
                negated = true;
            }
        } else if glob_match_ci(pat, name) {
            negated = false;
        }
    }
    negated
}

/// Resolves SSH PTY channel environment variables combining explicit `SetEnv`, sanitized
/// `SendEnv`, and UTF-8 terminal defaults (`LANG`, `LESSCHARSET=utf-8`, `COLORTERM=truecolor`),
/// returning `(name, value, is_explicit)` tuples where `is_explicit` is `true` for variables
/// configured by `SetEnv` / `SendEnv` and `false` for best-effort injected UTF-8 defaults.
pub fn resolve_ssh_pty_env_vars_tagged<'a, I>(
    set_env: &[(String, String)],
    send_env: &[String],
    local_env: I,
) -> Vec<(String, String, bool)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let local_pairs: Vec<(&'a str, &'a str)> = local_env.into_iter().collect();
    let resolved = resolve_channel_env_vars(set_env, send_env, local_pairs.iter().copied());
    let mut out: Vec<(String, String, bool)> = sanitize_forwarded_locale_env(set_env, resolved)
        .into_iter()
        .map(|(k, v)| (k, v, true))
        .collect();

    let has_key =
        |entries: &[(String, String, bool)], key: &str| entries.iter().any(|(k, _, _)| k == key);

    // Ensure a valid UTF-8 `LANG` unless `LANG` or `LC_ALL` is already provided or negated.
    if !has_key(&out, "LANG")
        && !has_key(&out, "LC_ALL")
        && !is_env_negated_by_send_env(send_env, "LANG")
    {
        let lang = local_pairs
            .iter()
            .find_map(|(k, v)| {
                (*k == "LANG" && pawsh_core::is_valid_utf8_locale(v)).then(|| v.trim().to_string())
            })
            .unwrap_or_else(|| pawsh_core::DEFAULT_UTF8_LOCALE.to_string());
        out.push(("LANG".to_string(), lang, false));
    }

    // Ensure `LESSCHARSET=utf-8` so `less` / `git diff` / `git log` never fall back to `<XX>`
    // byte-escaping when the remote server accepts `LESSCHARSET` (or `AcceptEnv *`).
    if !has_key(&out, "LESSCHARSET") && !is_env_negated_by_send_env(send_env, "LESSCHARSET") {
        let lesscharset = local_pairs
            .iter()
            .find_map(|(k, v)| {
                (*k == "LESSCHARSET" && pawsh_core::is_utf8_lesscharset(v))
                    .then(|| v.trim().to_string())
            })
            .unwrap_or_else(|| pawsh_core::DEFAULT_LESSCHARSET.to_string());
        out.push(("LESSCHARSET".to_string(), lesscharset, false));
    }

    if !has_key(&out, "COLORTERM") && !is_env_negated_by_send_env(send_env, "COLORTERM") {
        out.push(("COLORTERM".to_string(), "truecolor".to_string(), false));
    }

    out
}

/// Resolves SSH PTY channel environment variables combining explicit `SetEnv`, sanitized
/// `SendEnv`, and UTF-8 terminal defaults (`LANG`, `LESSCHARSET=utf-8`, `COLORTERM=truecolor`).
///
/// Always preserves explicit `SetEnv` overrides verbatim and honors `SendEnv -NAME` negations so
/// interactive remote shells and PTY exec channels render UTF-8 in `git diff`, `git log`, `less`,
/// and `vim` even when connecting from Windows or macOS GUI launches whose process environment
/// lacks `LANG` / `LESSCHARSET`.
pub fn resolve_ssh_pty_env_vars<'a, I>(
    set_env: &[(String, String)],
    send_env: &[String],
    local_env: I,
) -> Vec<(String, String)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    resolve_ssh_pty_env_vars_tagged(set_env, send_env, local_env)
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect()
}

/// Resolves `SetEnv` and `SendEnv` against the current process environment (`std::env::vars()`),
/// stripping non-portable bare `"UTF-8"` or non-UTF-8 locale values forwarded via `SendEnv`.
pub fn resolve_process_env_vars(
    set_env: &[(String, String)],
    send_env: &[String],
) -> Vec<(String, String)> {
    let vars: Vec<(String, String)> = std::env::vars().collect();
    let resolved = resolve_channel_env_vars(
        set_env,
        send_env,
        vars.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    );
    sanitize_forwarded_locale_env(set_env, resolved)
}

/// Resolves SSH PTY channel environment variables against `std::env::vars()`, injecting safe
/// UTF-8 defaults (`LANG`, `LESSCHARSET=utf-8`, `COLORTERM=truecolor`) unless overridden or
/// negated by profile `SetEnv` / `SendEnv`.
pub fn resolve_process_pty_env_vars(
    set_env: &[(String, String)],
    send_env: &[String],
) -> Vec<(String, String)> {
    let vars: Vec<(String, String)> = std::env::vars().collect();
    resolve_ssh_pty_env_vars(
        set_env,
        send_env,
        vars.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    )
}

/// Tagged variant of [`resolve_process_pty_env_vars`] distinguishing explicit `SetEnv`/`SendEnv`
/// entries (`is_explicit == true`) from best-effort UTF-8 defaults (`is_explicit == false`).
pub fn resolve_process_pty_env_vars_tagged(
    set_env: &[(String, String)],
    send_env: &[String],
) -> Vec<(String, String, bool)> {
    let vars: Vec<(String, String)> = std::env::vars().collect();
    resolve_ssh_pty_env_vars_tagged(
        set_env,
        send_env,
        vars.iter().map(|(k, v)| (k.as_str(), v.as_str())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::AsyncReadExt as _;
    use tokio::net::TcpListener;

    fn build_raw_x11_setup(
        byte_order: X11ByteOrder,
        major: u16,
        minor: u16,
        auth_name: &[u8],
        auth_data: &[u8],
        pad_fill: u8,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(byte_order.to_byte());
        out.push(0x00);
        out.extend_from_slice(&byte_order.write_u16(major));
        out.extend_from_slice(&byte_order.write_u16(minor));
        out.extend_from_slice(&byte_order.write_u16(u16::try_from(auth_name.len()).unwrap()));
        out.extend_from_slice(&byte_order.write_u16(u16::try_from(auth_data.len()).unwrap()));
        out.extend_from_slice(&[0x00, 0x00]);
        out.extend_from_slice(auth_name);
        out.resize(out.len() + x11_pad4(auth_name.len()), pad_fill);
        out.extend_from_slice(auth_data);
        out.resize(out.len() + x11_pad4(auth_data.len()), pad_fill);
        out
    }

    fn make_test_config(
        target: X11DisplayTarget,
        fake_cookie: &[u8],
        real_cookie: Option<&[u8]>,
        trusted: bool,
        expires_at: Option<Instant>,
    ) -> X11ForwardingConfig {
        X11ForwardingConfig {
            display: ":0".to_string(),
            screen: 0,
            target,
            auth_protocol: X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.to_string(),
            auth_cookie_hex: encode_hex_zeroizing(fake_cookie),
            fake_cookie: Zeroizing::new(fake_cookie.to_vec()),
            real_cookie: real_cookie.map(|c| Zeroizing::new(c.to_vec())),
            trusted,
            expires_at,
        }
    }

    #[tokio::test]
    async fn substitutes_real_cookie_for_same_and_differing_lengths_in_both_byte_orders() {
        let fake_cookie = [0x10u8; 16];
        let cases: &[(&str, Option<&[u8]>)] = &[
            ("same-16", Some(&[0x99u8; 16])),
            ("shorter-13-needs-3-pad", Some(&[0x77u8; 13])),
            ("longer-17-needs-3-pad", Some(&[0x55u8; 17])),
            ("longer-19-needs-1-pad", Some(&[0x33u8; 19])),
            ("longer-20-aligned", Some(&[0x22u8; 20])),
            ("no-local-cookie-strips-auth", None),
        ];

        for order in [X11ByteOrder::BigEndian, X11ByteOrder::LittleEndian] {
            for &(label, real_opt) in cases {
                let cfg = make_test_config(
                    X11DisplayTarget::Tcp {
                        host: "127.0.0.1".into(),
                        port: 6000,
                    },
                    &fake_cookie,
                    real_opt,
                    true,
                    None,
                );
                // Debug must never reveal either cookie.
                let cfg_dbg = format!("{cfg:?}");
                assert!(!cfg_dbg.contains("10101010"));

                let (mut client_end, mut proxy_remote_end) = tokio::io::duplex(2048);
                let (mut proxy_local_end, mut server_end) = tokio::io::duplex(2048);

                let setup_bytes =
                    build_raw_x11_setup(order, 11, 0, b"MIT-MAGIC-COOKIE-1", &fake_cookie, 0xcc);
                let client_tail = b"GET_WINDOW_ATTRS";
                let server_reply = b"X11_SETUP_SUCCESS";

                let client_task = tokio::spawn(async move {
                    client_end.write_all(&setup_bytes).await.unwrap();
                    client_end.write_all(client_tail).await.unwrap();
                    client_end.shutdown().await.unwrap();
                    let mut reply = Vec::new();
                    client_end.read_to_end(&mut reply).await.unwrap();
                    reply
                });

                let server_task = tokio::spawn(async move {
                    let parsed =
                        X11SetupPacket::read_from_async(&mut server_end, Duration::from_secs(2))
                            .await
                            .expect("server parses rewritten setup");
                    let mut tail = Vec::new();
                    server_end.read_to_end(&mut tail).await.unwrap();
                    server_end.write_all(server_reply).await.unwrap();
                    server_end.shutdown().await.unwrap();
                    (parsed, tail)
                });

                relay_x11_streams(
                    &mut proxy_remote_end,
                    &mut proxy_local_end,
                    &cfg,
                    Duration::from_secs(2),
                )
                .await
                .unwrap_or_else(|e| panic!("relay failed for {order:?}/{label}: {e}"));

                let (rewritten, received_tail) = server_task.await.unwrap();
                let got_reply = client_task.await.unwrap();

                assert_eq!(rewritten.byte_order, order, "{label}");
                assert_eq!(rewritten.protocol_major, 11, "{label}");
                assert_eq!(rewritten.protocol_minor, 0, "{label}");
                if let Some(expected_real) = real_opt {
                    assert_eq!(
                        rewritten.auth_protocol_name, b"MIT-MAGIC-COOKIE-1",
                        "{label}"
                    );
                    assert_eq!(
                        rewritten.auth_protocol_data.as_slice(),
                        expected_real,
                        "{label}"
                    );
                } else {
                    assert_eq!(rewritten.auth_protocol_name, b"" as &[u8], "{label}");
                    assert_eq!(rewritten.auth_protocol_data.as_slice(), b"", "{label}");
                }
                assert_eq!(received_tail, client_tail, "{label}");
                assert_eq!(got_reply, server_reply, "{label}");
            }
        }
    }

    #[tokio::test]
    async fn setup_read_timeout_fires_on_stalled_x11_channel() {
        let (_client_hold, mut proxy_remote_end) = tokio::io::duplex(64);
        let cfg = make_test_config(
            X11DisplayTarget::Tcp {
                host: "127.0.0.1".into(),
                port: 6000,
            },
            &[0xaa; 16],
            Some(&[0xbb; 16]),
            true,
            None,
        );

        let err =
            validate_and_rewrite_x11_setup(&mut proxy_remote_end, &cfg, Duration::from_millis(50))
                .await
                .expect_err("stalled client must time out");
        assert!(matches!(err, X11Error::SetupReadTimeout));
    }

    #[test]
    fn enforces_forward_x11_timeout_semantics_for_trusted_untrusted_and_zero() {
        let base = Instant::now();

        // Trusted mode never sets an expiry deadline even if timeout_secs is configured.
        assert_eq!(
            X11ForwardingConfig::compute_expiry_deadline(true, None, base),
            None
        );
        assert_eq!(
            X11ForwardingConfig::compute_expiry_deadline(true, Some(30), base),
            None
        );

        // Untrusted default timeout is 1200s (20 minutes per OpenSSH).
        let default_deadline =
            X11ForwardingConfig::compute_expiry_deadline(false, None, base).expect("default");
        assert_eq!(
            default_deadline.duration_since(base),
            Duration::from_secs(DEFAULT_FORWARD_X11_TIMEOUT_SECS)
        );

        // Untrusted explicit `0` disables timeout.
        assert_eq!(
            X11ForwardingConfig::compute_expiry_deadline(false, Some(0), base),
            None
        );

        // Untrusted explicit positive timeout enforces exact boundary.
        let custom_deadline =
            X11ForwardingConfig::compute_expiry_deadline(false, Some(45), base).expect("custom");
        let cfg = make_test_config(
            X11DisplayTarget::Tcp {
                host: "127.0.0.1".into(),
                port: 6000,
            },
            &[0x11; 16],
            Some(&[0x22; 16]),
            false,
            Some(custom_deadline),
        );
        assert!(!cfg.is_expired_at(base + Duration::from_secs(44)));
        assert!(cfg.is_expired_at(base + Duration::from_secs(45)));
        assert!(cfg.is_expired_at(base + Duration::from_secs(46)));
    }

    #[tokio::test]
    async fn proxy_x11_channel_never_dials_local_display_on_bad_cookie_or_expired_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_clone = Arc::clone(&accepted);
        let server_task = tokio::spawn(async move {
            while let Ok((_sock, _)) = listener.accept().await {
                accepted_clone.fetch_add(1, Ordering::SeqCst);
            }
        });

        let fake = [0x11u8; 16];
        let wrong = [0x22u8; 16];
        let real = [0x33u8; 16];

        // 1. Wrong cookie -> rejected before dialing local X11 display.
        let cfg_valid = make_test_config(
            X11DisplayTarget::Tcp {
                host: "127.0.0.1".into(),
                port,
            },
            &fake,
            Some(&real),
            true,
            None,
        );
        let (mut client_bad, mut proxy_bad) = tokio::io::duplex(256);
        let bad_setup = build_raw_x11_setup(
            X11ByteOrder::LittleEndian,
            11,
            0,
            b"MIT-MAGIC-COOKIE-1",
            &wrong,
            0,
        );
        client_bad.write_all(&bad_setup).await.unwrap();
        let err = proxy_x11_channel(
            &mut proxy_bad,
            &cfg_valid,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .await
        .expect_err("wrong cookie must be rejected");
        assert!(matches!(err, X11Error::CookieMismatch));

        // 2. Expired ForwardX11Timeout -> rejected immediately even with the right fake cookie.
        let expired_deadline = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        let cfg_expired = make_test_config(
            X11DisplayTarget::Tcp {
                host: "127.0.0.1".into(),
                port,
            },
            &fake,
            Some(&real),
            false,
            Some(expired_deadline),
        );
        let (mut client_exp, mut proxy_exp) = tokio::io::duplex(256);
        let good_setup = build_raw_x11_setup(
            X11ByteOrder::LittleEndian,
            11,
            0,
            b"MIT-MAGIC-COOKIE-1",
            &fake,
            0,
        );
        client_exp.write_all(&good_setup).await.unwrap();
        let err = proxy_x11_channel(
            &mut proxy_exp,
            &cfg_expired,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .await
        .expect_err("expired ForwardX11Timeout must be rejected");
        assert!(matches!(err, X11Error::Expired));

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            0,
            "local X11 server must receive zero connections for rejected/expired channels"
        );
        server_task.abort();
    }

    #[test]
    fn parses_tcp_ipv6_and_unix_x11_displays() {
        assert_eq!(
            parse_x11_display("localhost:10.2"),
            Some((
                X11DisplayTarget::Tcp {
                    host: "127.0.0.1".into(),
                    port: 6010,
                },
                2
            ))
        );
        assert_eq!(
            parse_x11_display("192.168.1.9:0"),
            Some((
                X11DisplayTarget::Tcp {
                    host: "192.168.1.9".into(),
                    port: 6000,
                },
                0
            ))
        );
        assert_eq!(
            parse_x11_display("[::1]:1.0"),
            Some((
                X11DisplayTarget::Tcp {
                    host: "::1".into(),
                    port: 6001,
                },
                0
            ))
        );
        assert_eq!(
            parse_x11_display("/private/tmp/com.apple.launchd.abc/org.xquartz:0"),
            Some((
                X11DisplayTarget::UnixSocket {
                    path: PathBuf::from("/private/tmp/com.apple.launchd.abc/org.xquartz:0"),
                },
                0
            ))
        );

        let local = parse_x11_display(":0.1").unwrap();
        assert_eq!(local.1, 1);
        #[cfg(unix)]
        assert_eq!(
            local.0,
            X11DisplayTarget::UnixSocket {
                path: PathBuf::from("/tmp/.X11-unix/X0"),
            }
        );
        #[cfg(not(unix))]
        assert_eq!(
            local.0,
            X11DisplayTarget::Tcp {
                host: "127.0.0.1".into(),
                port: 6000,
            }
        );

        assert!(parse_x11_display("").is_none());
        assert!(parse_x11_display("invalid").is_none());
    }

    #[test]
    fn generates_distinct_32_hex_x11_cookies() {
        let a = generate_x11_cookie_hex();
        let b = generate_x11_cookie_hex();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn resolves_set_env_and_send_env_with_globs_negation_and_precedence() {
        let set_env = vec![
            ("FOO".to_string(), "explicit".to_string()),
            ("LANG".to_string(), "C.UTF-8".to_string()),
        ];
        let send_env = vec![
            "LANG".to_string(),
            "LC_*".to_string(),
            "COLORTERM".to_string(),
            "-COLORTERM".to_string(),
        ];
        let local = [
            ("LANG", "en_US.UTF-8"),
            ("LC_ALL", "en_US.UTF-8"),
            ("LC_CTYPE", "UTF-8"),
            ("COLORTERM", "truecolor"),
            ("PATH", "/usr/bin"),
        ];

        let resolved = resolve_channel_env_vars(&set_env, &send_env, local);
        assert_eq!(
            resolved,
            vec![
                ("FOO".to_string(), "explicit".to_string()),
                ("LANG".to_string(), "C.UTF-8".to_string()),
                ("LC_ALL".to_string(), "en_US.UTF-8".to_string()),
                ("LC_CTYPE".to_string(), "UTF-8".to_string()),
            ]
        );

        let sanitized = sanitize_forwarded_locale_env(&set_env, resolved);
        assert_eq!(
            sanitized,
            vec![
                ("FOO".to_string(), "explicit".to_string()),
                ("LANG".to_string(), "C.UTF-8".to_string()),
                ("LC_ALL".to_string(), "en_US.UTF-8".to_string()),
            ]
        );

        // Explicit `SetEnv LC_CTYPE=UTF-8` is preserved verbatim.
        let explicit_set = vec![("LC_CTYPE".to_string(), "UTF-8".to_string())];
        let explicit_resolved = resolve_channel_env_vars(&explicit_set, &send_env, local);
        let explicit_sanitized = sanitize_forwarded_locale_env(&explicit_set, explicit_resolved);
        assert!(
            explicit_sanitized
                .iter()
                .any(|(k, v)| k == "LC_CTYPE" && v == "UTF-8")
        );
    }

    #[test]
    fn resolves_ssh_pty_utf8_defaults_and_honors_overrides_and_negations() {
        // 1. Default profile on Windows / macOS GUI (no local LANG / LESSCHARSET):
        //    injects UTF-8 LANG, LESSCHARSET=utf-8, and COLORTERM=truecolor.
        let empty_env: [(&str, &str); 0] = [];
        let defaults = resolve_ssh_pty_env_vars(&[], &[], empty_env);
        assert_eq!(
            defaults,
            vec![
                (
                    "LANG".to_string(),
                    pawsh_core::DEFAULT_UTF8_LOCALE.to_string()
                ),
                (
                    "LESSCHARSET".to_string(),
                    pawsh_core::DEFAULT_LESSCHARSET.to_string()
                ),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
        );

        // 2. Preserves local valid UTF-8 LANG and strips non-UTF-8 LC_ALL=C / LESSCHARSET=dos.
        let dirty_local = [
            ("LANG", "zh_CN.UTF-8"),
            ("LC_ALL", "C"),
            ("LC_CTYPE", "UTF-8"),
            ("LESSCHARSET", "dos"),
        ];
        let send_all = vec![
            "LANG".to_string(),
            "LC_*".to_string(),
            "LESSCHARSET".to_string(),
        ];
        let cleaned = resolve_ssh_pty_env_vars(&[], &send_all, dirty_local);
        assert_eq!(
            cleaned,
            vec![
                ("LANG".to_string(), "zh_CN.UTF-8".to_string()),
                ("LESSCHARSET".to_string(), "utf-8".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
        );

        // 3. Explicit SetEnv and SendEnv `-PATTERN` negations are strictly honored.
        let explicit = vec![("LANG".to_string(), "C.UTF-8".to_string())];
        let negated = vec!["-LESSCHARSET".to_string(), "-COLORTERM".to_string()];
        let custom = resolve_ssh_pty_env_vars(&explicit, &negated, dirty_local);
        assert_eq!(custom, vec![("LANG".to_string(), "C.UTF-8".to_string())]);

        // 4. Explicit SetEnv LC_ALL suppresses redundant LANG injection.
        let lc_all_only = vec![("LC_ALL".to_string(), "en_US.UTF-8".to_string())];
        let with_lc_all = resolve_ssh_pty_env_vars(&lc_all_only, &[], empty_env);
        assert!(
            with_lc_all
                .iter()
                .any(|(k, v)| k == "LC_ALL" && v == "en_US.UTF-8")
        );
        assert!(!with_lc_all.iter().any(|(k, _)| k == "LANG"));
        assert!(
            with_lc_all
                .iter()
                .any(|(k, v)| k == "LESSCHARSET" && v == "utf-8")
        );
    }
}
