//! OpenSSH X11 forwarding (`ForwardX11` / `ForwardX11Trusted`) local display resolution,
//! incoming X11 channel proxy stream, and `SetEnv` / `SendEnv` environment variable resolution.

use crate::ssh_config::glob_match_ci;
use russh::keys::key::safe_rng;
use russh::keys::ssh_key::rand_core::Rng;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

/// Local X11 display server target resolved from `$DISPLAY`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum X11DisplayTarget {
    /// TCP X11 listener (`127.0.0.1:6000 + display_num` or explicit remote host).
    Tcp { host: String, port: u16 },
    /// Unix domain socket (e.g. `/tmp/.X11-unix/X0` or macOS XQuartz launchd socket).
    UnixSocket { path: PathBuf },
}

/// Active X11 forwarding parameters attached to an SSH session & channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X11ForwardingConfig {
    pub display: String,
    pub screen: u32,
    pub target: X11DisplayTarget,
    pub auth_protocol: String,
    pub auth_cookie_hex: String,
    pub trusted: bool,
}

impl X11ForwardingConfig {
    /// Resolves X11 forwarding configuration from `display` (or `$DISPLAY`, falling back to `:0`).
    pub fn from_display(display: Option<&str>, trusted: bool) -> Option<Self> {
        let raw = display
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                std::env::var("DISPLAY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| ":0".to_string());

        let (target, screen) = parse_x11_display(&raw)?;
        Some(Self {
            display: raw,
            screen,
            target,
            auth_protocol: "MIT-MAGIC-COOKIE-1".to_string(),
            auth_cookie_hex: generate_x11_cookie_hex(),
            trusted,
        })
    }
}

/// Parses an X11 `DISPLAY` string (`:0`, `:0.1`, `unix:0`, `localhost:10.0`, `[::1]:0.0`, or
/// macOS launchd `/private/tmp/...:0`) into a local [`X11DisplayTarget`] and screen number.
pub fn parse_x11_display(display: &str) -> Option<(X11DisplayTarget, u32)> {
    let trimmed = display.trim();
    if trimmed.is_empty() {
        return None;
    }

    // macOS XQuartz launchd socket paths look like `/private/tmp/com.apple.launchd.../org.xquartz:0`
    // (or with an optional `.screen` suffix such as `:0.1`, where the socket path itself omits `.1`).
    if trimmed.starts_with('/') {
        let (path_part, screen) = if let Some((base, suffix)) = trimmed.rsplit_once(':') {
            if let Some((disp, scr)) = suffix.split_once('.') {
                let scr_num = scr.parse::<u32>().ok()?;
                (format!("{base}:{disp}"), scr_num)
            } else {
                (trimmed.to_string(), 0)
            }
        } else {
            (trimmed.to_string(), 0)
        };
        return Some((
            X11DisplayTarget::UnixSocket {
                path: PathBuf::from(path_part),
            },
            screen,
        ));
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
            return Some((
                X11DisplayTarget::UnixSocket {
                    path: PathBuf::from(format!("/tmp/.X11-unix/X{display_num}")),
                },
                screen,
            ));
        }
        #[cfg(not(unix))]
        {
            return Some((
                X11DisplayTarget::Tcp {
                    host: "127.0.0.1".to_string(),
                    port,
                },
                screen,
            ));
        }
    }

    let tcp_host = if host_clean.eq_ignore_ascii_case("localhost") {
        "127.0.0.1".to_string()
    } else {
        host_clean.to_string()
    };
    Some((
        X11DisplayTarget::Tcp {
            host: tcp_host,
            port,
        },
        screen,
    ))
}

/// Generates a cryptographically random 128-bit MIT-MAGIC-COOKIE-1 encoded as 32 lowercase hex chars.
pub fn generate_x11_cookie_hex() -> String {
    let mut bytes = [0u8; 16];
    let mut rng = safe_rng();
    rng.fill_bytes(&mut bytes);
    let mut out = String::with_capacity(32);
    for byte in bytes {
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
    let local_pairs: Vec<(&'a str, &'a str)> = local_env.into_iter().collect();
    let resolved = resolve_channel_env_vars(set_env, send_env, local_pairs.iter().copied());
    let mut out = sanitize_forwarded_locale_env(set_env, resolved);

    let has_key = |entries: &[(String, String)], key: &str| entries.iter().any(|(k, _)| k == key);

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
        out.push(("LANG".to_string(), lang));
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
        out.push(("LESSCHARSET".to_string(), lesscharset));
    }

    if !has_key(&out, "COLORTERM") && !is_env_negated_by_send_env(send_env, "COLORTERM") {
        out.push(("COLORTERM".to_string(), "truecolor".to_string()));
    }

    out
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

#[cfg(test)]
mod tests {
    use super::*;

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
