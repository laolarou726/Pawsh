//! Real, capability-gated sandboxed I/O implementations for external plugins:
//! - `NETWORK_IO`: pure-Rust `reqwest` (`rustls` + `ring`), HTTPS-only (loopback HTTP opt-in for
//!   tests), manifest & user-approved domain allow-list, `Policy::none()` + strict per-hop redirect
//!   validation (preventing SSRF bypasses), 10s timeout, 2 MiB response cap, off UI thread!
//! - `FILESYSTEM_READ`: canonicalized directory jail rejecting `../` and symlink escapes, regular
//!   file check, 2 MiB file size cap!
//! - `TERMINAL_READ` / `TERMINAL_WRITE`: `TerminalBridge` trait preserving env-isolation guards
//!   and secret redaction.

use crate::api::RuntimeError;
use crate::permissions::{canonicalize_and_verify_jail, is_domain_approved};
use pawsh_core::PluginId;
use reqwest::redirect::Policy;
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Once;
use std::time::Duration;

/// Hard per-request timeout for external plugin `NETWORK_IO` calls (10 seconds).
pub const NETWORK_IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Hard response body cap for external plugin `NETWORK_IO` calls (`2 MiB`).
pub const MAX_NETWORK_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
/// Maximum HTTP redirect hops validated against the domain allow-list.
pub const MAX_NETWORK_REDIRECT_HOPS: usize = 5;
/// Hard file size cap for external plugin `FILESYSTEM_READ` calls (`2 MiB`).
pub const MAX_FS_READ_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum scrollback lines returned per `TERMINAL_READ` call.
pub const MAX_TERMINAL_READ_LINES: usize = 200;
/// Maximum UTF-8 byte length accepted per `TERMINAL_WRITE` call (`4 KiB`).
pub const MAX_TERMINAL_WRITE_BYTES: usize = 4096;

static RUSTLS_RING_INIT: Once = Once::new();

/// Ensures `rustls` installs its pure-Rust `ring` crypto provider before creating any `reqwest` client.
#[expect(
    deprecated,
    reason = "pure-Rust ring provider avoids aws-lc-sys/CMake/NASM across all 6 CI targets"
)]
pub fn ensure_rustls_ring_provider() {
    RUSTLS_RING_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Returns `true` when `host` is a loopback address (`127.0.0.1`, `localhost`, `::1`).
#[inline]
pub fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Outbound HTTP request specification passed by an external plugin (`NETWORK_IO`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalHttpRequest {
    #[serde(default = "default_http_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

fn default_http_method() -> String {
    "GET".to_string()
}

/// Outbound HTTP response returned to an external plugin (`NETWORK_IO`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalHttpResponse {
    pub status: u16,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// Validates a target URL against scheme, credentials, and approved domain allow-list rules.
pub fn validate_sandboxed_url(
    plugin_id: &PluginId,
    raw_url: &str,
    approved_domains: &[String],
    allow_loopback_http: bool,
) -> Result<Url, RuntimeError> {
    if raw_url.trim().is_empty() || raw_url.chars().any(char::is_control) {
        return Err(RuntimeError::NetworkDenied {
            plugin_id: plugin_id.clone(),
            url: raw_url.to_string(),
            reason: "URL is empty or contains control characters".to_string(),
        });
    }
    let parsed = Url::parse(raw_url).map_err(|err| RuntimeError::NetworkDenied {
        plugin_id: plugin_id.clone(),
        url: raw_url.to_string(),
        reason: format!("invalid URL: {err}"),
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(RuntimeError::NetworkDenied {
            plugin_id: plugin_id.clone(),
            url: raw_url.to_string(),
            reason: "embedded URL credentials are forbidden".to_string(),
        });
    }
    let Some(host) = parsed.host_str() else {
        return Err(RuntimeError::NetworkDenied {
            plugin_id: plugin_id.clone(),
            url: raw_url.to_string(),
            reason: "URL missing host".to_string(),
        });
    };
    let scheme = parsed.scheme();
    let scheme_ok = match scheme {
        "https" => true,
        "http" => allow_loopback_http && is_loopback_host(host),
        _ => false,
    };
    if !scheme_ok {
        return Err(RuntimeError::NetworkDenied {
            plugin_id: plugin_id.clone(),
            url: raw_url.to_string(),
            reason: format!("scheme '{scheme}' is not allowed (HTTPS required)"),
        });
    }
    if !is_domain_approved(host, approved_domains) {
        return Err(RuntimeError::NetworkDenied {
            plugin_id: plugin_id.clone(),
            url: raw_url.to_string(),
            reason: format!("domain '{host}' is not in the plugin's approved domain allow-list"),
        });
    }
    Ok(parsed)
}

/// Executes a real, sandboxed outbound HTTP request on a dedicated background Tokio worker
/// (NEVER blocking the caller's GPUI UI thread when awaited, or isolated onto an async worker
/// thread when invoked synchronously from a WASM/Lua host callback).
pub async fn execute_sandboxed_http_async(
    plugin_id: &PluginId,
    request: &ExternalHttpRequest,
    approved_domains: &[String],
    allow_loopback_http: bool,
) -> Result<ExternalHttpResponse, RuntimeError> {
    ensure_rustls_ring_provider();

    let method = Method::from_bytes(request.method.trim().to_ascii_uppercase().as_bytes())
        .map_err(|err| RuntimeError::InvalidArgument(format!("invalid HTTP method: {err}")))?;
    if !matches!(
        method,
        Method::GET | Method::HEAD | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    ) {
        return Err(RuntimeError::InvalidArgument(format!(
            "HTTP method '{}' is not permitted in external plugin sandbox",
            method.as_str()
        )));
    }

    let mut current_url = validate_sandboxed_url(
        plugin_id,
        &request.url,
        approved_domains,
        allow_loopback_http,
    )?;

    // `Policy::none()` disables automatic redirect following so EVERY hop is explicitly
    // re-validated against scheme + domain allow-list before connecting (blocks SSRF!).
    let client = reqwest::Client::builder()
        .user_agent(format!("Pawsh-Plugin/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(NETWORK_IO_TIMEOUT)
        .timeout(NETWORK_IO_TIMEOUT)
        .redirect(Policy::none())
        .build()
        .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;

    let mut current_method = method;
    let mut current_body = request.body.clone();

    for hop in 0..=MAX_NETWORK_REDIRECT_HOPS {
        let mut req_builder = client.request(current_method.clone(), current_url.clone());
        for (name, value) in &request.headers {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("host")
                || trimmed_name.eq_ignore_ascii_case("content-length")
            {
                continue;
            }
            req_builder = req_builder.header(trimmed_name, value.as_str());
        }
        if let Some(ref body) = current_body {
            req_builder = req_builder.body(body.clone());
        }

        let mut resp = req_builder
            .send()
            .await
            .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;

        let status = resp.status();
        if status.is_redirection() {
            if hop >= MAX_NETWORK_REDIRECT_HOPS {
                return Err(RuntimeError::NetworkDenied {
                    plugin_id: plugin_id.clone(),
                    url: current_url.to_string(),
                    reason: format!("exceeded maximum redirect hops ({MAX_NETWORK_REDIRECT_HOPS})"),
                });
            }
            let Some(loc_hdr) = resp.headers().get(reqwest::header::LOCATION) else {
                return Err(RuntimeError::NetworkError(
                    "redirect response missing Location header".to_string(),
                ));
            };
            let loc_str = loc_hdr.to_str().map_err(|_| RuntimeError::NetworkDenied {
                plugin_id: plugin_id.clone(),
                url: current_url.to_string(),
                reason: "redirect Location header contains non-ASCII bytes".to_string(),
            })?;
            let resolved =
                current_url
                    .join(loc_str)
                    .map_err(|err| RuntimeError::NetworkDenied {
                        plugin_id: plugin_id.clone(),
                        url: loc_str.to_string(),
                        reason: format!("invalid redirect URL: {err}"),
                    })?;
            current_url = validate_sandboxed_url(
                plugin_id,
                resolved.as_str(),
                approved_domains,
                allow_loopback_http,
            )?;
            if matches!(status.as_u16(), 301..=303) && current_method != Method::HEAD {
                current_method = Method::GET;
                current_body = None;
            }
            continue;
        }

        if let Some(content_len) = resp.content_length()
            && content_len > MAX_NETWORK_RESPONSE_BYTES as u64
        {
            return Err(RuntimeError::NetworkError(format!(
                "response exceeds maximum allowed size ({MAX_NETWORK_RESPONSE_BYTES} bytes)"
            )));
        }

        let mut headers = BTreeMap::new();
        for (k, v) in resp.headers() {
            if let Ok(val) = v.to_str() {
                headers.insert(k.as_str().to_string(), val.to_string());
            }
        }

        let mut buf = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|err| RuntimeError::NetworkError(err.to_string()))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_NETWORK_RESPONSE_BYTES {
                return Err(RuntimeError::NetworkError(format!(
                    "response body exceeded maximum cap ({MAX_NETWORK_RESPONSE_BYTES} bytes)"
                )));
            }
            buf.extend_from_slice(&chunk);
        }

        let body = String::from_utf8_lossy(&buf).into_owned();
        return Ok(ExternalHttpResponse {
            status: status.as_u16(),
            headers,
            body,
        });
    }

    Err(RuntimeError::NetworkError(
        "unexpected termination of HTTP redirect loop".to_string(),
    ))
}

/// Synchronous bridge used by WASM/Lua host imports: spawns the async HTTP request onto a
/// dedicated background worker thread with its own Tokio current-thread runtime so it works
/// reliably whether called inside or outside an existing Tokio runtime.
pub fn execute_sandboxed_http_blocking(
    plugin_id: &PluginId,
    request: &ExternalHttpRequest,
    approved_domains: &[String],
    allow_loopback_http: bool,
) -> Result<ExternalHttpResponse, RuntimeError> {
    // Validate synchronously first so denied URLs return immediately with zero thread overhead.
    let _ = validate_sandboxed_url(
        plugin_id,
        &request.url,
        approved_domains,
        allow_loopback_http,
    )?;

    let pid = plugin_id.clone();
    let req = request.clone();
    let domains = approved_domains.to_vec();
    let handle = std::thread::Builder::new()
        .name("pawsh-plugin-http".to_string())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;
            rt.block_on(execute_sandboxed_http_async(
                &pid,
                &req,
                &domains,
                allow_loopback_http,
            ))
        })
        .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;

    handle.join().unwrap_or_else(|_| {
        Err(RuntimeError::NetworkError(
            "plugin HTTP worker thread panicked".to_string(),
        ))
    })
}

/// Result returned by a sandboxed `FILESYSTEM_READ` call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalFsReadResponse {
    pub path: String,
    pub content: String,
    pub bytes: u64,
}

/// Performs a real, canonicalized, symlink-escape-proof read-only file read (`FILESYSTEM_READ`).
pub fn execute_sandboxed_fs_read(
    plugin_id: &PluginId,
    requested_path: &str,
    approved_roots: &[PathBuf],
) -> Result<ExternalFsReadResponse, RuntimeError> {
    let canonical = canonicalize_and_verify_jail(plugin_id, requested_path, approved_roots)?;
    let meta = std::fs::metadata(&canonical).map_err(|err| RuntimeError::FilesystemDenied {
        plugin_id: plugin_id.clone(),
        path: requested_path.to_string(),
        reason: format!("cannot stat file: {err}"),
    })?;
    if !meta.is_file() {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: "target is not a regular file".to_string(),
        });
    }
    if meta.len() > MAX_FS_READ_BYTES {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: format!("file exceeds maximum readable size ({MAX_FS_READ_BYTES} bytes)"),
        });
    }
    let file = std::fs::File::open(&canonical).map_err(|source| RuntimeError::Io {
        path: canonical.clone(),
        source,
    })?;
    let mut limited = file.take(MAX_FS_READ_BYTES + 1);
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len().min(64 * 1024)).unwrap_or(0));
    limited
        .read_to_end(&mut bytes)
        .map_err(|source| RuntimeError::Io {
            path: canonical.clone(),
            source,
        })?;
    if bytes.len() as u64 > MAX_FS_READ_BYTES {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: format!("file grew past maximum readable size ({MAX_FS_READ_BYTES} bytes)"),
        });
    }
    let content = String::from_utf8_lossy(&bytes).into_owned();
    Ok(ExternalFsReadResponse {
        path: canonical.to_string_lossy().into_owned(),
        bytes: bytes.len() as u64,
        content,
    })
}

/// Terminal session summary exposed to external plugins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSessionInfo {
    pub session_id: String,
    pub title: String,
    pub transport_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env_tag: Option<String>,
}

/// Request payload for `TERMINAL_READ`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalScrollbackRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_scrollback_lines")]
    pub max_lines: u32,
}

const fn default_scrollback_lines() -> u32 {
    50
}

/// Response payload for `TERMINAL_READ`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalScrollbackResponse {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub lines: Vec<String>,
}

/// Request payload for `TERMINAL_WRITE`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalTerminalWriteRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    pub text: String,
}

/// Thread-safe host bridge connecting `TERMINAL_READ` and `TERMINAL_WRITE` host calls to live
/// workbench sessions while strictly preserving environment-isolation safety and secret redaction.
pub trait TerminalBridge: Send + Sync {
    /// Reads up to `max_lines` (capped at [`MAX_TERMINAL_READ_LINES`]) redacted scrollback lines.
    fn read_scrollback(
        &self,
        session_id: Option<&str>,
        max_lines: usize,
    ) -> Result<ExternalScrollbackResponse, RuntimeError>;

    /// Sends text to a terminal session. Implementations MUST refuse writes to env-isolated
    /// protected sessions (`PROD` / `STAGING`) so plugins can never bypass env-isolation safety!
    fn write_text(&self, session_id: Option<&str>, text: &str) -> Result<(), RuntimeError>;

    /// Returns metadata for the currently focused session, if any.
    fn active_session_info(&self) -> Option<ExternalSessionInfo>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn network_url_validation_blocks_http_and_unapproved_domains() {
        let pid = PluginId::from("com.test.net");
        let allowed = vec!["api.github.com".to_string(), "127.0.0.1".to_string()];

        validate_sandboxed_url(&pid, "https://api.github.com/zen", &allowed, false).unwrap();
        validate_sandboxed_url(&pid, "http://api.github.com/zen", &allowed, false).unwrap_err();
        validate_sandboxed_url(&pid, "https://evil.example/data", &allowed, false).unwrap_err();
        validate_sandboxed_url(&pid, "http://127.0.0.1:8080/ok", &allowed, false).unwrap_err();
        validate_sandboxed_url(&pid, "http://127.0.0.1:8080/ok", &allowed, true).unwrap();
        validate_sandboxed_url(&pid, "https://user:pass@api.github.com/", &allowed, false)
            .unwrap_err();
    }

    #[tokio::test]
    async fn real_network_io_allows_loopback_mock_and_blocks_ssrf_redirect() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 1024];
                let n = sock.read(&mut req_buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                if req_str.starts_with("GET /ok ") {
                    let body = r#"{"ok":true,"source":"mock"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else if req_str.starts_with("GET /ssrf ") {
                    let resp = "HTTP/1.1 302 Found\r\nLocation: https://evil-redirect.example/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.unwrap();
                }
            }
        });

        let pid = PluginId::from("com.test.net");
        let allowed = vec!["127.0.0.1".to_string()];

        // 1. Valid request to allowed loopback mock succeeds
        let ok_resp = execute_sandboxed_http_async(
            &pid,
            &ExternalHttpRequest {
                method: "GET".to_string(),
                url: format!("http://{addr}/ok"),
                headers: BTreeMap::new(),
                body: None,
            },
            &allowed,
            true,
        )
        .await
        .unwrap();
        assert_eq!(ok_resp.status, 200);
        assert!(ok_resp.body.contains("\"ok\":true"));

        // 2. Redirect to disallowed external domain is REJECTED by Policy::none() hop validator!
        let ssrf_res = execute_sandboxed_http_async(
            &pid,
            &ExternalHttpRequest {
                method: "GET".to_string(),
                url: format!("http://{addr}/ssrf"),
                headers: BTreeMap::new(),
                body: None,
            },
            &allowed,
            true,
        )
        .await;
        assert!(matches!(ssrf_res, Err(RuntimeError::NetworkDenied { .. })));

        server.await.unwrap();
    }
}
