//! Optional, opt-in **Pawsh MCP Server** bridged over Pawsh's authenticated local IPC layer.
//!
//! Design & security invariants:
//! - **Disabled by default** (`enabled: false`): unless the user explicitly enables
//!   **Preferences -> AI & Agents** (under **AI Assistant -> Agent Mode & MCP**, or the Core
//!   **AI & MCP** fallback tab), EVERY `pawsh mcp` tool call is
//!   rejected immediately with `IpcErrorCode::Disabled` without popping any modal.
//! - **Zero plugin crate coupling**: lives purely in Core `pawsh-app` and builds cleanly with
//!   `--no-default-features`.
//! - **Mandatory explicit in-app user approval**: ALL 3 exposed tools (`list_sessions`,
//!   `read_scrollback`, `send_text`) trigger a timed bilingual approval modal in the active
//!   Pawsh workbench whose countdown defaults to **Deny**.
//! - **Mandatory P1.5 secret redaction**: `read_scrollback` scrubs every byte through
//!   [`pawsh_core::SecretRedactor`] (`enabled = true`) BEFORE leaving the workbench.

pub mod stdio_bridge;
#[cfg(test)]
mod tests;

pub use stdio_bridge::{
    IpcClientMcpDispatcher, MAX_MCP_STDIO_LINE_BYTES, MCP_SERVER_PROTOCOL_VERSION,
    McpIpcDispatcher, run_mcp_stdio_server_blocking, serve_mcp_stdio_loop,
};

use pawsh_config::AppConfig;
use pawsh_core::SecretRedactor;
use serde::{Deserialize, Serialize};

/// Reserved configuration table key inside `[plugins.settings."pawsh.mcp_server"]`.
pub const MCP_SERVER_CONFIG_KEY: &str = "pawsh.mcp_server";
/// Default approval modal timeout in seconds before auto-denying an external MCP request.
pub const DEFAULT_MCP_APPROVAL_TIMEOUT_SECS: u64 = 60;
/// Minimum configurable approval modal timeout in seconds.
pub const MIN_MCP_APPROVAL_TIMEOUT_SECS: u64 = 10;
/// Maximum configurable approval modal timeout in seconds.
pub const MAX_MCP_APPROVAL_TIMEOUT_SECS: u64 = 300;
/// Default number of scrollback lines returned by `read_scrollback`.
pub const DEFAULT_MCP_SCROLLBACK_LINES: usize = 100;
/// Hard upper bound on scrollback lines returned by `read_scrollback`.
pub const MAX_MCP_SCROLLBACK_LINES: usize = 500;
/// Hard upper bound on text bytes accepted by `send_text` (16 KiB).
pub const MAX_MCP_SEND_TEXT_BYTES: usize = 16 * 1024;

const fn default_approval_timeout_secs() -> u64 {
    DEFAULT_MCP_APPROVAL_TIMEOUT_SECS
}

/// Opt-in configuration for Pawsh's local IPC-backed MCP server (`pawsh mcp`).
///
/// Defaults to `enabled: false` so external MCP clients cannot query or control Pawsh until
/// the user explicitly opts in via **Preferences -> AI & Agents**.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PawshMcpServerConfig {
    /// Opt-in switch enabling external `pawsh mcp` tool requests (default `false`).
    pub enabled: bool,
    /// Countdown timeout in seconds for the in-app approval modal (defaults to **Deny** on expiry).
    #[serde(default = "default_approval_timeout_secs")]
    pub approval_timeout_secs: u64,
}

impl Default for PawshMcpServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            approval_timeout_secs: DEFAULT_MCP_APPROVAL_TIMEOUT_SECS,
        }
    }
}

impl PawshMcpServerConfig {
    /// Returns a clamped copy with `approval_timeout_secs` within `10..=300`.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            enabled: self.enabled,
            approval_timeout_secs: self
                .approval_timeout_secs
                .clamp(MIN_MCP_APPROVAL_TIMEOUT_SECS, MAX_MCP_APPROVAL_TIMEOUT_SECS),
        }
    }
}

/// Reads Pawsh's opt-in MCP server config from `AppConfig` (defaults to `enabled: false`).
#[must_use]
pub fn read_mcp_server_config(config: &AppConfig) -> PawshMcpServerConfig {
    config
        .plugins
        .get_typed::<PawshMcpServerConfig>(MCP_SERVER_CONFIG_KEY)
        .clamped()
}

/// Persists Pawsh's opt-in MCP server config into `AppConfig`.
pub fn write_mcp_server_config(config: &mut AppConfig, mcp_cfg: PawshMcpServerConfig) {
    let _ = config
        .plugins
        .set_typed(MCP_SERVER_CONFIG_KEY, &mcp_cfg.clamped());
}

/// Builds a strictly enabled P1.5 [`SecretRedactor`] for `read_scrollback`, also honoring any
/// user-configured custom denylist/allowlist regexes under `[plugins.settings."pawsh.ai"]`
/// without introducing any compile-time dependency on `pawsh-plugin-ai`.
#[must_use]
pub fn build_pawsh_mcp_redactor(config: &AppConfig) -> SecretRedactor {
    let mut denylist = Vec::new();
    let mut allowlist = Vec::new();
    if let Some(tbl) = config
        .plugins
        .raw_settings("pawsh.ai")
        .and_then(toml::Value::as_table)
    {
        if let Some(arr) = tbl
            .get("redaction_denylist")
            .and_then(toml::Value::as_array)
        {
            for item in arr {
                if let Some(s) = item.as_str() {
                    denylist.push(s.to_string());
                }
            }
        }
        if let Some(arr) = tbl
            .get("redaction_allowlist")
            .and_then(toml::Value::as_array)
        {
            for item in arr {
                if let Some(s) = item.as_str() {
                    allowlist.push(s.to_string());
                }
            }
        }
    }
    SecretRedactor::with_lists_lossy(true, &denylist, &allowlist)
}
