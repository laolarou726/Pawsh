//! Pure-Rust asynchronous SSH transport (`russh`), SSH domain types, `~/.ssh/config`
//! importer, `known_hosts` fingerprint verifier, encrypted OS credential store,
//! non-blocking interactive prompt broker, multi-hop `ProxyJump` + HTTP CONNECT/SOCKS5
//! proxy dialing, unified SSH agent + YubiKey/FIDO2 hardware key auth, seamless reconnect,
//! port forwarding (`-L`/`-R`/`-D`), pipelined SFTP v3, SCP file transfer, and lightweight
//! remote host telemetry.

pub mod agent;
pub mod credentials;
pub mod known_hosts;
pub mod prompts;
pub mod reconnect;
pub mod scp;
pub mod session;
pub mod sftp;
pub mod ssh_config;
pub mod ssh_config_sync;
pub mod telemetry;
pub mod transport;
pub mod tunnels;
pub mod types;

pub use agent::{
    AgentDiscovery, AgentEndpoint, DiscoveredAgent, DiscoveredAgentKind, Fido2Provider,
    HardwareAssertion, HardwareKeySigner, HardwareSignError, MockFido2Provider,
    SecurityKeyAlgorithm, SecurityKeyHandle, SshAgentPreference, SystemFido2Provider,
};
pub use credentials::{
    CredentialBackendKind, CredentialError, CredentialKey, CredentialKind, CredentialPolicy,
    CredentialReadOptions, CredentialStore, InMemoryCredentialStore, SecretString,
    SystemCredentialStore, VaultStatus,
};
pub use known_hosts::{HostKeyVerification, KnownHostMatch, KnownHostsError, KnownHostsStore};
pub use prompts::SshPromptBroker;
pub use reconnect::{
    ReconnectNotice, ReconnectNoticeState, ReconnectPolicy, SystemLifecycleMonitor,
    SystemResumeEvent,
};
pub use scp::{
    ScpClient, ScpError, ScpTransferSummary, shell_quote_posix, validate_scp_entry_name,
};
pub use session::{
    ExecOutput, LiveSshSession, RemoteForwardRegistry, RemoteForwardTarget, SshClient,
    SshConnectOptions, SshHandleGeneration, SshRegistryEvent, SshSessionRegistry,
};
pub use sftp::{
    FileAttributes, SFTP_PROTOCOL_VERSION, ServerVersion, SftpBinding, SftpClient, SftpDirEntry,
    SftpError, SftpFileKind, SftpMetadata, SftpTransferSummary, TransferCancelToken,
    TransferProgress, join_remote_path, validate_sftp_entry_name,
};
pub use ssh_config::{
    SshConfigError, SshConfigLoadResult, SshConfigLoader, SshConfigWatchSnapshot,
};
pub use ssh_config_sync::{
    SshConfigDocument, SshConfigSync, SshConfigSyncError, derive_ssh_config_alias,
    is_valid_ssh_alias,
};
pub use telemetry::{
    RawCounters, RemoteHostStaticInfo, RemoteTelemetryHandle, RemoteTelemetrySample,
    RemoteTelemetryStatus, TELEM_PREFIX, TelemetryDeltaState, TelemetryWireLine,
    build_probe_command, collect_once, parse_telemetry_line,
};
pub use transport::{
    DEFAULT_CONNECT_TIMEOUT, SshTransport,
    jump::{
        JumpHop, JumpHostResolver, MAX_JUMP_HOPS, NoopJumpHostResolver, ProfileJumpHostResolver,
        parse_jump_chain, resolve_jump_chain,
    },
    proxy::{PrefixedStream, SshByteStream, dial_tcp_raw, dial_with_proxy},
};
pub use tunnels::{
    ActiveConnectionGuard, CountingIo, PortConflictHint, Socks5ConnectTarget, TunnelConfig,
    TunnelCounters, TunnelError, TunnelId, TunnelManager, TunnelRuntimeSnapshot, TunnelSpec,
    TunnelState, TunnelStatsSnapshot, probe_local_port_conflict,
};
pub use types::{
    AuthPrompt, AuthPromptKind, AuthResponse, EnvironmentPreset, HostKeyDecision, HostKeyPrompt,
    HostKeyPromptKind, HostKeyStatus, ProfileId, ProxyConfig, ProxyKind, SSH_CONTROL_AUTH_RESPONSE,
    SSH_CONTROL_CANCEL_RECONNECT, SSH_CONTROL_HOST_KEY_RESPONSE, SSH_CONTROL_RECONNECT_NOW,
    SSH_EVENT_AUTH_CHALLENGE, SSH_EVENT_HARDWARE_KEY_TOUCH_CLEARED,
    SSH_EVENT_HARDWARE_KEY_TOUCH_REQUIRED, SSH_EVENT_HOST_KEY_CHALLENGE,
    SSH_EVENT_RECONNECT_NOTICE, SSH_TRANSPORT_ID, SshAuthMethod, SshEnvironmentTag,
    SshKnownHostAction, SshPluginEvent, SshProfile, SshProfileSource, SshTransportControl,
    is_ssh_target,
};
