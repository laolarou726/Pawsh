//! Pure-Rust asynchronous SSH transport (`russh`), SSH domain types, `~/.ssh/config`
//! importer, `known_hosts` fingerprint verifier, and non-blocking interactive prompt broker.

pub mod known_hosts;
pub mod prompts;
pub mod ssh_config;
pub mod transport;
pub mod types;

pub use known_hosts::{HostKeyVerification, KnownHostMatch, KnownHostsError, KnownHostsStore};
pub use prompts::SshPromptBroker;
pub use ssh_config::{SshConfigError, SshConfigLoader};
pub use transport::{DEFAULT_CONNECT_TIMEOUT, SshTransport};
pub use types::{
    AuthPrompt, AuthPromptKind, AuthResponse, HostKeyDecision, HostKeyPrompt, HostKeyPromptKind,
    HostKeyStatus, ProfileId, SSH_CONTROL_AUTH_RESPONSE, SSH_CONTROL_HOST_KEY_RESPONSE,
    SSH_EVENT_AUTH_CHALLENGE, SSH_EVENT_HOST_KEY_CHALLENGE, SSH_TRANSPORT_ID, SshAuthMethod,
    SshKnownHostAction, SshPluginEvent, SshProfile, SshProfileSource, SshTransportControl,
    is_ssh_target,
};
