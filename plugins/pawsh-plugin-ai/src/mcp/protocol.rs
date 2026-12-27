//! Pure-Rust JSON-RPC 2.0 Model Context Protocol (MCP) wire types, config schema, and parsers.
//!
//! Security invariants:
//! - [`McpServerConfig`] NEVER stores bearer tokens or auth secrets; optional HTTP auth secrets
//!   live exclusively inside the OS Credential Store via [`crate::credentials::AiCredentialVault`].
//! - [`McpToolPolicy`] intentionally has ONLY [`McpToolPolicy::Ask`] (explicit user approval
//!   required before every call) and [`McpToolPolicy::Deny`] (blocked unconditionally) — zero
//!   auto-execution path exists.
//! - Inbound JSON-RPC messages and SSE payloads are strictly capped at [`MAX_MCP_MESSAGE_BYTES`]
//!   (4 MiB).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use thiserror::Error;
use uuid::Uuid;

/// Preferred MCP protocol revision negotiated during `initialize`.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Maximum single JSON-RPC / SSE message size accepted from an MCP server (4 MiB).
pub const MAX_MCP_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// Default per-request MCP timeout in seconds.
pub const DEFAULT_MCP_TIMEOUT_SECS: u64 = 30;
/// Minimum configurable MCP per-request timeout in seconds.
pub const MIN_MCP_TIMEOUT_SECS: u64 = 5;
/// Maximum configurable MCP per-request timeout in seconds.
pub const MAX_MCP_TIMEOUT_SECS: u64 = 180;
/// Maximum number of configured MCP servers in [`crate::config::AiConfig`].
pub const MAX_MCP_SERVERS: usize = 32;
/// Maximum UTF-8 characters kept from an MCP tool call result before passing to the LLM.
pub const MAX_MCP_TOOL_OUTPUT_CHARS: usize = 32 * 1024;
/// Maximum pagination pages followed during `tools/list`.
pub const MAX_TOOLS_LIST_PAGES: usize = 16;

const fn default_true() -> bool {
    true
}

const fn default_mcp_timeout_secs() -> u64 {
    DEFAULT_MCP_TIMEOUT_SECS
}

fn default_auth_header_name() -> String {
    "Authorization".to_string()
}

/// Supported MCP client transport mechanisms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransportKind {
    #[default]
    Stdio,
    StreamableHttp,
}

impl McpTransportKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::StreamableHttp => "streamable_http",
        }
    }
}

/// Per-tool execution policy for an MCP server.
///
/// Structurally enforces the never-auto-execute invariant: tools are either explicitly approved
/// per step (`Ask`, the default) or blocked completely (`Deny`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpToolPolicy {
    #[default]
    Ask,
    Deny,
}

impl McpToolPolicy {
    #[inline]
    pub const fn is_denied(self) -> bool {
        matches!(self, Self::Deny)
    }
}

/// Non-secret configuration for a single MCP server persisted in `config.toml`.
///
/// Optional Streamable HTTP authentication secrets are NEVER stored in this struct; they are
/// keyed by [`Self::id`] in the native OS Credential Store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub transport: McpTransportKind,
    /// Stdio executable path or command name.
    pub command: String,
    /// Stdio command-line arguments.
    pub args: Vec<String>,
    /// Non-secret environment variables passed to spawned stdio MCP server processes.
    pub env: BTreeMap<String, String>,
    /// Streamable HTTP JSON-RPC endpoint URL (`https://...` or loopback `http://127.0.0.1:...`).
    pub url: String,
    /// HTTP header carrying the optional OS-keychain auth secret (default `"Authorization"`).
    #[serde(default = "default_auth_header_name")]
    pub auth_header_name: String,
    /// When `true` and [`Self::auth_header_name`] is `"Authorization"`, prefixes `"Bearer "`.
    #[serde(default = "default_true")]
    pub auth_use_bearer_prefix: bool,
    /// Per-request timeout in seconds (`5..=180`, default `30`).
    #[serde(default = "default_mcp_timeout_secs")]
    pub timeout_secs: u64,
    /// Per-tool policy overrides (`Ask` default / `Deny` blocked).
    pub tool_policies: BTreeMap<String, McpToolPolicy>,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            enabled: true,
            transport: McpTransportKind::Stdio,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: String::new(),
            auth_header_name: default_auth_header_name(),
            auth_use_bearer_prefix: true,
            timeout_secs: DEFAULT_MCP_TIMEOUT_SECS,
            tool_policies: BTreeMap::new(),
        }
    }
}

impl McpServerConfig {
    /// Creates a new enabled stdio MCP server configuration.
    pub fn new_stdio(
        name: impl Into<String>,
        command: impl Into<String>,
        args: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            transport: McpTransportKind::Stdio,
            command: command.into(),
            args,
            ..Self::default()
        }
    }

    /// Creates a new enabled Streamable HTTP MCP server configuration.
    pub fn new_http(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            transport: McpTransportKind::StreamableHttp,
            url: url.into(),
            ..Self::default()
        }
    }

    /// Returns the effective [`McpToolPolicy`] for `tool_name` (always defaults to [`McpToolPolicy::Ask`]).
    #[inline]
    pub fn policy_for_tool(&self, tool_name: &str) -> McpToolPolicy {
        self.tool_policies
            .get(tool_name)
            .copied()
            .unwrap_or(McpToolPolicy::Ask)
    }

    /// Sets the per-tool policy (`Ask` removes redundant map entry; `Deny` persists explicitly).
    pub fn set_tool_policy(&mut self, tool_name: &str, policy: McpToolPolicy) {
        let key = tool_name.trim();
        if key.is_empty() {
            return;
        }
        match policy {
            McpToolPolicy::Ask => {
                self.tool_policies.remove(key);
            }
            McpToolPolicy::Deny => {
                self.tool_policies.insert(key.to_string(), policy);
            }
        }
    }

    /// Sanitizes fields, bounds timeouts, strips control characters, and normalizes header name.
    pub fn sanitize(&mut self) {
        let clean_id: String = self
            .id
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .take(64)
            .collect();
        if clean_id.is_empty() {
            self.id = Uuid::new_v4().to_string();
        } else {
            self.id = clean_id;
        }
        self.name = self.name.trim().chars().take(80).collect();
        self.command = self.command.trim().to_string();
        self.args = self
            .args
            .iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .take(64)
            .collect();
        let mut clean_env = BTreeMap::new();
        for (k, v) in &self.env {
            let key = k.trim();
            if !key.is_empty()
                && key.len() <= 128
                && !key.contains('=')
                && !key.chars().any(char::is_control)
                && !v.chars().any(char::is_control)
            {
                clean_env.insert(key.to_string(), v.clone());
                if clean_env.len() >= 32 {
                    break;
                }
            }
        }
        self.env = clean_env;
        self.url = self.url.trim().to_string();
        let clean_header: String = self
            .auth_header_name
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(64)
            .collect();
        self.auth_header_name = if clean_header.is_empty() {
            default_auth_header_name()
        } else {
            clean_header
        };
        self.timeout_secs = self
            .timeout_secs
            .clamp(MIN_MCP_TIMEOUT_SECS, MAX_MCP_TIMEOUT_SECS);
    }

    /// Validates non-secret transport fields before attempting connection.
    pub fn validate(&self, allow_insecure_http: bool) -> Result<(), McpError> {
        if self.name.trim().is_empty() {
            return Err(McpError::InvalidConfig(
                "MCP server name must not be empty".to_string(),
            ));
        }
        match self.transport {
            McpTransportKind::Stdio => {
                if self.command.trim().is_empty() {
                    return Err(McpError::InvalidConfig(
                        "stdio MCP server command must not be empty".to_string(),
                    ));
                }
                if self.command.chars().any(char::is_control) {
                    return Err(McpError::InvalidConfig(
                        "stdio MCP server command contains control characters".to_string(),
                    ));
                }
                Ok(())
            }
            McpTransportKind::StreamableHttp => {
                crate::providers::validate_base_url(&self.url, allow_insecure_http)
                    .map(|_| ())
                    .map_err(|e| McpError::InvalidConfig(e.to_string()))
            }
        }
    }

    /// Short display summary of the server target (command or URL).
    pub fn target_summary(&self) -> String {
        match self.transport {
            McpTransportKind::Stdio => {
                if self.args.is_empty() {
                    self.command.clone()
                } else {
                    format!("{} {}", self.command, self.args.join(" "))
                }
            }
            McpTransportKind::StreamableHttp => self.url.clone(),
        }
    }
}

/// Errors produced by MCP transport, protocol framing, or tool policy enforcement.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum McpError {
    #[error("invalid MCP server configuration: {0}")]
    InvalidConfig(String),
    #[error("MCP server '{0}' is disabled")]
    ServerDisabled(String),
    #[error("MCP tool '{tool}' on server '{server}' is denied by policy")]
    ToolDenied { server: String, tool: String },
    #[error("MCP transport error: {0}")]
    Transport(String),
    #[error("MCP protocol error: {0}")]
    Protocol(String),
    #[error("MCP RPC error ({code}): {message}")]
    Rpc { code: i64, message: String },
    #[error("MCP message exceeds maximum size ({0} bytes > {MAX_MCP_MESSAGE_BYTES})")]
    MessageTooLarge(usize),
    #[error("MCP request timed out: {0}")]
    Timeout(String),
    #[error("MCP authentication error: {0}")]
    Auth(String),
    #[error("MCP request cancelled")]
    Cancelled,
}

/// Outbound JSON-RPC 2.0 request frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Outbound JSON-RPC 2.0 notification frame (no `id`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC 2.0 error object returned inside a response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Inbound JSON-RPC 2.0 response frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// Returns `true` when this response's `id` matches `expected_id`.
    pub fn matches_id(&self, expected_id: u64) -> bool {
        match &self.id {
            Some(Value::Number(n)) => n.as_u64() == Some(expected_id),
            Some(Value::String(s)) => s.parse::<u64>().ok() == Some(expected_id),
            _ => false,
        }
    }

    /// Extracts the `result` value or converts `error` into [`McpError::Rpc`].
    pub fn into_result(self) -> Result<Value, McpError> {
        if let Some(err) = self.error {
            return Err(McpError::Rpc {
                code: err.code,
                message: err.message,
            });
        }
        self.result.ok_or_else(|| {
            McpError::Protocol("JSON-RPC response contained neither result nor error".to_string())
        })
    }
}

/// Server identity metadata returned by MCP `initialize`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerInfo {
    pub name: String,
    #[serde(default)]
    pub version: String,
}

/// Result of an MCP `initialize` handshake.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpInitializeResult {
    pub protocol_version: String,
    pub server_info: Option<McpServerInfo>,
}

/// Metadata for a single tool discovered via MCP `tools/list`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolDescriptor {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_empty_object")]
    pub input_schema: Value,
}

fn default_empty_object() -> Value {
    json!({ "type": "object", "properties": {} })
}

/// Normalized result returned by MCP `tools/call`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolCallResult {
    pub content_text: String,
    pub is_error: bool,
}

/// Builds the JSON-RPC 2.0 `initialize` request.
pub fn build_initialize_request(id: u64) -> JsonRpcRequest {
    JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id,
        method: "initialize".to_string(),
        params: Some(json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": "pawsh-ai",
                "version": env!("CARGO_PKG_VERSION"),
            }
        })),
    }
}

/// Builds the JSON-RPC 2.0 `notifications/initialized` notification.
pub fn build_initialized_notification() -> JsonRpcNotification {
    JsonRpcNotification {
        jsonrpc: "2.0".to_string(),
        method: "notifications/initialized".to_string(),
        params: Some(json!({})),
    }
}

/// Builds the JSON-RPC 2.0 `tools/list` request with optional pagination cursor.
pub fn build_tools_list_request(id: u64, cursor: Option<&str>) -> JsonRpcRequest {
    let params = match cursor {
        Some(c) if !c.is_empty() => Some(json!({ "cursor": c })),
        _ => Some(json!({})),
    };
    JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id,
        method: "tools/list".to_string(),
        params,
    }
}

/// Builds the JSON-RPC 2.0 `tools/call` request.
pub fn build_tools_call_request(id: u64, name: &str, arguments: Value) -> JsonRpcRequest {
    let args = if arguments.is_object() {
        arguments
    } else {
        json!({})
    };
    JsonRpcRequest {
        jsonrpc: "2.0".to_string(),
        id,
        method: "tools/call".to_string(),
        params: Some(json!({
            "name": name,
            "arguments": args,
        })),
    }
}

/// Parses the `result` object from an MCP `initialize` response.
pub fn parse_initialize_result(result: &Value) -> McpInitializeResult {
    let protocol_version = result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(MCP_PROTOCOL_VERSION)
        .to_string();
    let server_info = result.get("serverInfo").and_then(|info| {
        let name = info.get("name").and_then(Value::as_str)?.trim().to_string();
        let version = info
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        Some(McpServerInfo { name, version })
    });
    McpInitializeResult {
        protocol_version,
        server_info,
    }
}

/// Parses the `result` object from an MCP `tools/list` response into `(tools, next_cursor)`.
pub fn parse_tools_list_result(
    result: &Value,
) -> Result<(Vec<McpToolDescriptor>, Option<String>), McpError> {
    let arr = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            McpError::Protocol("tools/list response missing 'tools' array".to_string())
        })?;

    let mut tools = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(512)
            .collect();
        let input_schema = item
            .get("inputSchema")
            .or_else(|| item.get("input_schema"))
            .cloned()
            .unwrap_or_else(default_empty_object);
        tools.push(McpToolDescriptor {
            name: name.to_string(),
            description,
            input_schema,
        });
    }

    let next_cursor = result
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Ok((tools, next_cursor))
}

/// Parses the `result` object from an MCP `tools/call` response into bounded text + error flag.
pub fn parse_tools_call_result(result: &Value) -> McpToolCallResult {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut parts: Vec<String> = Vec::new();
    if let Some(blocks) = result.get("content").and_then(Value::as_array) {
        for block in blocks {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                parts.push(text.to_string());
            } else if let Some(uri) = block.pointer("/resource/uri").and_then(Value::as_str) {
                let res_text = block
                    .pointer("/resource/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                parts.push(format!("[resource: {uri}]\n{res_text}"));
            } else if let Some(kind) = block.get("type").and_then(Value::as_str) {
                parts.push(format!("[{kind} content omitted]"));
            }
        }
    } else if let Some(text) = result.as_str() {
        parts.push(text.to_string());
    } else if let Some(structured) = result.get("structuredContent")
        && let Ok(s) = serde_json::to_string_pretty(structured)
    {
        parts.push(s);
    }

    let joined = parts.join("\n");
    let content_text = truncate_chars(&joined, MAX_MCP_TOOL_OUTPUT_CHARS);
    McpToolCallResult {
        content_text,
        is_error,
    }
}

/// Extracts the matching [`JsonRpcResponse`] from a Streamable HTTP `text/event-stream` payload.
pub fn parse_sse_jsonrpc_response(
    sse_body: &str,
    expected_id: u64,
) -> Result<JsonRpcResponse, McpError> {
    let mut current_data = Vec::<&str>::new();

    for raw_line in sse_body.lines().chain(std::iter::once("")) {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            if !current_data.is_empty() {
                let payload = current_data.join("\n");
                current_data.clear();
                let trimmed = payload.trim();
                if trimmed.is_empty() || trimmed == "[DONE]" {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed)
                    && let Some(resp) = extract_matching_jsonrpc_from_value(val, expected_id)?
                {
                    return Ok(resp);
                }
            }
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let stripped = rest.strip_prefix(' ').unwrap_or(rest);
            current_data.push(stripped);
        }
    }

    Err(McpError::Protocol(format!(
        "SSE stream ended without a JSON-RPC response for id {expected_id}"
    )))
}

/// Extracts a matching JSON-RPC response from either a single JSON object or a JSON-RPC batch array.
pub fn extract_matching_jsonrpc_from_value(
    value: Value,
    expected_id: u64,
) -> Result<Option<JsonRpcResponse>, McpError> {
    match value {
        Value::Array(items) => {
            for item in items {
                if let Some(resp) = extract_matching_jsonrpc_from_value(item, expected_id)? {
                    return Ok(Some(resp));
                }
            }
            Ok(None)
        }
        obj @ Value::Object(_) => {
            // Skip server-initiated JSON-RPC notifications (which carry `method` and no `result`/`error`).
            if obj.get("method").is_some()
                && obj.get("result").is_none()
                && obj.get("error").is_none()
            {
                return Ok(None);
            }
            let resp: JsonRpcResponse = serde_json::from_value(obj)
                .map_err(|e| McpError::Protocol(format!("malformed JSON-RPC response: {e}")))?;
            if resp.matches_id(expected_id) {
                Ok(Some(resp))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

/// Parses a whitespace-delimited command argument string honoring single & double quotes.
pub fn split_shell_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;

    for ch in raw.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        match quote {
            Some(q) if ch == q => {
                quote = None;
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            Some(_) | None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Parses comma- or newline-separated `KEY=VALUE` non-secret environment variable assignments.
pub fn parse_env_pairs(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for entry in raw.split([',', '\n']) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            if !key.is_empty() && !key.chars().any(char::is_control) {
                map.insert(key.to_string(), v.trim().to_string());
            }
        }
    }
    map
}

/// Formats `BTreeMap<String, String>` back into compact `KEY=VALUE, ...` editor text.
pub fn format_env_pairs(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(max_chars).collect();
    clipped.push_str("\n...[truncated]");
    clipped
}
