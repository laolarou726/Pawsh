//! Unified SSH agent discovery (System OpenSSH, Pageant, 1Password, custom `IdentityAgent`),
//! cross-platform agent forwarding, and YubiKey / FIDO2 hardware security key signing.

pub mod ctap2_cbor;
pub mod ctap2_hid;
pub mod ctap2_os;
pub mod discovery;
pub mod fido2;

pub use ctap2_hid::{
    AuthenticatorInfo, Ctap2Client, Ctap2Error, Ctap2Hooks, CtapHidTransport, PinProtocolVersion,
    hid_report_descriptor_is_fido,
};
pub use discovery::{AgentDiscovery, AgentEndpoint, DiscoveredAgent, DiscoveredAgentKind};
pub use fido2::{
    Fido2InteractionContext, Fido2Provider, HardwareAssertion, HardwareKeySigner,
    HardwareSignError, MockFido2Provider, SecurityKeyAlgorithm, SecurityKeyHandle,
    SystemFido2Provider, der_ecdsa_p256_to_ssh_mpint,
};

use pawsh_core::TransportError;
use russh::keys::agent::client::{AgentClient, AgentStream};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncWrite};

/// User/profile preference controlling which SSH agent(s) are queried during authentication
/// and agent forwarding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SshAgentPreference {
    /// Automatically probe available agents in priority order (System -> 1Password -> Pageant).
    #[default]
    Auto,
    /// Use only the system default SSH agent (`SSH_AUTH_SOCK`, Windows OpenSSH pipe, or Pageant).
    System,
    /// Prefer the 1Password SSH agent (auto-discovered per platform).
    OnePassword,
    /// Connect to an explicit Unix socket path or Windows named pipe (`IdentityAgent`).
    CustomPath { path: PathBuf },
    /// Disable SSH agent authentication and forwarding (`IdentityAgent none`).
    Disabled,
}

/// Type-erased async stream compatible with `russh::keys::agent::client::AgentClient`.
pub type BoxedAgentStream = Box<dyn AgentStream + Send + Unpin + 'static>;

/// Connects a typed `russh` [`AgentClient`] to a discovered [`AgentEndpoint`].
pub async fn connect_agent_client(
    endpoint: &AgentEndpoint,
) -> Result<AgentClient<BoxedAgentStream>, TransportError> {
    #[cfg(unix)]
    match endpoint {
        AgentEndpoint::UnixSocket(path) => {
            let client = AgentClient::connect_uds(path).await.map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "failed to connect to SSH agent socket {}: {err}",
                    path.display()
                ))
            })?;
            Ok(client.dynamic())
        }
    }

    #[cfg(windows)]
    match endpoint {
        AgentEndpoint::NamedPipe(pipe) => {
            let client = AgentClient::connect_named_pipe(pipe).await.map_err(|err| {
                TransportError::ConnectionFailed(format!(
                    "failed to connect to SSH agent named pipe {pipe}: {err}"
                ))
            })?;
            Ok(client.dynamic())
        }
        AgentEndpoint::Pageant => {
            let client = AgentClient::connect_pageant().await.map_err(|err| {
                TransportError::ConnectionFailed(format!("failed to connect to Pageant: {err}"))
            })?;
            Ok(client.dynamic())
        }
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = endpoint;
        Err(TransportError::Unsupported(
            "SSH agents are unsupported on this platform".to_string(),
        ))
    }
}

/// Connects a raw bidirectional byte stream to the best available agent endpoint for
/// SSH agent forwarding (`server_channel_open_agent_forward`) on both Unix and Windows.
pub async fn connect_forward_agent_stream(
    preference: &SshAgentPreference,
) -> Option<Box<dyn ForwardAgentStream>> {
    let candidates = AgentDiscovery::discover(preference);
    for candidate in candidates {
        if !candidate.available {
            continue;
        }
        #[cfg(unix)]
        {
            let AgentEndpoint::UnixSocket(ref path) = candidate.endpoint;
            if let Ok(stream) = tokio::net::UnixStream::connect(path).await {
                return Some(Box::new(stream));
            }
        }
        #[cfg(windows)]
        {
            match &candidate.endpoint {
                AgentEndpoint::NamedPipe(pipe) => {
                    if let Ok(client) = AgentClient::connect_named_pipe(pipe).await {
                        return Some(Box::new(client.into_inner()));
                    }
                }
                AgentEndpoint::Pageant => {
                    if let Ok(client) = AgentClient::connect_pageant().await {
                        return Some(Box::new(client.into_inner()));
                    }
                }
            }
        }
    }
    None
}

/// Helper marker trait for bidirectional agent-forwarding streams.
pub trait ForwardAgentStream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> ForwardAgentStream for T {}
