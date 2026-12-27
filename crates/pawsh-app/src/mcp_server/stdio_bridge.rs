//! Headless stdio JSON-RPC 2.0 MCP server bridge (`pawsh mcp`) forwarding `list_sessions`,
//! `read_scrollback`, and `send_text` over Pawsh's authenticated local IPC transport.

use crate::ipc::{
    IpcClient, IpcError, IpcRequest, IpcResponse, IpcResponseData, McpServerToolRequest,
};
use crate::mcp_server::{
    DEFAULT_MCP_SCROLLBACK_LINES, MAX_MCP_SCROLLBACK_LINES, MAX_MCP_SEND_TEXT_BYTES,
};
use serde_json::{Value, json};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

/// MCP protocol version advertised by `pawsh mcp`.
pub const MCP_SERVER_PROTOCOL_VERSION: &str = "2025-03-26";
/// Maximum JSON-RPC stdio input line size accepted from external MCP clients (4 MiB).
pub const MAX_MCP_STDIO_LINE_BYTES: usize = 4 * 1024 * 1024;
/// IPC timeout allowing sufficient headroom for the user's in-app approval modal countdown.
const MCP_IPC_CALL_TIMEOUT: Duration = Duration::from_secs(330);

/// Future returned by [`McpIpcDispatcher::call_tool`].
pub type McpIpcFuture = Pin<Box<dyn Future<Output = IpcResponse> + Send>>;

/// Object-safe bridge decoupling the JSON-RPC stdio server from concrete IPC discovery
/// (enables headless unit tests with live or mock IPC dispatchers).
pub trait McpIpcDispatcher: Send + Sync + 'static {
    fn call_tool(&self, tool: McpServerToolRequest) -> McpIpcFuture;
}

/// Production [`McpIpcDispatcher`] discovering the running Pawsh instance's local IPC endpoint.
pub struct IpcClientMcpDispatcher {
    config_root: PathBuf,
    explicit_client: Option<IpcClient>,
}

impl IpcClientMcpDispatcher {
    pub fn for_config_dir(config_root: impl Into<PathBuf>) -> Self {
        Self {
            config_root: config_root.into(),
            explicit_client: None,
        }
    }

    pub fn with_client(client: IpcClient) -> Self {
        Self {
            config_root: PathBuf::new(),
            explicit_client: Some(client),
        }
    }
}

impl McpIpcDispatcher for IpcClientMcpDispatcher {
    fn call_tool(&self, tool: McpServerToolRequest) -> McpIpcFuture {
        let client_res = match &self.explicit_client {
            Some(c) => Ok(c.clone()),
            None => IpcClient::discover_for_config_dir(&self.config_root),
        };
        Box::pin(async move {
            let client = match client_res {
                Ok(c) => c.with_timeout(MCP_IPC_CALL_TIMEOUT),
                Err(err) => {
                    return IpcResponse::err(IpcError::unavailable(format!(
                        "unable to connect to running Pawsh instance: {err}"
                    )));
                }
            };
            client.allow_server_foreground();
            match client.send_raw(IpcRequest::McpToolCall { tool }).await {
                Ok(resp) => resp,
                Err(err) => IpcResponse::err(IpcError::unavailable(err.to_string())),
            }
        })
    }
}

/// Runs the headless `pawsh mcp` stdio JSON-RPC 2.0 server synchronously on a single-threaded
/// Tokio runtime (zero GPUI or plugin initialization).
pub fn run_mcp_stdio_server_blocking(config_root: &Path) -> Result<(), String> {
    use std::io::{BufRead as _, Write as _};

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to initialize async runtime: {e}"))?;

    let dispatcher: Arc<dyn McpIpcDispatcher> =
        Arc::new(IpcClientMcpDispatcher::for_config_dir(config_root));
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    loop {
        let mut buf = Vec::new();
        let mut total = 0usize;
        let mut oversized = false;
        loop {
            let chunk = reader
                .fill_buf()
                .map_err(|e| format!("failed reading MCP stdin: {e}"))?;
            if chunk.is_empty() {
                if total == 0 {
                    return Ok(());
                }
                break;
            }
            if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                if total + take <= MAX_MCP_STDIO_LINE_BYTES {
                    buf.extend_from_slice(&chunk[..take]);
                } else {
                    oversized = true;
                }
                reader.consume(take);
                break;
            }
            let len = chunk.len();
            if total + len <= MAX_MCP_STDIO_LINE_BYTES {
                buf.extend_from_slice(chunk);
            } else {
                oversized = true;
            }
            total += len;
            reader.consume(len);
        }

        if oversized {
            let err_resp = jsonrpc_error_response(
                &Value::Null,
                -32600,
                &format!(
                    "MCP stdio JSON-RPC message exceeds maximum {MAX_MCP_STDIO_LINE_BYTES} bytes"
                ),
            );
            let serialized = serde_json::to_string(&err_resp)
                .map_err(|e| format!("failed serializing JSON-RPC response: {e}"))?;
            writer
                .write_all(serialized.as_bytes())
                .and_then(|()| writer.write_all(b"\n"))
                .and_then(|()| writer.flush())
                .map_err(|e| format!("failed writing MCP stdout: {e}"))?;
            continue;
        }

        let Ok(line) = String::from_utf8(buf) else {
            let err_resp =
                jsonrpc_error_response(&Value::Null, -32700, "invalid UTF-8 on MCP stdin");
            let serialized = serde_json::to_string(&err_resp)
                .map_err(|e| format!("failed serializing JSON-RPC response: {e}"))?;
            writer
                .write_all(serialized.as_bytes())
                .and_then(|()| writer.write_all(b"\n"))
                .and_then(|()| writer.flush())
                .map_err(|e| format!("failed writing MCP stdout: {e}"))?;
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let err_resp = jsonrpc_error_response(
                    &Value::Null,
                    -32700,
                    &format!("invalid JSON-RPC payload: {err}"),
                );
                let serialized = serde_json::to_string(&err_resp)
                    .map_err(|e| format!("failed serializing JSON-RPC response: {e}"))?;
                writer
                    .write_all(serialized.as_bytes())
                    .and_then(|()| writer.write_all(b"\n"))
                    .and_then(|()| writer.flush())
                    .map_err(|e| format!("failed writing MCP stdout: {e}"))?;
                continue;
            }
        };
        if let Some(resp) = rt.block_on(handle_mcp_jsonrpc_message(&msg, &dispatcher)) {
            let serialized = serde_json::to_string(&resp)
                .map_err(|e| format!("failed serializing JSON-RPC response: {e}"))?;
            writer
                .write_all(serialized.as_bytes())
                .and_then(|()| writer.write_all(b"\n"))
                .and_then(|()| writer.flush())
                .map_err(|e| format!("failed writing MCP stdout: {e}"))?;
        }
    }
}

/// Runs the newline-delimited JSON-RPC 2.0 MCP server loop over arbitrary async `reader`/`writer`
/// streams until EOF.
pub async fn serve_mcp_stdio_loop<R, W>(
    mut reader: R,
    mut writer: W,
    dispatcher: Arc<dyn McpIpcDispatcher>,
) -> Result<(), String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    loop {
        let line_opt = match read_bounded_stdio_line(&mut reader, MAX_MCP_STDIO_LINE_BYTES).await {
            Ok(opt) => opt,
            Err(err) => {
                let err_resp = jsonrpc_error_response(&Value::Null, -32600, &err);
                write_json_line(&mut writer, &err_resp).await?;
                continue;
            }
        };
        let Some(line) = line_opt else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp =
                    jsonrpc_error_response(&Value::Null, -32700, &format!("parse error: {err}"));
                write_json_line(&mut writer, &resp).await?;
                continue;
            }
        };

        if let Some(response) = handle_mcp_jsonrpc_message(&msg, &dispatcher).await {
            write_json_line(&mut writer, &response).await?;
        }
    }
    Ok(())
}

async fn handle_mcp_jsonrpc_message(
    msg: &Value,
    dispatcher: &Arc<dyn McpIpcDispatcher>,
) -> Option<Value> {
    let method = msg.get("method").and_then(Value::as_str)?;
    let id = msg.get("id").cloned();

    // JSON-RPC notifications carry no `id` and expect no reply.
    let req_id = id?;
    if req_id.is_null() && method.starts_with("notifications/") {
        return None;
    }

    let response = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": MCP_SERVER_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "pawsh",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": advertised_pawsh_tools()
            }
        }),
        "tools/call" => handle_tools_call(&req_id, msg.get("params"), dispatcher).await,
        other => jsonrpc_error_response(&req_id, -32601, &format!("method not found: {other}")),
    };
    Some(response)
}

async fn handle_tools_call(
    req_id: &Value,
    params: Option<&Value>,
    dispatcher: &Arc<dyn McpIpcDispatcher>,
) -> Value {
    let Some(params) = params else {
        return jsonrpc_error_response(req_id, -32602, "missing params for tools/call");
    };
    let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
        return jsonrpc_error_response(req_id, -32602, "missing tool 'name' in tools/call");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let tool_req = match parse_tool_request(tool_name, &args) {
        Ok(req) => req,
        Err(err) => return jsonrpc_error_response(req_id, -32602, &err),
    };

    match dispatcher.call_tool(tool_req).await {
        IpcResponse::Ok {
            data:
                IpcResponseData::McpToolResult {
                    payload,
                    redacted_count,
                },
        } => {
            let text = if redacted_count > 0 {
                let mut wrapped = payload;
                if let Some(obj) = wrapped.as_object_mut() {
                    obj.insert("redacted_secrets_count".to_string(), json!(redacted_count));
                }
                serde_json::to_string_pretty(&wrapped).unwrap_or_else(|_| "{}".to_string())
            } else {
                serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
            };
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }
            })
        }
        IpcResponse::Ok { data: other } => {
            let text = serde_json::to_string_pretty(&other).unwrap_or_else(|_| "{}".to_string());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }
            })
        }
        IpcResponse::Err { error } => {
            let err_text = format!("[{:?}] {}", error.code, error.message);
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{ "type": "text", "text": err_text }],
                    "isError": true
                }
            })
        }
    }
}

/// Strictly validates and converts an MCP `tools/call` invocation into [`McpServerToolRequest`].
pub fn parse_tool_request(tool_name: &str, args: &Value) -> Result<McpServerToolRequest, String> {
    match tool_name {
        "list_sessions" => Ok(McpServerToolRequest::ListSessions),
        "read_scrollback" => {
            let session_id = args
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let raw_lines = args
                .get("lines")
                .and_then(Value::as_u64)
                .map_or(DEFAULT_MCP_SCROLLBACK_LINES, |n| {
                    usize::try_from(n).unwrap_or(MAX_MCP_SCROLLBACK_LINES)
                });
            let lines = Some(raw_lines.clamp(1, MAX_MCP_SCROLLBACK_LINES));
            Ok(McpServerToolRequest::ReadScrollback { session_id, lines })
        }
        "send_text" => {
            let session_id = args
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let Some(text) = args.get("text").and_then(Value::as_str) else {
                return Err("send_text requires a string 'text' argument".to_string());
            };
            if text.is_empty() {
                return Err("send_text 'text' must not be empty".to_string());
            }
            if text.len() > MAX_MCP_SEND_TEXT_BYTES {
                return Err(format!(
                    "send_text 'text' exceeds maximum size ({MAX_MCP_SEND_TEXT_BYTES} bytes)"
                ));
            }
            let append_newline = args
                .get("append_newline")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(McpServerToolRequest::SendText {
                session_id,
                text: text.to_string(),
                append_newline,
            })
        }
        unknown => Err(format!("unknown Pawsh MCP tool '{unknown}'")),
    }
}

/// Returns the JSON schema definitions for the 3 approval-gated Pawsh MCP tools.
pub fn advertised_pawsh_tools() -> Value {
    json!([
        {
            "name": "list_sessions",
            "description": "List open Pawsh terminal session metadata (session ID, title, CWD, environment tag). Requires explicit in-app user approval.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "read_scrollback",
            "description": "Read bounded recent scrollback lines from a Pawsh terminal session with mandatory secret redaction. Requires explicit in-app user approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string",
                        "description": "Target session ID or unique prefix (defaults to active focused session)"
                    },
                    "lines": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "default": 100,
                        "description": "Maximum number of recent lines to return (1..=500)"
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "send_text",
            "description": "Insert or send bounded text to a Pawsh terminal session (shows exact text & target session for explicit in-app user approval before writing; never executes silently).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string",
                        "description": "Target session ID or unique prefix (defaults to active focused session)"
                    },
                    "text": {
                        "type": "string",
                        "description": "Exact text to insert into the target terminal session (max 16 KiB)"
                    },
                    "append_newline": {
                        "type": "boolean",
                        "default": false,
                        "description": "Whether to append Enter (CR) after the text (defaults to false)"
                    }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        }
    ])
}

fn jsonrpc_error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

async fn write_json_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &Value,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|e| format!("failed to serialize JSON-RPC response: {e}"))?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| format!("failed writing MCP stdout: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("failed flushing MCP stdout: {e}"))?;
    Ok(())
}

async fn read_bounded_stdio_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, String> {
    let mut buf = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|e| format!("failed reading MCP stdin: {e}"))?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            let s = String::from_utf8(buf)
                .map_err(|e| format!("invalid UTF-8 in MCP JSON-RPC line: {e}"))?;
            return Ok(Some(s));
        }
        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let take = nl_pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(format!("JSON-RPC line exceeds {max_bytes} byte limit"));
            }
            buf.extend_from_slice(&available[..nl_pos]);
            reader.consume(take);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let s = String::from_utf8(buf)
                .map_err(|e| format!("invalid UTF-8 in MCP JSON-RPC line: {e}"))?;
            return Ok(Some(s));
        }
        let avail_len = available.len();
        if buf.len().saturating_add(avail_len) > max_bytes {
            reader.consume(avail_len);
            return Err(format!("JSON-RPC line exceeds {max_bytes} byte limit"));
        }
        buf.extend_from_slice(available);
        reader.consume(avail_len);
    }
}
