//! Pure-Rust asynchronous SSH transport (`russh`), SSH domain types, `~/.ssh/config`
//! importer, `known_hosts` fingerprint verifier, encrypted OS credential store,
//! non-blocking interactive prompt broker, multi-hop `ProxyJump` + HTTP CONNECT/SOCKS5
//! proxy dialing, unified SSH agent + YubiKey/FIDO2 hardware key auth, seamless reconnect,
//! port forwarding (`-L`/`-R`/`-D`), pipelined SFTP v3, SCP file transfer, and lightweight
//! remote host telemetry.

pub mod agent;
pub mod connection_info;
pub mod credentials;
pub mod importers;
pub mod intellisense;
pub mod key_manager;
pub mod known_hosts;
pub mod prompts;
pub mod reconnect;
pub mod scp;
pub mod session;
pub mod sftp;
pub mod ssh_config;
pub mod ssh_config_sync;
pub mod telemetry;
pub mod totp;
pub mod transport;
pub mod tunnels;
pub mod types;

pub use agent::{
    AgentDiscovery, AgentEndpoint, AuthenticatorInfo, Ctap2Client, Ctap2Error, Ctap2Hooks,
    CtapHidTransport, DiscoveredAgent, DiscoveredAgentKind, Fido2InteractionContext, Fido2Provider,
    HardwareAssertion, HardwareKeySigner, HardwareSignError, MockFido2Provider, PinProtocolVersion,
    SecurityKeyAlgorithm, SecurityKeyHandle, SshAgentPreference, SystemFido2Provider,
    hid_report_descriptor_is_fido,
};
pub use connection_info::{SshConnectionInfo, SshSecurityLevel, SshWeakCryptoReason};
pub use credentials::{
    CredentialBackendKind, CredentialError, CredentialKey, CredentialKind, CredentialPolicy,
    CredentialReadOptions, CredentialStore, InMemoryCredentialStore, SecretString,
    SystemCredentialStore, VaultStatus,
};
pub use importers::{
    ImportError, ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
    detect_import_format, import_from_path, import_from_str,
};
pub use intellisense::{
    DEFAULT_COMPLETION_MAX_ENTRIES, DEFAULT_HISTORY_MAX_BYTES, DEFAULT_HISTORY_MAX_ENTRIES,
    RemoteCompletionEntry, RemoteDirListOptions, RemoteDirListing, RemoteHistoryEntry,
    RemoteHistoryOptions, RemoteShellKind, list_remote_dir_entries, load_remote_shell_history,
    parse_bash_history, parse_fish_history, parse_zsh_history, parse_zsh_history_bytes,
};
pub use key_manager::{
    CopyIdOutcome, GeneratedKeyPair, KeyAlgorithmSpec, KeyManagerError, PrivateKeyFileInfo,
    PublicKeyInfo, SshKeyManager, append_authorized_key_idempotent, authorized_keys_contains_key,
    certificate_path_for, fingerprint_md5, public_key_path_for,
};
pub use known_hosts::{
    HostKeyPolicyOutcome, HostKeyVerification, KnownHostMatch, KnownHostsError, KnownHostsStore,
};
pub use prompts::{DEFAULT_PROMPT_TIMEOUT, SshPromptBroker};
pub use reconnect::{
    ReconnectNotice, ReconnectNoticeState, ReconnectPolicy, SystemLifecycleMonitor,
    SystemResumeEvent,
};
pub use scp::{
    ScpClient, ScpError, ScpTransferSummary, shell_quote_posix, validate_scp_entry_name,
};
pub use session::{
    ExecOutput, LiveSshSession, REMOTE_SHELL_CWD_MARKER, REMOTE_SHELL_CWD_PROBE_CMD,
    RemoteForwardRegistry, RemoteForwardTarget, SshClient, SshConnectOptions, SshHandleGeneration,
    SshRegistryEvent, SshSessionRegistry, parse_remote_shell_cwd_output,
};
pub use sftp::{
    ArchiveFormat, ArchiveOpOutcome, COPY_DATA_CHUNK_BYTES, CompareEntry, CompareMethod,
    CompareStatus, ConflictDecision, ConflictTargetInfo, DEFAULT_ARCHIVE_TIMEOUT,
    DEFAULT_COMPARE_MAX_DEPTH, DEFAULT_COMPARE_MAX_ENTRIES, DEFAULT_MTIME_TOLERANCE_SECS,
    DEFAULT_REMOTE_EDIT_MAX_BYTES, DEFAULT_SEARCH_MAX_DEPTH, DEFAULT_SEARCH_MAX_FILE_BYTES,
    DEFAULT_SEARCH_MAX_RESULTS, EXT_CHECK_FILE_HANDLE, EXT_CHECK_FILE_NAME, EXT_COPY_DATA,
    EXT_POSIX_RENAME, FileAttributes, FolderCompareOptions, FolderCompareReport, PlannedSyncAction,
    RemoteContentMatch, RemoteCopyMethod, RemoteCopyOutcome, RemoteEditUploadOutcome,
    RemoteFileEditSession, RemoteHashMethod, RemoteHashOutcome, RemoteSearchMatch,
    RemoteSearchOptions, RemoteSearchPattern, RemoteSearchReport, ResumableTransferResult,
    SFTP_PROTOCOL_VERSION, ScannedEntryMeta, ServerVersion, SftpBinding, SftpClient, SftpDirEntry,
    SftpError, SftpFileKind, SftpMetadata, SftpTransferSummary, SimpleRegex, SymlinkWireOrder,
    SyncDirection, TransferCancelToken, TransferConflictPolicy, TransferProgress,
    build_compress_command, build_extract_command, build_remote_copy_exec_command,
    build_remote_sha256_exec_command, classify_entry_pair, compare_folders, detect_archive_format,
    encode_symlink_packet, escape_posix_arg, evaluate_conflict, generate_non_colliding_path,
    generate_renamed_candidate, hash_local_file_sha256_async, join_remote_path,
    parse_sha256_stdout, planned_action_for, resolve_local_conflict, resolve_remote_conflict,
    search_remote, validate_sftp_entry_name,
};
pub use ssh_config::{
    MatchExecContext, MatchExecPolicy, SshConfigContext, SshConfigError, SshConfigLoadResult,
    SshConfigLoader, SshConfigWatchSnapshot,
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
pub use totp::{
    DEFAULT_TOTP_DIGITS, DEFAULT_TOTP_PERIOD_SECS, DEFAULT_TOTP_PROMPT_REGEX, MAX_PROMPT_REGEX_LEN,
    MAX_TOTP_PERIOD_SECS, MIN_TOTP_PERIOD_SECS, ParsedTotpInput, TOTP_VAULT_NAMESPACE_HOST,
    TOTP_VAULT_NAMESPACE_PORT, TotpAlgorithm, TotpCode, TotpConfig, TotpError,
    compile_prompt_regex, decode_base32_secret, format_totp_digits, generate_totp_at,
    generate_totp_now, generate_totp_now_from_base32, normalize_base32_secret, parse_otpauth_uri,
    parse_totp_input, totp_credential_key,
};
pub use transport::{
    DEFAULT_CONNECT_TIMEOUT, SshExecTransport, SshTransport,
    algorithms::{
        apply_algorithm_spec, build_preferred_algorithms, is_pubkey_algorithm_accepted,
        resolve_allowed_rsa_hashes, resolve_pubkey_accepted_algorithms,
    },
    gssapi::{
        GssapiAuthError, GssapiContext, GssapiProvider, GssapiStepOutput, KRB5_MECH_OID_DER,
        RusshGssapiAuthenticator, SystemGssapiProvider, UnsupportedGssapiProvider,
    },
    jump::{
        JumpHop, JumpHostResolver, MAX_JUMP_HOPS, NoopJumpHostResolver, ProfileJumpHostResolver,
        parse_jump_chain, resolve_jump_chain,
    },
    proxy::{PrefixedStream, SshByteStream, dial_tcp_raw, dial_with_proxy},
    proxy_command::{ProxyCommandStream, expand_proxy_command, expand_proxy_command_with_alias},
    shell_integration::{
        BOOTSTRAP_BASE64_LINE_WIDTH, BOOTSTRAP_MAX_CHUNK_BYTES, BootstrapEchoFilter,
        BootstrapStreamSender, REMOTE_INSTALL_SUBPATH, REMOTE_POSIX_SHELL_INTEGRATION_SCRIPT,
        build_in_memory_bootstrap_command, build_remote_install_exec_command,
        build_remote_source_command, encode_base64, generate_bootstrap_nonce,
        split_bootstrap_chunks,
    },
    x11::{
        DEFAULT_FORWARD_X11_TIMEOUT_SECS, X11ByteOrder, X11DisplayTarget, X11Error,
        X11ForwardingConfig, X11LocalStream, X11SetupPacket, XAuthorityEntry, connect_x11_target,
        constant_time_cookie_eq, default_xauthority_path, find_xauthority_cookie,
        generate_x11_cookie_hex, parse_x11_display, parse_xauth_list_output,
        parse_xauthority_bytes, proxy_x11_channel, read_xauthority_file_async, relay_x11_streams,
        resolve_channel_env_vars, resolve_process_env_vars, resolve_process_pty_env_vars,
        resolve_ssh_pty_env_vars, validate_and_rewrite_x11_setup, x11_pad4,
    },
};
pub use tunnels::{
    ActiveConnectionGuard, CountingIo, PortConflictHint, Socks5ConnectTarget, TunnelConfig,
    TunnelCounters, TunnelError, TunnelId, TunnelManager, TunnelRuntimeSnapshot, TunnelSpec,
    TunnelState, TunnelStatsSnapshot, probe_local_port_conflict,
};
pub use types::{
    AddKeysToAgent, AuthPrompt, AuthPromptKind, AuthResponse, EnvironmentPreset, HostKeyDecision,
    HostKeyPrompt, HostKeyPromptKind, HostKeyStatus, ProfileId, ProxyConfig, ProxyKind,
    RemoteShellIntegrationMode, RequestTty, SSH_CONTROL_AUTH_RESPONSE,
    SSH_CONTROL_CANCEL_HARDWARE_TOUCH, SSH_CONTROL_CANCEL_RECONNECT, SSH_CONTROL_HOST_KEY_RESPONSE,
    SSH_CONTROL_RECONNECT_NOW, SSH_EVENT_AUTH_CHALLENGE, SSH_EVENT_CONNECTION_INFO_UPDATED,
    SSH_EVENT_HARDWARE_KEY_TOUCH_CLEARED, SSH_EVENT_HARDWARE_KEY_TOUCH_REQUIRED,
    SSH_EVENT_HOST_KEY_CHALLENGE, SSH_EVENT_PROMPT_EXPIRED, SSH_EVENT_RECONNECT_NOTICE,
    SSH_EVENT_SESSION_WARNING, SSH_TRANSPORT_ID, SshAuthMethod, SshEnvironmentTag,
    SshKnownHostAction, SshNoticeKey, SshPluginEvent, SshProfile, SshProfileSource,
    SshSessionWarning, SshSessionWarningKind, SshTransportControl, StrictHostKeyChecking,
    expand_remote_command_tokens, is_ssh_target,
};
