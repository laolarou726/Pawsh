//! Pure-Rust stdio JSON-RPC 2.0 MCP client with bounded line framing, timeouts,
//! cooperative cancellation, and guaranteed child-process cleanup (`kill_on_drop(true)`).

use crate::mcp::protocol::{
    JsonRpcResponse, MAX_MCP_MESSAGE_BYTES, MAX_TOOLS_LIST_PAGES, McpError, McpInitializeResult,
    McpServerConfig, McpToolCallResult, McpToolDescriptor, McpTransportKind,
    build_initialize_request, build_initialized_notification, build_tools_call_request,
    build_tools_list_request, extract_matching_jsonrpc_from_value, parse_initialize_result,
    parse_tools_call_result, parse_tools_list_result,
};
use crate::streaming::StreamCancelToken;
use serde::Serialize;
use serde_json::Value;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

/// Active MCP stdio client managing a spawned child process (or in-memory test pipes).
pub struct McpStdioClient {
    reader: BufReader<Box<dyn AsyncRead + Unpin + Send>>,
    writer: Option<Box<dyn AsyncWrite + Unpin + Send>>,
    child: Option<Child>,
    stderr_drain: Option<JoinHandle<()>>,
    timeout: Duration,
    max_message_bytes: usize,
    next_id: u64,
    server_info: Option<McpInitializeResult>,
}

impl std::fmt::Debug for McpStdioClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpStdioClient")
            .field("timeout", &self.timeout)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("next_id", &self.next_id)
            .field("has_child", &self.child.is_some())
            .finish_non_exhaustive()
    }
}

impl McpStdioClient {
    /// Spawns a configured stdio MCP server process and performs the MCP `initialize` +
    /// `notifications/initialized` handshake.
    pub async fn connect(
        config: &McpServerConfig,
        cancel: &StreamCancelToken,
    ) -> Result<Self, McpError> {
        if config.transport != McpTransportKind::Stdio {
            return Err(McpError::InvalidConfig(
                "expected stdio MCP transport".to_string(),
            ));
        }
        config.validate(true)?;

        let mut cmd = Command::new(config.command.trim());
        cmd.args(&config.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in &config.env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn().map_err(|e| {
            McpError::Transport(format!(
                "failed to spawn MCP server '{}': {e}",
                config.command
            ))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            McpError::Transport("spawned MCP process missing stdin pipe".to_string())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            McpError::Transport("spawned MCP process missing stdout pipe".to_string())
        })?;
        let stderr = child.stderr.take();

        // Drain stderr continuously in a bounded background task so verbose servers never deadlock
        // on a full OS pipe buffer.
        let stderr_drain = stderr.map(|mut err_pipe| {
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt as _;
                let mut buf = [0u8; 4096];
                while let Ok(n) = err_pipe.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                }
            })
        });

        let timeout = Duration::from_secs(config.timeout_secs.clamp(5, 180));
        let mut client = Self {
            reader: BufReader::new(Box::new(stdout)),
            writer: Some(Box::new(stdin)),
            child: Some(child),
            stderr_drain,
            timeout,
            max_message_bytes: MAX_MCP_MESSAGE_BYTES,
            next_id: 1,
            server_info: None,
        };
        if let Err(err) = client.initialize(cancel).await {
            client.shutdown().await;
            return Err(err);
        }
        Ok(client)
    }

    /// Creates a stdio MCP client directly over arbitrary async pipes (ideal for deterministic
    /// unit tests without OS subprocess overhead) and performs the MCP `initialize` handshake.
    pub async fn connect_over_io<R, W>(
        reader: R,
        writer: W,
        timeout: Duration,
        max_message_bytes: usize,
        cancel: &StreamCancelToken,
    ) -> Result<Self, McpError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let mut client = Self {
            reader: BufReader::new(Box::new(reader)),
            writer: Some(Box::new(writer)),
            child: None,
            stderr_drain: None,
            timeout,
            max_message_bytes: max_message_bytes.max(256),
            next_id: 1,
            server_info: None,
        };
        client.initialize(cancel).await?;
        Ok(client)
    }

    /// Returns the child OS PID when backed by a spawned process.
    pub fn child_id(&self) -> Option<u32> {
        self.child.as_ref().and_then(Child::id)
    }

    /// Returns the server initialization metadata negotiated during `connect`.
    pub fn initialize_result(&self) -> Option<&McpInitializeResult> {
        self.server_info.as_ref()
    }

    async fn initialize(&mut self, cancel: &StreamCancelToken) -> Result<(), McpError> {
        let id = self.allocate_id();
        let req = build_initialize_request(id);
        let resp = self.send_request(&req, id, cancel).await?;
        let val = resp.into_result()?;
        self.server_info = Some(parse_initialize_result(&val));

        let notif = build_initialized_notification();
        self.send_json_line(&notif, cancel).await?;
        Ok(())
    }

    /// Lists all tools advertised by the MCP server, following pagination cursors safely.
    pub async fn list_tools(
        &mut self,
        cancel: &StreamCancelToken,
    ) -> Result<Vec<McpToolDescriptor>, McpError> {
        let mut all_tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_TOOLS_LIST_PAGES {
            let id = self.allocate_id();
            let req = build_tools_list_request(id, cursor.as_deref());
            let resp = self.send_request(&req, id, cancel).await?;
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

    /// Invokes an MCP tool with structured JSON arguments (callers MUST enforce user approval first).
    pub async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: &StreamCancelToken,
    ) -> Result<McpToolCallResult, McpError> {
        let id = self.allocate_id();
        let req = build_tools_call_request(id, name, arguments);
        let resp = self.send_request(&req, id, cancel).await?;
        let val = resp.into_result()?;
        Ok(parse_tools_call_result(&val))
    }

    /// Gracefully closes stdin and terminates the spawned MCP server child process cleanly.
    pub async fn shutdown(&mut self) {
        self.writer = None;
        if let Some(mut child) = self.child.take() {
            let waited = tokio::time::timeout(Duration::from_millis(400), child.wait()).await;
            if waited.is_err() {
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
            }
        }
        if let Some(drain) = self.stderr_drain.take() {
            drain.abort();
        }
    }

    /// Non-blocking best-effort termination for synchronous teardown / plugin hot-disable.
    pub fn kill_immediately(&mut self) {
        self.writer = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
        if let Some(drain) = self.stderr_drain.take() {
            drain.abort();
        }
    }

    fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    async fn send_json_line<T: Serialize + Sync>(
        &mut self,
        payload: &T,
        cancel: &StreamCancelToken,
    ) -> Result<(), McpError> {
        if cancel.is_cancelled() {
            return Err(McpError::Cancelled);
        }
        let mut encoded = serde_json::to_vec(payload)
            .map_err(|e| McpError::Protocol(format!("serialize JSON-RPC frame: {e}")))?;
        if encoded.len() > self.max_message_bytes {
            return Err(McpError::MessageTooLarge(encoded.len()));
        }
        encoded.push(b'\n');

        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| McpError::Transport("MCP stdin pipe is closed".to_string()))?;

        let timeout = self.timeout;
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(McpError::Cancelled),
            res = tokio::time::timeout(timeout, async {
                writer.write_all(&encoded).await?;
                writer.flush().await
            }) => {
                match res {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(McpError::Transport(format!("write MCP stdin failed: {e}"))),
                    Err(_) => Err(McpError::Timeout("timed out writing MCP stdin request".to_string())),
                }
            }
        }
    }

    async fn send_request<T: Serialize + Sync>(
        &mut self,
        payload: &T,
        expected_id: u64,
        cancel: &StreamCancelToken,
    ) -> Result<JsonRpcResponse, McpError> {
        self.send_json_line(payload, cancel).await?;
        let deadline = Instant::now() + self.timeout;

        loop {
            if cancel.is_cancelled() {
                return Err(McpError::Cancelled);
            }
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| {
                    McpError::Timeout(format!(
                        "MCP stdio server did not respond within {}s",
                        self.timeout.as_secs()
                    ))
                })?;

            let line_opt = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(McpError::Cancelled),
                res = tokio::time::timeout(
                    remaining,
                    read_bounded_line(&mut self.reader, self.max_message_bytes),
                ) => {
                    match res {
                        Ok(Ok(opt)) => opt,
                        Ok(Err(err)) => return Err(err),
                        Err(_) => {
                            return Err(McpError::Timeout(format!(
                                "MCP stdio server timed out after {}s",
                                self.timeout.as_secs()
                            )));
                        }
                    }
                }
            };

            let Some(line) = line_opt else {
                return Err(McpError::Transport(
                    "MCP stdio server closed stdout before sending response".to_string(),
                ));
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed).map_err(|e| {
                McpError::Protocol(format!("malformed JSON-RPC line from MCP server: {e}"))
            })?;
            if let Some(resp) = extract_matching_jsonrpc_from_value(val, expected_id)? {
                return Ok(resp);
            }
        }
    }
}

impl Drop for McpStdioClient {
    fn drop(&mut self) {
        self.kill_immediately();
    }
}

/// Reads a single UTF-8 newline-delimited frame from `reader`, rejecting any line exceeding
/// `max_bytes` BEFORE allocating unbounded memory.
pub async fn read_bounded_line<R>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, McpError>
where
    R: AsyncBufRead + Unpin,
{
    let mut buf = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|e| McpError::Transport(format!("read MCP stdout failed: {e}")))?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            let s = String::from_utf8(buf).map_err(|e| {
                McpError::Protocol(format!("invalid UTF-8 in MCP stdio frame: {e}"))
            })?;
            return Ok(Some(s));
        }

        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            let chunk_len = nl_pos + 1;
            if buf.len().saturating_add(chunk_len) > max_bytes {
                let total = buf.len().saturating_add(chunk_len);
                reader.consume(chunk_len);
                return Err(McpError::MessageTooLarge(total));
            }
            buf.extend_from_slice(&available[..nl_pos]);
            reader.consume(chunk_len);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let s = String::from_utf8(buf).map_err(|e| {
                McpError::Protocol(format!("invalid UTF-8 in MCP stdio frame: {e}"))
            })?;
            return Ok(Some(s));
        }

        let avail_len = available.len();
        if buf.len().saturating_add(avail_len) > max_bytes {
            let total = buf.len().saturating_add(avail_len);
            reader.consume(avail_len);
            return Err(McpError::MessageTooLarge(total));
        }
        buf.extend_from_slice(available);
        reader.consume(avail_len);
    }
}
