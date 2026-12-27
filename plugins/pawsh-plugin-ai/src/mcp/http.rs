//! Pure-Rust Streamable HTTP JSON-RPC 2.0 MCP client (`reqwest` + `rustls` + `ring`).
//!
//! Features:
//! - HTTP `POST` JSON-RPC 2.0 endpoint supporting BOTH `application/json` and
//!   `text/event-stream` (SSE) responses.
//! - Automatic `Mcp-Session-Id` header tracking across `initialize`, `notifications/initialized`,
//!   `tools/list`, `tools/call`, and optional `DELETE` session termination.
//! - Bounded response size (default 4 MiB) and per-request timeout + cooperative cancellation.
//! - Optional bearer/header authentication secret passed strictly in [`Zeroizing<String>`]
//!   (retrieved exclusively from the OS Keychain; never logged or serialized).

use crate::mcp::protocol::{
    JsonRpcResponse, MAX_MCP_MESSAGE_BYTES, MAX_TOOLS_LIST_PAGES, McpError, McpInitializeResult,
    McpServerConfig, McpToolCallResult, McpToolDescriptor, McpTransportKind,
    build_initialize_request, build_initialized_notification, build_tools_call_request,
    build_tools_list_request, extract_matching_jsonrpc_from_value, parse_initialize_result,
    parse_tools_call_result, parse_tools_list_result,
};
use crate::providers::{ensure_rustls_ring_provider, is_loopback_host, validate_base_url};
use crate::streaming::StreamCancelToken;
use reqwest::{Client, Url};
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Header name defined by the MCP Streamable HTTP specification for session correlation.
pub const MCP_SESSION_ID_HEADER: &str = "Mcp-Session-Id";

/// Pure-Rust Streamable HTTP MCP client.
pub struct McpHttpClient {
    client: Client,
    url: String,
    auth_header_name: String,
    auth_header_value: Option<Zeroizing<String>>,
    session_id: Option<String>,
    timeout: Duration,
    max_message_bytes: usize,
    next_id: u64,
    server_info: Option<McpInitializeResult>,
}

impl std::fmt::Debug for McpHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpHttpClient")
            .field("url", &self.url)
            .field("auth_header_name", &self.auth_header_name)
            .field(
                "auth_header_value",
                &self.auth_header_value.as_ref().map(|_| "[REDACTED]"),
            )
            .field("session_id", &self.session_id)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl McpHttpClient {
    /// Connects to a Streamable HTTP MCP endpoint, negotiates `initialize` (capturing any
    /// `Mcp-Session-Id` header), and sends `notifications/initialized`.
    pub async fn connect(
        config: &McpServerConfig,
        allow_insecure_http: bool,
        auth_secret: Option<Zeroizing<String>>,
        cancel: &StreamCancelToken,
    ) -> Result<Self, McpError> {
        Self::connect_with_limits(
            config,
            allow_insecure_http,
            auth_secret,
            Duration::from_secs(config.timeout_secs.clamp(5, 180)),
            MAX_MCP_MESSAGE_BYTES,
            cancel,
        )
        .await
    }

    /// Full-control constructor accepting explicit timeout and byte bounds (ideal for tests).
    pub async fn connect_with_limits(
        config: &McpServerConfig,
        allow_insecure_http: bool,
        auth_secret: Option<Zeroizing<String>>,
        timeout: Duration,
        max_message_bytes: usize,
        cancel: &StreamCancelToken,
    ) -> Result<Self, McpError> {
        if config.transport != McpTransportKind::StreamableHttp {
            return Err(McpError::InvalidConfig(
                "expected streamable_http MCP transport".to_string(),
            ));
        }
        let url = validate_base_url(&config.url, allow_insecure_http)
            .map_err(|e| McpError::InvalidConfig(e.to_string()))?;

        let is_loopback = Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(is_loopback_host))
            .unwrap_or(false);

        ensure_rustls_ring_provider();
        let mut builder = Client::builder()
            .user_agent(format!("Pawsh-MCP/{}", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15).min(timeout));
        if is_loopback {
            builder = builder.no_proxy();
        }
        let client = builder
            .build()
            .map_err(|e| McpError::Transport(format!("failed to build HTTP client: {e}")))?;

        let auth_header_name = if config.auth_header_name.trim().is_empty() {
            "Authorization".to_string()
        } else {
            config.auth_header_name.trim().to_string()
        };
        let auth_header_value = auth_secret.and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else if config.auth_use_bearer_prefix
                && auth_header_name.eq_ignore_ascii_case("authorization")
                && !trimmed.to_ascii_lowercase().starts_with("bearer ")
            {
                Some(Zeroizing::new(format!("Bearer {trimmed}")))
            } else {
                Some(Zeroizing::new(trimmed.to_string()))
            }
        });

        let mut http_client = Self {
            client,
            url,
            auth_header_name,
            auth_header_value,
            session_id: None,
            timeout,
            max_message_bytes: max_message_bytes.max(256),
            next_id: 1,
            server_info: None,
        };
        http_client.initialize(cancel).await?;
        Ok(http_client)
    }

    #[inline]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    #[inline]
    pub fn initialize_result(&self) -> Option<&McpInitializeResult> {
        self.server_info.as_ref()
    }

    async fn initialize(&mut self, cancel: &StreamCancelToken) -> Result<(), McpError> {
        let id = self.allocate_id();
        let req = build_initialize_request(id);
        let resp = self.post_request(&req, id, cancel).await?;
        let val = resp.into_result()?;
        self.server_info = Some(parse_initialize_result(&val));

        let notif = build_initialized_notification();
        // Best-effort notification: accept 200/202/204 cleanly.
        self.post_notification(&notif, cancel).await?;
        Ok(())
    }

    /// Lists all tools advertised by the Streamable HTTP MCP server.
    pub async fn list_tools(
        &mut self,
        cancel: &StreamCancelToken,
    ) -> Result<Vec<McpToolDescriptor>, McpError> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOLS_LIST_PAGES {
            let id = self.allocate_id();
            let req = build_tools_list_request(id, cursor.as_deref());
            let resp = self.post_request(&req, id, cancel).await?;
            let val = resp.into_result()?;
            let (page_tools, next) = parse_tools_list_result(&val)?;
            all_tools.extend(page_tools);
            match next {
                Some(next_cur) if !next_cur.is_empty() => cursor = Some(next_cur),
                _ => break,
            }
        }
        Ok(all_tools)
    }

    /// Calls a tool on the Streamable HTTP MCP server (callers MUST enforce user approval first).
    pub async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: &StreamCancelToken,
    ) -> Result<McpToolCallResult, McpError> {
        let id = self.allocate_id();
        let req = build_tools_call_request(id, name, arguments);
        let resp = self.post_request(&req, id, cancel).await?;
        let val = resp.into_result()?;
        Ok(parse_tools_call_result(&val))
    }

    /// Terminates the Streamable HTTP session cleanly if a `Mcp-Session-Id` was negotiated.
    pub async fn shutdown(&mut self) {
        let Some(sid) = self.session_id.take() else {
            return;
        };
        let mut req = self
            .client
            .delete(&self.url)
            .header(MCP_SESSION_ID_HEADER, sid);
        if let Some(auth_val) = &self.auth_header_value {
            req = req.header(self.auth_header_name.as_str(), auth_val.as_str());
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), req.send()).await;
    }

    fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn attach_headers(&self, mut builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        builder = builder
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        if let Some(sid) = &self.session_id {
            builder = builder.header(MCP_SESSION_ID_HEADER, sid.as_str());
        }
        if let Some(auth_val) = &self.auth_header_value {
            builder = builder.header(self.auth_header_name.as_str(), auth_val.as_str());
        }
        builder
    }

    async fn post_notification<T: Serialize + Sync>(
        &mut self,
        payload: &T,
        cancel: &StreamCancelToken,
    ) -> Result<(), McpError> {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        let req = self
            .attach_headers(self.client.post(&self.url))
            .json(payload);
        let timeout = self.timeout;
        let resp = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            res = tokio::time::timeout(timeout, req.send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => return Err(McpError::Transport(format!("HTTP notification failed: {e}"))),
                    Err(_) => return Err(McpError::Timeout("timed out sending MCP initialized notification".to_string())),
                }
            }
        };
        self.capture_session_id(&resp);
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(McpError::Auth(format!(
                "MCP server rejected credentials (HTTP {status})"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(McpError::Transport(format!(
                "MCP initialized notification returned HTTP {status}"
            )));
        }
        Ok(())
    }

    async fn post_request<T: Serialize + Sync>(
        &mut self,
        payload: &T,
        expected_id: u64,
        cancel: &StreamCancelToken,
    ) -> Result<JsonRpcResponse, McpError> {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        let deadline = Instant::now() + self.timeout;
        let req = self
            .attach_headers(self.client.post(&self.url))
            .json(payload);

        let resp = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            res = tokio::time::timeout(self.timeout, req.send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => return Err(McpError::Transport(format!("MCP HTTP request failed: {e}"))),
                    Err(_) => return Err(McpError::Timeout(format!(
                        "MCP HTTP server did not respond within {}s",
                        self.timeout.as_secs()
                    ))),
                }
            }
        };

        self.capture_session_id(&resp);
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();

        if status == 401 || status == 403 {
            return Err(McpError::Auth(format!(
                "MCP server authentication failed (HTTP {status})"
            )));
        }
        if (300..400).contains(&status) {
            return Err(McpError::Transport(format!(
                "MCP server returned HTTP redirect ({status}); redirects are disabled to prevent HTTPS downgrade or credential leakage"
            )));
        }
        if !(200..300).contains(&status) {
            let body = read_bounded_http_body(resp, cancel, deadline, self.max_message_bytes)
                .await
                .unwrap_or_default();
            let preview: String = body.chars().take(240).collect();
            return Err(McpError::Transport(format!(
                "MCP HTTP error ({status}): {preview}"
            )));
        }

        if content_type.contains("text/event-stream") {
            read_streaming_sse_jsonrpc_response(
                resp,
                expected_id,
                cancel,
                deadline,
                self.max_message_bytes,
            )
            .await
        } else {
            let body =
                read_bounded_http_body(resp, cancel, deadline, self.max_message_bytes).await?;
            let val: Value = serde_json::from_str(body.trim()).map_err(|e| {
                McpError::Protocol(format!("malformed JSON-RPC HTTP response: {e}"))
            })?;
            extract_matching_jsonrpc_from_value(val, expected_id)?.ok_or_else(|| {
                McpError::Protocol(format!(
                    "MCP HTTP response did not match request id {expected_id}"
                ))
            })
        }
    }

    fn capture_session_id(&mut self, resp: &reqwest::Response) {
        if let Some(val) = resp
            .headers()
            .get(MCP_SESSION_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        {
            self.session_id = Some(val.to_string());
        }
    }
}

async fn read_bounded_http_body(
    mut resp: reqwest::Response,
    cancel: &StreamCancelToken,
    deadline: Instant,
    max_bytes: usize,
) -> Result<String, McpError> {
    let mut buf = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| McpError::Timeout("MCP HTTP response body timed out".to_string()))?;

        let chunk_opt = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            res = tokio::time::timeout(remaining, resp.chunk()) => {
                match res {
                    Ok(Ok(opt)) => opt,
                    Ok(Err(e)) => return Err(McpError::Transport(format!("read HTTP body failed: {e}"))),
                    Err(_) => return Err(McpError::Timeout("MCP HTTP response body timed out".to_string())),
                }
            }
        };
        let Some(chunk) = chunk_opt else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(McpError::MessageTooLarge(
                buf.len().saturating_add(chunk.len()),
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf)
        .map_err(|e| McpError::Protocol(format!("invalid UTF-8 in MCP HTTP body: {e}")))
}

/// Incrementally parses a Streamable HTTP `text/event-stream` response, returning immediately as
/// soon as a matching JSON-RPC response for `expected_id` arrives without waiting for EOF on
/// keep-open SSE connections.
async fn read_streaming_sse_jsonrpc_response(
    mut resp: reqwest::Response,
    expected_id: u64,
    cancel: &StreamCancelToken,
    deadline: Instant,
    max_bytes: usize,
) -> Result<JsonRpcResponse, McpError> {
    let mut raw_buf = Vec::<u8>::new();
    let mut parsed_offset = 0usize;
    let mut total_bytes = 0usize;
    let mut current_data = Vec::<String>::new();

    loop {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| {
                McpError::Timeout("MCP HTTP SSE stream timed out waiting for response".to_string())
            })?;

        let chunk_opt = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(McpError::Cancelled),
            res = tokio::time::timeout(remaining, resp.chunk()) => {
                match res {
                    Ok(Ok(opt)) => opt,
                    Ok(Err(e)) => return Err(McpError::Transport(format!("read HTTP SSE chunk failed: {e}"))),
                    Err(_) => return Err(McpError::Timeout("MCP HTTP SSE stream timed out waiting for response".to_string())),
                }
            }
        };

        if let Some(chunk) = chunk_opt {
            total_bytes = total_bytes.saturating_add(chunk.len());
            if total_bytes > max_bytes {
                return Err(McpError::MessageTooLarge(total_bytes));
            }
            raw_buf.extend_from_slice(&chunk);

            // Process every complete `\n`-terminated line received so far.
            while let Some(rel_nl) = raw_buf[parsed_offset..].iter().position(|&b| b == b'\n') {
                let line_end = parsed_offset + rel_nl;
                let line_bytes = &raw_buf[parsed_offset..line_end];
                parsed_offset = line_end + 1;
                let line = std::str::from_utf8(line_bytes)
                    .map_err(|e| McpError::Protocol(format!("invalid UTF-8 in SSE line: {e}")))?
                    .trim_end_matches('\r');

                if line.is_empty() {
                    if let Some(found) = flush_sse_event_data(&mut current_data, expected_id)? {
                        return Ok(found);
                    }
                } else if !line.starts_with(':')
                    && let Some(rest) = line.strip_prefix("data:")
                {
                    current_data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
                }
            }
            if parsed_offset > 0 {
                raw_buf.drain(..parsed_offset);
                parsed_offset = 0;
            }
        } else {
            // Stream closed (EOF): process any trailing non-newline-terminated line/event.
            if parsed_offset < raw_buf.len() {
                let tail = std::str::from_utf8(&raw_buf[parsed_offset..])
                    .map_err(|e| McpError::Protocol(format!("invalid UTF-8 in SSE tail: {e}")))?
                    .trim_end_matches('\r');
                if !tail.is_empty()
                    && !tail.starts_with(':')
                    && let Some(rest) = tail.strip_prefix("data:")
                {
                    current_data.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
                }
            }
            if let Some(found) = flush_sse_event_data(&mut current_data, expected_id)? {
                return Ok(found);
            }
            return Err(McpError::Protocol(format!(
                "SSE stream ended without a JSON-RPC response for id {expected_id}"
            )));
        }
    }
}

fn flush_sse_event_data(
    current_data: &mut Vec<String>,
    expected_id: u64,
) -> Result<Option<JsonRpcResponse>, McpError> {
    if current_data.is_empty() {
        return Ok(None);
    }
    let payload = current_data.join("\n");
    current_data.clear();
    let trimmed = payload.trim();
    if trimmed.is_empty() || trimmed == "[DONE]" {
        return Ok(None);
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return extract_matching_jsonrpc_from_value(val, expected_id);
    }
    Ok(None)
}
