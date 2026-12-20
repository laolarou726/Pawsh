//! Domain types for SSH port forwarding tunnels (`-L`, `-R`, `-D` SOCKS5).

use crate::types::ProfileId;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Stable identifier for a configured SSH port-forwarding tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TunnelId(pub String);

impl TunnelId {
    pub fn new() -> Self {
        Self(Uuid::new_v4().to_string())
    }

    pub fn from_slug(slug: impl Into<String>) -> Self {
        Self(slug.into())
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Deterministic 64-bit FNV-1a hash suitable for zero-allocation GPUI tuple `ElementId`s.
    #[inline]
    pub fn as_u64(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in self.0.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
}

impl Default for TunnelId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for TunnelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn default_loopback() -> String {
    "127.0.0.1".to_string()
}

/// Port forwarding topology (`-L` Local, `-R` Remote, `-D` Dynamic SOCKS5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TunnelSpec {
    /// Local port forward (`-L [bind_host:]local_port:remote_host:remote_port`).
    Local {
        #[serde(default = "default_loopback")]
        bind_host: String,
        local_port: u16,
        remote_host: String,
        remote_port: u16,
    },
    /// Remote port forward (`-R [remote_bind_host:]remote_port:local_host:local_port`).
    Remote {
        #[serde(default = "default_loopback")]
        remote_bind_host: String,
        /// `0` requests an ephemeral server-assigned remote port.
        remote_port: u16,
        #[serde(default = "default_loopback")]
        local_host: String,
        local_port: u16,
    },
    /// Dynamic SOCKS5 proxy (`-D [bind_host:]local_port`).
    Dynamic {
        #[serde(default = "default_loopback")]
        bind_host: String,
        local_port: u16,
    },
}

impl TunnelSpec {
    /// Short OpenSSH flag label (`"-L"`, `"-R"`, or `"-D"`).
    pub fn flag_label(&self) -> &'static str {
        match self {
            Self::Local { .. } => "-L",
            Self::Remote { .. } => "-R",
            Self::Dynamic { .. } => "-D",
        }
    }

    /// Human-readable one-line summary of the forwarding endpoints.
    pub fn summary(&self) -> String {
        match self {
            Self::Local {
                bind_host,
                local_port,
                remote_host,
                remote_port,
            } => format!("{bind_host}:{local_port} → {remote_host}:{remote_port}"),
            Self::Remote {
                remote_bind_host,
                remote_port,
                local_host,
                local_port,
            } => {
                let bind = if remote_bind_host.is_empty() {
                    "*"
                } else {
                    remote_bind_host.as_str()
                };
                format!("{bind}:{remote_port} ← {local_host}:{local_port}")
            }
            Self::Dynamic {
                bind_host,
                local_port,
            } => format!("SOCKS5 {bind_host}:{local_port}"),
        }
    }

    /// Returns `(bind_host, local_port)` if this tunnel binds a local listening socket.
    pub fn local_bind(&self) -> Option<(&str, u16)> {
        match self {
            Self::Local {
                bind_host,
                local_port,
                ..
            }
            | Self::Dynamic {
                bind_host,
                local_port,
            } => Some((bind_host.as_str(), *local_port)),
            Self::Remote { .. } => None,
        }
    }
}

/// Persistent configuration for a single SSH tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelConfig {
    #[serde(default)]
    pub id: TunnelId,
    pub name: String,
    /// Target SSH profile ID (used for standalone start or auto-start on connect).
    #[serde(default)]
    pub profile_id: ProfileId,
    pub spec: TunnelSpec,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub notes: Option<String>,
}

impl TunnelConfig {
    pub fn new(name: impl Into<String>, profile_id: ProfileId, spec: TunnelSpec) -> Self {
        Self {
            id: TunnelId::new(),
            name: name.into(),
            profile_id,
            spec,
            auto_start: false,
            notes: None,
        }
    }
}

/// Actionable hint produced when a local listening port cannot be bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortConflictHint {
    pub bind_addr: String,
    pub port: u16,
    /// Suggested free nearby or ephemeral local port.
    pub suggested_port: Option<u16>,
    /// Conflicting Pawsh tunnel name, if another active Pawsh tunnel already owns this port.
    pub conflicting_tunnel: Option<String>,
    /// Human-readable explanation of the bind conflict.
    pub detail: String,
}

/// Runtime lifecycle state of a configured SSH tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelState {
    Stopped,
    Starting,
    Active {
        /// Actual bound port (especially informative when `local_port == 0` or `remote_port == 0`).
        bound_port: u16,
    },
    Reconnecting,
    Error {
        message: String,
        conflict: Option<PortConflictHint>,
    },
}

impl TunnelState {
    pub fn is_running(&self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Active { .. } | Self::Reconnecting
        )
    }
}
