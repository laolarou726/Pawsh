//! Pure-Rust Model Context Protocol (MCP) client layer (stdio & Streamable HTTP) plus
//! connection lifecycle management and Preferences UI for `pawsh.ai`.

#[cfg(test)]
mod hardening_tests;
pub mod http;
pub mod ops;
pub mod protocol;
pub mod settings_ui;
pub mod stdio;
#[cfg(test)]
mod tests;

pub use http::{MCP_SESSION_ID_HEADER, McpHttpClient};
pub use protocol::{
    DEFAULT_MCP_TIMEOUT_SECS, JsonRpcError, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    MAX_MCP_MESSAGE_BYTES, MAX_MCP_SERVERS, MAX_MCP_TOOL_OUTPUT_CHARS, MCP_PROTOCOL_VERSION,
    MIN_MCP_TIMEOUT_SECS, McpError, McpInitializeResult, McpServerConfig, McpServerInfo,
    McpToolCallResult, McpToolDescriptor, McpToolPolicy, McpTransportKind, format_env_pairs,
    parse_env_pairs, split_shell_args,
};
pub use stdio::{McpStdioClient, read_bounded_line};

use crate::streaming::StreamCancelToken;
use parking_lot::Mutex as SyncMutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use zeroize::Zeroizing;

enum ActiveMcpConnection {
    Stdio(Box<McpStdioClient>),
    Http(McpHttpClient),
}

impl ActiveMcpConnection {
    fn kill_stdio_immediately(&mut self) {
        if let Self::Stdio(client) = self {
            client.kill_immediately();
        }
    }

    async fn shutdown(&mut self) {
        match self {
            Self::Stdio(client) => client.shutdown().await,
            Self::Http(client) => client.shutdown().await,
        }
    }

    async fn call_tool(
        &mut self,
        name: &str,
        arguments: Value,
        cancel: &StreamCancelToken,
    ) -> Result<McpToolCallResult, McpError> {
        match self {
            Self::Stdio(client) => client.call_tool(name, arguments, cancel).await,
            Self::Http(client) => client.call_tool(name, arguments, cancel).await,
        }
    }
}

/// Manages active MCP client connections and guarantees immediate child-process shutdown on
/// plugin hot-disable, server removal, or disconnect.
#[derive(Default)]
pub struct McpClientManager {
    connections: SyncMutex<HashMap<String, Arc<AsyncMutex<ActiveMcpConnection>>>>,
}

impl McpClientManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Connects freshly to `server`, runs `initialize` + `tools/list`, and closes the temporary
    /// probe connection cleanly so "Test / Refresh Tools" never leaves idle child processes behind.
    pub async fn probe_and_list_tools(
        server: &McpServerConfig,
        allow_insecure_http: bool,
        auth_secret: Option<Zeroizing<String>>,
        cancel: &StreamCancelToken,
    ) -> Result<(Option<McpInitializeResult>, Vec<McpToolDescriptor>), McpError> {
        server.validate(allow_insecure_http)?;
        match server.transport {
            McpTransportKind::Stdio => {
                let mut client = McpStdioClient::connect(server, cancel).await?;
                let init = client.initialize_result().cloned();
                let res = client.list_tools(cancel).await;
                client.shutdown().await;
                Ok((init, res?))
            }
            McpTransportKind::StreamableHttp => {
                let mut client =
                    McpHttpClient::connect(server, allow_insecure_http, auth_secret, cancel)
                        .await?;
                let init = client.initialize_result().cloned();
                let res = client.list_tools(cancel).await;
                client.shutdown().await;
                Ok((init, res?))
            }
        }
    }

    /// Executes an already-approved MCP tool call against `server`, enforcing `enabled` and
    /// per-tool [`McpToolPolicy`] (`Deny` is blocked unconditionally).
    pub async fn call_tool(
        &self,
        server: &McpServerConfig,
        allow_insecure_http: bool,
        auth_secret: Option<Zeroizing<String>>,
        tool: &str,
        arguments: Value,
        cancel: &StreamCancelToken,
    ) -> Result<McpToolCallResult, McpError> {
        if !server.enabled {
            return Err(McpError::ServerDisabled(server.name.clone()));
        }
        if server.policy_for_tool(tool).is_denied() {
            return Err(McpError::ToolDenied {
                server: server.name.clone(),
                tool: tool.to_string(),
            });
        }
        server.validate(allow_insecure_http)?;

        let conn_arc = {
            let guard = self.connections.lock();
            guard.get(&server.id).cloned()
        };

        if let Some(existing) = conn_arc {
            let mut conn = existing.lock().await;
            match conn.call_tool(tool, arguments.clone(), cancel).await {
                Ok(result) => return Ok(result),
                Err(McpError::Transport(_)) => {
                    // Stale connection (e.g. stdio server exited) — drop and reconnect once.
                    conn.shutdown().await;
                    drop(conn);
                    self.connections.lock().remove(&server.id);
                }
                Err(err) => return Err(err),
            }
        }

        let mut fresh = match server.transport {
            McpTransportKind::Stdio => {
                ActiveMcpConnection::Stdio(Box::new(McpStdioClient::connect(server, cancel).await?))
            }
            McpTransportKind::StreamableHttp => ActiveMcpConnection::Http(
                McpHttpClient::connect(server, allow_insecure_http, auth_secret, cancel).await?,
            ),
        };
        let result = fresh.call_tool(tool, arguments, cancel).await;
        match result {
            Ok(out) => {
                self.connections
                    .lock()
                    .insert(server.id.clone(), Arc::new(AsyncMutex::new(fresh)));
                Ok(out)
            }
            Err(err) => {
                fresh.shutdown().await;
                Err(err)
            }
        }
    }

    /// Removes and terminates a single server connection immediately (e.g. on edit/disable/remove).
    pub fn disconnect_server_sync(&self, server_id: &str) {
        let removed = self.connections.lock().remove(server_id);
        if let Some(conn) = removed
            && let Ok(mut guard) = conn.try_lock()
        {
            guard.kill_stdio_immediately();
        }
    }

    /// Immediately terminates every active MCP stdio child process and drops all sessions
    /// (called synchronously on plugin hot-disable / deactivation!).
    pub fn shutdown_all_sync(&self) {
        let all: Vec<_> = {
            let mut guard = self.connections.lock();
            guard.drain().map(|(_, v)| v).collect()
        };
        for conn in all {
            if let Ok(mut guard) = conn.try_lock() {
                guard.kill_stdio_immediately();
            }
        }
    }

    /// Gracefully shuts down all active MCP connections asynchronously.
    pub async fn shutdown_all(&self) {
        let all: Vec<_> = {
            let mut guard = self.connections.lock();
            guard.drain().map(|(_, v)| v).collect()
        };
        for conn in all {
            let mut guard = conn.lock().await;
            guard.shutdown().await;
        }
    }

    /// Returns the number of currently active pooled MCP connections.
    pub fn active_connection_count(&self) -> usize {
        self.connections.lock().len()
    }
}

impl Drop for McpClientManager {
    fn drop(&mut self) {
        self.shutdown_all_sync();
    }
}
