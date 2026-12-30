//! Interactive UI state, Add/Edit Host draft validation, cached sidebar filtering/sorting,
//! and GPUI keyboard/paste input routing for `pawsh-plugin-ssh`.

use crate::folders::{MoveToFolderState, normalize_folder_path};
use crate::host_importer::{
    DuplicatePolicy, HostImporterUiState, ImportFormatChoice, ImportHostsField, ImportInputMode,
};
use crate::i18n::{SshKey, localize};
use crate::key_manager::{CopyIdTarget, KeyManagerField, KeyManagerTab, KeyManagerUiState};
use crate::quick_connect::{parse_quick_connect_target, profile_matches_query};
use crate::totp_ui::TotpViewerState;
use gpui_kit::{App, Keystroke, SharedString};
use pawsh_core::{SessionId, SessionTarget};
use pawsh_plugin_api::CommandId;
use pawsh_ssh::{
    AddKeysToAgent, AuthPrompt, CredentialKey, EnvironmentPreset, HostKeyDecision, HostKeyPrompt,
    KeyAlgorithmSpec, MAX_TOTP_PERIOD_SECS, MIN_TOTP_PERIOD_SECS, ProfileId, ProxyConfig,
    ProxyKind, ReconnectNotice, ReconnectPolicy, RemoteShellIntegrationMode, RequestTty,
    SecretString, SshAgentPreference, SshAuthMethod, SshEnvironmentTag, SshProfile,
    SshProfileSource, SshSessionWarning, StrictHostKeyChecking, TotpAlgorithm, TotpConfig,
    TunnelConfig, compile_prompt_regex, parse_totp_input, totp_credential_key,
};
use pawsh_ui::{
    AppearanceEditorAction, AppearanceEditorDraft, TerminalSettings, TextEditOutcome, TextEditState,
};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroize;

/// Identifies which text input inside `pawsh.ssh` currently receives keyboard typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SshInputFocus {
    SidebarFilter,
    HostDraft(HostDraftField),
    AuthSecret,
    KeyManager(KeyManagerField),
    ImportHosts(ImportHostsField),
    MoveFolderPath,
}

/// Editable text fields in the Add / Edit SSH Host modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostDraftField {
    Name = 0,
    Hostname = 1,
    Port = 2,
    Username = 3,
    Group = 4,
    IdentityFile = 5,
    JumpHost = 6,
    ProxyCommand = 7,
    StartupCommand = 8,
    Secret = 9,
    CustomAgentPath = 10,
    ProxyHost = 11,
    ProxyPort = 12,
    ProxyUsername = 13,
    ProxyPassword = 14,
    EnvCustomLabel = 15,
    EnvCustomColor = 16,
    EnvWatermark = 17,
    CertificateFiles = 18,
    SetEnv = 19,
    SendEnv = 20,
    AppearanceFontFamily = 21,
    AppearanceBackgroundImage = 22,
    TotpSecret = 23,
    TotpPeriod = 24,
    TotpPromptRegex = 25,
}

/// Pending encrypted credential mutation produced alongside saving a host draft.
#[derive(Clone, Debug)]
pub enum HostCredentialEdit {
    Store {
        key: CredentialKey,
        secret: SecretString,
    },
    Delete {
        key: CredentialKey,
    },
}

/// Authentication method choices presented in the Add / Edit Host segmented selector.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostAuthChoice {
    #[default]
    Agent = 0,
    PrivateKey = 1,
    Password = 2,
    HardwareKey = 3,
}

/// SSH agent selection choices presented in the Add / Edit Host modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostAgentChoice {
    #[default]
    Auto = 0,
    System = 1,
    OnePassword = 2,
    CustomPath = 3,
    Disabled = 4,
}

/// Outer proxy routing choices presented in the Add / Edit Host modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostProxyChoice {
    #[default]
    None = 0,
    HttpConnect = 1,
    Socks5 = 2,
}

/// Visual environment isolation preset choices presented in the Add / Edit Host modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostEnvironmentChoice {
    #[default]
    None = 0,
    Production = 1,
    Staging = 2,
    Development = 3,
    Testing = 4,
    Sandbox = 5,
    Custom = 6,
}

/// Active non-blocking FIDO2 / YubiKey hardware key touch notification shown during auth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwareKeyTouchPrompt {
    pub session_id: SessionId,
    pub host: String,
    pub key_type: String,
    pub application: String,
    pub fingerprint: String,
}

/// Private UI messages dispatched through `HostAction::PluginMessage` to [`crate::SshUiPlugin`].
#[derive(Clone, Debug)]
pub enum SshUiMessage {
    ToggleSidebar,
    ToggleNewConnectionMenu,
    ToggleTypeFilterMenu,
    InvokeConnectionAction(CommandId),
    ConnectProfile(Arc<SshProfile>),
    ConnectProfileInSplit(Arc<SshProfile>),
    ConnectSessionTarget(SessionTarget),
    ConnectSessionTargetInSplit(SessionTarget),
    ConnectQuickTarget(String),
    SetSidebarTypeFilter(Option<String>),
    ToggleSidebarSection(String),
    OpenNewHostModal,
    OpenEditHostModal(Arc<SshProfile>),
    DeleteProfile(ProfileId),
    SaveHostDraft(Box<SshProfile>),
    SubmitHostEditor,
    CancelHostEditor,
    SubmitHostKeyDecision {
        session_id: SessionId,
        request_id: u64,
        decision: HostKeyDecision,
    },
    SubmitAuthResponse {
        session_id: SessionId,
        request_id: u64,
        secret: String,
    },
    SubmitActiveAuthPrompt {
        session_id: SessionId,
        request_id: u64,
    },
    CancelAuthPrompt {
        session_id: SessionId,
        request_id: u64,
    },
    UpdateSidebarFilter(String),
    ToggleAuthVisibility,
    ToggleAuthRemember,
    ToggleProfileFavorite(ProfileId),
    ReloadSshConfig,
    ToggleHostDraftSyncSshConfig,
    SyncSshConfigNow,
    PushAllSavedToSshConfig,
    SetSshConfigSyncEnabled(bool),
    SetSshConfigAutoWatch(bool),
    SetSshConfigSyncNewHosts(bool),
    DismissSshSyncError,
    FocusInput(Option<SshInputFocus>),
    SetInputSelection {
        focus: SshInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetHostDraftField {
        field: HostDraftField,
        value: String,
    },
    SetHostDraftAuth(HostAuthChoice),
    ToggleHostDraftFavorite,
    ToggleHostDraftSecretVisibility,
    ToggleHostDraftClearSavedSecret,
    SetHostDraftColorTag(Option<String>),
    SetHostDraftValidationError(String),
    SetUseSystemCredentialStore(bool),
    SetSaveCredentialsByDefault(bool),
    SetRequireOsVerification(bool),
    RefreshVaultStatus,
    // Feature 14: Agent / FIDO2 / Proxy controls
    SetHostDraftAgent(HostAgentChoice),
    ToggleHostDraftHardwareResident,
    SetHostDraftProxy(HostProxyChoice),
    ToggleHostDraftProxyPasswordVisibility,
    ToggleHostDraftClearSavedProxyPassword,
    RefreshDiscoveredAgents,
    DismissHardwareTouch,
    // Feature 15: Environment isolation tag selector
    SetHostDraftEnvironment(HostEnvironmentChoice),
    // P2.3 Per-host appearance overrides with live preview
    AppearanceAction {
        action: AppearanceEditorAction,
        global_terminal: Box<TerminalSettings>,
    },
    SetHostDraftBackgroundImage(String),
    // Feature 13: Seamless reconnect settings & quick controls
    SetReconnectEnabled(bool),
    SetReconnectOnWake(bool),
    SetReconnectOnNetworkChange(bool),
    SetReconnectMaxAttempts(u32),
    TriggerReconnectNow(SessionId),
    CancelSessionReconnect(SessionId),
    DismissReconnectNotice(SessionId),
    DismissSessionWarnings(SessionId),
    // Cross-plugin quick links (SFTP / Tunnels)
    OpenSftpForSession {
        session_id: Option<SessionId>,
        title: String,
    },
    OpenTunnelsView {
        session_id: Option<SessionId>,
    },
    // P1.4 OpenSSH Parity toggles in Host Editor
    ToggleHostDraftForwardAgent,
    ToggleHostDraftForwardX11,
    ToggleHostDraftForwardX11Trusted,
    ToggleHostDraftGssapiAuth,
    ToggleHostDraftGssapiDelegate,
    // P4.4 Legacy device compatibility toggle
    ToggleHostDraftLegacyCompatibility,
    // P2.2 Opt-in per-host remote shell-integration bootstrap
    SetHostDraftRemoteShellIntegration(RemoteShellIntegrationMode),
    // P4.5 Per-host TOTP (RFC 6238) config & live code viewer
    ToggleHostDraftTotpEnabled,
    ToggleHostDraftTotpSecretVisibility,
    ToggleHostDraftClearSavedTotpSecret,
    SetHostDraftTotpDigits(u32),
    SetHostDraftTotpAlgorithm(TotpAlgorithm),
    OpenTotpViewer(Arc<SshProfile>),
    CloseTotpViewer,
    MarkTotpCodeCopied(u64),
    /// Internal no-op trigger emitted after paste/text-input so `handle_message` syncs the 1s TOTP tick timer.
    SyncTotpTick,
    // P1.4 Built-in SSH Key Manager
    OpenKeyManager,
    CloseKeyManager,
    SetKeyManagerTab(KeyManagerTab),
    RefreshKeyManagerKeys,
    SelectKeyManagerKey(PathBuf),
    ToggleKeyManagerShowMd5,
    CopyKeyPublicKey(String),
    StartCopyIdForKey(PathBuf),
    SetKeyGenAlgorithm(KeyAlgorithmSpec),
    SetKeyGenFilename(String),
    ToggleKeyGenPassphraseVisibility,
    ToggleKeyGenSavePassphrase,
    ToggleKeyGenOverwriteConfirmed,
    SubmitGenerateKeyPair,
    SelectCopyIdTarget(CopyIdTarget),
    SubmitCopyId,
    DismissKeyManagerBanner,
    // P1.4 Competitor Host Importers
    OpenHostImporter,
    CloseHostImporter,
    SetImportFormat(ImportFormatChoice),
    SetImportInputMode(ImportInputMode),
    SetImportSourcePath(String),
    SetImportPasteContent(String),
    ClearImportPasteContent,
    PreviewImport,
    PreviewWindowsPuttyRegistry,
    ToggleImportHostSelected(usize),
    SelectAllImportHosts(bool),
    SetImportDuplicatePolicy(DuplicatePolicy),
    CommitHostImport,
    DismissImportBanner,
    // P4.6 Live SSH Latency & Nested Host Folders
    SetLatencyEnabled(bool),
    SetLatencyShowInTabTitle(bool),
    SetLatencyIntervalSecs(u64),
    ProbeLatencyNow,
    ToggleFolderCollapsed(String),
    MoveProfileToFolder {
        profile_id: ProfileId,
        folder: Option<String>,
    },
    OpenMoveToFolderModal(Arc<SshProfile>),
    SelectMoveToFolderTarget(Option<String>),
    ConfirmMoveToFolder,
    CloseMoveToFolder,
}

/// Editable draft state for the Add / Edit SSH Host modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEditorDraft {
    /// `None` when creating a new profile; `Some(profile_id)` when editing an existing saved host.
    pub editing_profile_id: Option<ProfileId>,
    pub name: String,
    pub hostname: String,
    pub port: String,
    pub username: String,
    pub group: String,
    pub auth: HostAuthChoice,
    pub identity_file: String,
    pub hardware_key_resident: bool,
    pub agent_choice: HostAgentChoice,
    pub custom_agent_path: String,
    pub proxy_choice: HostProxyChoice,
    pub proxy_host: String,
    pub proxy_port: String,
    pub proxy_username: String,
    pub proxy_password: String,
    pub proxy_password_visible: bool,
    pub has_saved_proxy_password: bool,
    pub clear_saved_proxy_password: bool,
    pub env_choice: HostEnvironmentChoice,
    pub env_custom_label: String,
    pub env_custom_color: String,
    pub env_watermark: String,
    pub appearance: AppearanceEditorDraft,
    pub favorite: bool,
    pub color_tag: Option<String>,
    pub jump_host: String,
    pub proxy_command: String,
    pub certificate_files: String,
    pub forward_agent: bool,
    pub forward_x11: bool,
    pub forward_x11_trusted: bool,
    pub set_env: String,
    pub send_env: String,
    pub gssapi_authentication: bool,
    pub gssapi_delegate_credentials: bool,
    pub legacy_compatibility: bool,
    pub totp_enabled: bool,
    pub totp_secret_input: String,
    pub totp_secret_visible: bool,
    pub has_saved_totp_secret: bool,
    pub clear_saved_totp_secret: bool,
    pub totp_digits: u32,
    pub totp_period_secs: String,
    pub totp_algorithm: TotpAlgorithm,
    pub totp_prompt_regex: String,
    pub totp_issuer: Option<String>,
    pub totp_account: Option<String>,
    pub remote_shell_integration: RemoteShellIntegrationMode,
    pub startup_command: String,
    pub secret_input: String,
    pub secret_visible: bool,
    pub has_saved_secret: bool,
    pub clear_saved_secret: bool,
    pub sync_with_ssh_config: bool,
    pub original_ssh_alias: Option<String>,
    pub ssh_config_file: Option<PathBuf>,
    // Preserved non-edited profile fields so round-tripping through the Host Editor is lossless.
    pub preserved_identity_files: Vec<PathBuf>,
    pub preserved_forward_x11_timeout: Option<u64>,
    pub preserved_strict_host_key_checking: StrictHostKeyChecking,
    pub preserved_user_known_hosts_files: Option<Vec<PathBuf>>,
    pub preserved_global_known_hosts_files: Option<Vec<PathBuf>>,
    pub preserved_host_key_alias: Option<String>,
    pub preserved_connect_timeout_secs: Option<u64>,
    pub preserved_connection_attempts: Option<u8>,
    pub preserved_remote_command: Option<String>,
    pub preserved_request_tty: RequestTty,
    pub preserved_add_keys_to_agent: AddKeysToAgent,
    pub preserved_ciphers: Option<String>,
    pub preserved_kex_algorithms: Option<String>,
    pub preserved_host_key_algorithms: Option<String>,
    pub preserved_macs: Option<String>,
    pub preserved_pubkey_accepted_algorithms: Option<String>,
    pub preserved_ssh_tag: Option<String>,
    pub preserved_term: Option<String>,
    pub preserved_keepalive_interval_secs: Option<u64>,
    pub preserved_keepalive_max: Option<usize>,
    pub preserved_reconnect: Option<ReconnectPolicy>,
    pub preserved_tunnels: Vec<TunnelConfig>,
    pub preserved_tags: Vec<String>,
    pub preserved_notes: Option<String>,
    pub validation_error: Option<String>,
}

impl Default for HostEditorDraft {
    fn default() -> Self {
        Self::new_blank()
    }
}

impl HostEditorDraft {
    pub fn new_blank() -> Self {
        let default_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        Self {
            editing_profile_id: None,
            name: String::new(),
            hostname: String::new(),
            port: "22".to_string(),
            username: default_user,
            group: String::new(),
            auth: HostAuthChoice::Agent,
            identity_file: "~/.ssh/id_ed25519".to_string(),
            hardware_key_resident: false,
            agent_choice: HostAgentChoice::Auto,
            custom_agent_path: String::new(),
            proxy_choice: HostProxyChoice::None,
            proxy_host: String::new(),
            proxy_port: "1080".to_string(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_password_visible: false,
            has_saved_proxy_password: false,
            clear_saved_proxy_password: false,
            env_choice: HostEnvironmentChoice::None,
            env_custom_label: String::new(),
            env_custom_color: String::new(),
            env_watermark: String::new(),
            appearance: AppearanceEditorDraft::default(),
            favorite: false,
            color_tag: None,
            jump_host: String::new(),
            proxy_command: String::new(),
            certificate_files: String::new(),
            forward_agent: false,
            forward_x11: false,
            forward_x11_trusted: false,
            set_env: String::new(),
            send_env: String::new(),
            gssapi_authentication: false,
            gssapi_delegate_credentials: false,
            legacy_compatibility: false,
            totp_enabled: false,
            totp_secret_input: String::new(),
            totp_secret_visible: false,
            has_saved_totp_secret: false,
            clear_saved_totp_secret: false,
            totp_digits: 6,
            totp_period_secs: "30".to_string(),
            totp_algorithm: TotpAlgorithm::Sha1,
            totp_prompt_regex: String::new(),
            totp_issuer: None,
            totp_account: None,
            remote_shell_integration: RemoteShellIntegrationMode::Off,
            startup_command: String::new(),
            secret_input: String::new(),
            secret_visible: false,
            has_saved_secret: false,
            clear_saved_secret: false,
            // Kept `false` by default so unit tests calling `open_new_host()` without an
            // override path never touch the user's real `~/.ssh/config`.
            sync_with_ssh_config: false,
            original_ssh_alias: None,
            ssh_config_file: None,
            preserved_identity_files: Vec::new(),
            preserved_forward_x11_timeout: None,
            preserved_strict_host_key_checking: StrictHostKeyChecking::Ask,
            preserved_user_known_hosts_files: None,
            preserved_global_known_hosts_files: None,
            preserved_host_key_alias: None,
            preserved_connect_timeout_secs: None,
            preserved_connection_attempts: None,
            preserved_remote_command: None,
            preserved_request_tty: RequestTty::Auto,
            preserved_add_keys_to_agent: AddKeysToAgent::No,
            preserved_ciphers: None,
            preserved_kex_algorithms: None,
            preserved_host_key_algorithms: None,
            preserved_macs: None,
            preserved_pubkey_accepted_algorithms: None,
            preserved_ssh_tag: None,
            preserved_term: None,
            preserved_keepalive_interval_secs: Some(30),
            preserved_keepalive_max: None,
            preserved_reconnect: None,
            preserved_tunnels: Vec::new(),
            preserved_tags: Vec::new(),
            preserved_notes: None,
            validation_error: None,
        }
    }

    /// Populates a draft from an existing saved or imported `~/.ssh/config` profile.
    ///
    /// Imported profiles open as a clone (`editing_profile_id = None`) so saving stores a new
    /// Pawsh-managed profile without modifying `~/.ssh/config`.
    pub fn from_profile(profile: &SshProfile) -> Self {
        let is_editable_saved = profile.source == SshProfileSource::UserSaved;
        let (auth, identity_file, hardware_key_resident) = match &profile.auth {
            SshAuthMethod::PrivateKey { path, .. } => (
                HostAuthChoice::PrivateKey,
                path.to_string_lossy().to_string(),
                false,
            ),
            SshAuthMethod::HardwareKey { key_path, resident } => (
                HostAuthChoice::HardwareKey,
                key_path
                    .as_ref()
                    .map_or_default(|p| p.to_string_lossy().to_string()),
                *resident,
            ),
            SshAuthMethod::Password | SshAuthMethod::KeyboardInteractive => (
                HostAuthChoice::Password,
                profile.identity_file.as_ref().map_or_else(
                    || "~/.ssh/id_ed25519".to_string(),
                    |p| p.to_string_lossy().to_string(),
                ),
                false,
            ),
            SshAuthMethod::Agent | SshAuthMethod::Auto => {
                if let Some(id_path) = &profile.identity_file {
                    (
                        HostAuthChoice::PrivateKey,
                        id_path.to_string_lossy().to_string(),
                        false,
                    )
                } else {
                    (
                        HostAuthChoice::Agent,
                        "~/.ssh/id_ed25519".to_string(),
                        false,
                    )
                }
            }
        };

        let (agent_choice, custom_agent_path) = match &profile.agent {
            SshAgentPreference::Auto => (HostAgentChoice::Auto, String::new()),
            SshAgentPreference::System => (HostAgentChoice::System, String::new()),
            SshAgentPreference::OnePassword => (HostAgentChoice::OnePassword, String::new()),
            SshAgentPreference::CustomPath { path } => (
                HostAgentChoice::CustomPath,
                path.to_string_lossy().to_string(),
            ),
            SshAgentPreference::Disabled => (HostAgentChoice::Disabled, String::new()),
        };

        let (proxy_choice, proxy_host, proxy_port, proxy_username) = match &profile.proxy {
            None => (
                HostProxyChoice::None,
                String::new(),
                "1080".to_string(),
                String::new(),
            ),
            Some(proxy) => (
                match proxy.kind {
                    ProxyKind::HttpConnect => HostProxyChoice::HttpConnect,
                    ProxyKind::Socks5 => HostProxyChoice::Socks5,
                },
                proxy.host.clone(),
                proxy.port.to_string(),
                proxy.username.clone().unwrap_or_default(),
            ),
        };

        let (env_choice, env_custom_label, env_custom_color, env_watermark) =
            match profile.environment.as_ref().filter(|e| e.enabled) {
                None => (
                    HostEnvironmentChoice::None,
                    String::new(),
                    String::new(),
                    String::new(),
                ),
                Some(env) => {
                    let choice = match &env.preset {
                        EnvironmentPreset::Production => HostEnvironmentChoice::Production,
                        EnvironmentPreset::Staging => HostEnvironmentChoice::Staging,
                        EnvironmentPreset::Development => HostEnvironmentChoice::Development,
                        EnvironmentPreset::Testing => HostEnvironmentChoice::Testing,
                        EnvironmentPreset::Sandbox => HostEnvironmentChoice::Sandbox,
                        EnvironmentPreset::Custom(_) => HostEnvironmentChoice::Custom,
                    };
                    let custom_lbl = match &env.preset {
                        EnvironmentPreset::Custom(name) => name.clone(),
                        _ => env.label.clone().unwrap_or_default(),
                    };
                    (
                        choice,
                        custom_lbl,
                        env.top_bar_color.clone().unwrap_or_default(),
                        env.watermark_text.clone().unwrap_or_default(),
                    )
                }
            };

        Self {
            editing_profile_id: is_editable_saved.then(|| profile.id.clone()),
            name: profile.name.clone(),
            hostname: profile.host.clone(),
            port: profile.port.to_string(),
            username: profile.username.clone(),
            group: profile.group.clone().unwrap_or_default(),
            auth,
            identity_file,
            hardware_key_resident,
            agent_choice,
            custom_agent_path,
            proxy_choice,
            proxy_host,
            proxy_port,
            proxy_username,
            proxy_password: String::new(),
            proxy_password_visible: false,
            has_saved_proxy_password: false,
            clear_saved_proxy_password: false,
            env_choice,
            env_custom_label,
            env_custom_color,
            env_watermark,
            appearance: AppearanceEditorDraft::from_overrides(
                profile.appearance.as_ref(),
                profile.appearance.as_ref().is_some_and(|ov| !ov.is_empty()),
            ),
            favorite: profile.favorite,
            color_tag: profile.color_tag.clone(),
            jump_host: profile.jump_host.clone().unwrap_or_default(),
            proxy_command: profile.proxy_command.clone().unwrap_or_default(),
            certificate_files: format_certificate_files(&profile.certificate_files),
            forward_agent: profile.forward_agent,
            forward_x11: profile.forward_x11,
            forward_x11_trusted: profile.forward_x11_trusted,
            set_env: format_set_env(&profile.set_env),
            send_env: format_send_env(&profile.send_env),
            gssapi_authentication: profile.gssapi_authentication,
            gssapi_delegate_credentials: profile.gssapi_delegate_credentials,
            legacy_compatibility: profile.legacy_compatibility,
            totp_enabled: profile.totp.as_ref().is_some_and(|t| t.enabled),
            totp_secret_input: String::new(),
            totp_secret_visible: false,
            has_saved_totp_secret: false,
            clear_saved_totp_secret: false,
            totp_digits: profile
                .totp
                .as_ref()
                .map_or(6, TotpConfig::normalized_digits),
            totp_period_secs: profile
                .totp
                .as_ref()
                .map_or(30, TotpConfig::normalized_period_secs)
                .to_string(),
            totp_algorithm: profile
                .totp
                .as_ref()
                .map_or(TotpAlgorithm::Sha1, |t| t.algorithm),
            totp_prompt_regex: profile
                .totp
                .as_ref()
                .and_then(|t| t.prompt_regex.clone())
                .unwrap_or_default(),
            totp_issuer: profile.totp.as_ref().and_then(|t| t.issuer.clone()),
            totp_account: profile.totp.as_ref().and_then(|t| t.account.clone()),
            remote_shell_integration: profile.remote_shell_integration,
            startup_command: profile.startup_command.clone().unwrap_or_default(),
            secret_input: String::new(),
            secret_visible: false,
            has_saved_secret: false,
            clear_saved_secret: false,
            sync_with_ssh_config: profile.sync_with_ssh_config,
            original_ssh_alias: profile.ssh_config_alias.clone(),
            ssh_config_file: profile.ssh_config_file.clone(),
            preserved_identity_files: profile.identity_files.clone(),
            preserved_forward_x11_timeout: profile.forward_x11_timeout,
            preserved_strict_host_key_checking: profile.strict_host_key_checking,
            preserved_user_known_hosts_files: profile.user_known_hosts_files.clone(),
            preserved_global_known_hosts_files: profile.global_known_hosts_files.clone(),
            preserved_host_key_alias: profile.host_key_alias.clone(),
            preserved_connect_timeout_secs: profile.connect_timeout_secs,
            preserved_connection_attempts: profile.connection_attempts,
            preserved_remote_command: profile.remote_command.clone(),
            preserved_request_tty: profile.request_tty,
            preserved_add_keys_to_agent: profile.add_keys_to_agent,
            preserved_ciphers: profile.ciphers.clone(),
            preserved_kex_algorithms: profile.kex_algorithms.clone(),
            preserved_host_key_algorithms: profile.host_key_algorithms.clone(),
            preserved_macs: profile.macs.clone(),
            preserved_pubkey_accepted_algorithms: profile.pubkey_accepted_algorithms.clone(),
            preserved_ssh_tag: profile.ssh_tag.clone(),
            preserved_term: profile.term.clone(),
            preserved_keepalive_interval_secs: profile.keepalive_interval_secs,
            preserved_keepalive_max: profile.keepalive_max,
            preserved_reconnect: profile.reconnect,
            preserved_tunnels: profile.tunnels.clone(),
            preserved_tags: profile.tags.clone(),
            preserved_notes: profile.notes.clone(),
            validation_error: None,
        }
    }

    /// Wipes any typed secrets (host password / key passphrase / proxy password / TOTP secret) from memory.
    pub fn zeroize_secret(&mut self) {
        self.secret_input.zeroize();
        self.secret_input.shrink_to_fit();
        self.secret_visible = false;
        self.proxy_password.zeroize();
        self.proxy_password.shrink_to_fit();
        self.proxy_password_visible = false;
        self.totp_secret_input.zeroize();
        self.totp_secret_input.shrink_to_fit();
        self.totp_secret_visible = false;
    }

    /// Returns a normalized [`TotpConfig`] reflecting the draft's current TOTP fields for live preview.
    pub fn totp_preview_config(&self) -> TotpConfig {
        let period = self
            .totp_period_secs
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|p| (MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(p))
            .unwrap_or(30);
        TotpConfig {
            enabled: self.totp_enabled,
            digits: if self.totp_digits == 8 { 8 } else { 6 },
            period_secs: period,
            algorithm: self.totp_algorithm,
            prompt_regex: {
                let re = self.totp_prompt_regex.trim();
                (!re.is_empty()).then(|| re.to_string())
            },
            issuer: self.totp_issuer.clone(),
            account: self.totp_account.clone(),
        }
    }

    /// Returns the OS keychain key for this draft's TOTP secret when editing an existing saved host.
    pub fn active_totp_credential_key(&self) -> Option<CredentialKey> {
        self.editing_profile_id.as_ref().map(totp_credential_key)
    }

    /// Computes any pending OS keychain mutation for this host's TOTP secret.
    ///
    /// Secrets are stored EXCLUSIVELY in the OS keychain and NEVER serialized to `config.toml`.
    pub fn pending_totp_credential_action(
        &self,
        profile: &SshProfile,
    ) -> Option<HostCredentialEdit> {
        let key = totp_credential_key(&profile.id);
        let raw = self.totp_secret_input.trim();
        if !raw.is_empty() {
            let parsed = parse_totp_input(raw).ok()?;
            Some(HostCredentialEdit::Store {
                key,
                secret: parsed.secret_base32,
            })
        } else if self.clear_saved_totp_secret {
            Some(HostCredentialEdit::Delete { key })
        } else {
            None
        }
    }

    /// Applies an edit or paste into the TOTP secret field, automatically extracting digits,
    /// period, algorithm, issuer, and account when an `otpauth://totp/...` URI is supplied.
    pub fn apply_totp_secret_input(&mut self, value: String) {
        if let Ok(parsed) = parse_totp_input(&value)
            && parsed.from_otpauth_uri
        {
            self.totp_enabled = true;
            self.totp_digits = parsed.config.digits;
            self.totp_period_secs = parsed.config.period_secs.to_string();
            self.totp_algorithm = parsed.config.algorithm;
            self.totp_issuer = parsed.config.issuer;
            self.totp_account = parsed.config.account;
            self.totp_secret_input = parsed.secret_base32.expose().to_string();
            self.clear_saved_totp_secret = false;
            return;
        }
        self.totp_secret_input = value;
        if !self.totp_secret_input.trim().is_empty() {
            self.clear_saved_totp_secret = false;
        }
    }

    /// Returns the OS credential key matching the draft's current auth mode, if applicable.
    pub fn active_credential_key(&self) -> Option<CredentialKey> {
        match self.auth {
            HostAuthChoice::Agent | HostAuthChoice::HardwareKey => None,
            HostAuthChoice::Password => {
                let host = self.hostname.trim();
                let user = self.username.trim();
                if host.is_empty() || user.is_empty() {
                    return None;
                }
                let port = self
                    .port
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p >= 1)
                    .unwrap_or(22);
                Some(CredentialKey::password(host, port, user))
            }
            HostAuthChoice::PrivateKey => {
                let path = self.identity_file.trim();
                if path.is_empty() {
                    return None;
                }
                Some(CredentialKey::key_passphrase(Path::new(path)))
            }
        }
    }

    /// Returns the OS credential key matching the draft's configured proxy credentials, if any.
    pub fn active_proxy_credential_key(&self) -> Option<CredentialKey> {
        if self.proxy_choice == HostProxyChoice::None {
            return None;
        }
        let host = self.proxy_host.trim();
        let user = self.proxy_username.trim();
        if host.is_empty() || user.is_empty() {
            return None;
        }
        let default_port = if self.proxy_choice == HostProxyChoice::HttpConnect {
            8080
        } else {
            1080
        };
        let port = self
            .proxy_port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p >= 1)
            .unwrap_or(default_port);
        Some(CredentialKey::proxy_password(host, port, user))
    }

    /// Computes any pending OS credential store mutation when saving this host draft.
    ///
    /// Leaves existing stored secrets untouched when the secret input is empty and
    /// `clear_saved_secret` is `false`.
    pub fn pending_credential_action(&self, profile: &SshProfile) -> Option<HostCredentialEdit> {
        let key = match self.auth {
            HostAuthChoice::Agent | HostAuthChoice::HardwareKey => return None,
            HostAuthChoice::Password => {
                CredentialKey::password(&profile.host, profile.port, &profile.username)
            }
            HostAuthChoice::PrivateKey => {
                let path = profile.identity_file.as_deref()?;
                CredentialKey::key_passphrase(path)
            }
        };

        if !self.secret_input.is_empty() {
            Some(HostCredentialEdit::Store {
                key,
                secret: SecretString::new(self.secret_input.clone()),
            })
        } else if self.clear_saved_secret {
            Some(HostCredentialEdit::Delete { key })
        } else {
            None
        }
    }

    /// Computes any pending OS vault mutation for the draft's proxy password.
    pub fn pending_proxy_credential_action(
        &self,
        profile: &SshProfile,
    ) -> Option<HostCredentialEdit> {
        let proxy = profile.proxy.as_ref()?;
        let user = proxy.username.as_deref().filter(|u| !u.trim().is_empty())?;
        let key = CredentialKey::proxy_password(&proxy.host, proxy.port, user);
        if !self.proxy_password.is_empty() {
            Some(HostCredentialEdit::Store {
                key,
                secret: SecretString::new(self.proxy_password.clone()),
            })
        } else if self.clear_saved_proxy_password {
            Some(HostCredentialEdit::Delete { key })
        } else {
            None
        }
    }

    pub fn field_value(&self, field: HostDraftField) -> &str {
        match field {
            HostDraftField::Name => &self.name,
            HostDraftField::Hostname => &self.hostname,
            HostDraftField::Port => &self.port,
            HostDraftField::Username => &self.username,
            HostDraftField::Group => &self.group,
            HostDraftField::IdentityFile => &self.identity_file,
            HostDraftField::JumpHost => &self.jump_host,
            HostDraftField::ProxyCommand => &self.proxy_command,
            HostDraftField::StartupCommand => &self.startup_command,
            HostDraftField::Secret => &self.secret_input,
            HostDraftField::CustomAgentPath => &self.custom_agent_path,
            HostDraftField::ProxyHost => &self.proxy_host,
            HostDraftField::ProxyPort => &self.proxy_port,
            HostDraftField::ProxyUsername => &self.proxy_username,
            HostDraftField::ProxyPassword => &self.proxy_password,
            HostDraftField::EnvCustomLabel => &self.env_custom_label,
            HostDraftField::EnvCustomColor => &self.env_custom_color,
            HostDraftField::EnvWatermark => &self.env_watermark,
            HostDraftField::CertificateFiles => &self.certificate_files,
            HostDraftField::SetEnv => &self.set_env,
            HostDraftField::SendEnv => &self.send_env,
            HostDraftField::AppearanceFontFamily => self.appearance.font_family.text(),
            HostDraftField::AppearanceBackgroundImage => self.appearance.background_image.text(),
            HostDraftField::TotpSecret => &self.totp_secret_input,
            HostDraftField::TotpPeriod => &self.totp_period_secs,
            HostDraftField::TotpPromptRegex => &self.totp_prompt_regex,
        }
    }

    pub fn set_field_value(&mut self, field: HostDraftField, value: String) {
        match field {
            HostDraftField::Name => self.name = value,
            HostDraftField::Hostname => self.hostname = value,
            HostDraftField::Port => self.port = value,
            HostDraftField::Username => self.username = value,
            HostDraftField::Group => self.group = value,
            HostDraftField::IdentityFile => self.identity_file = value,
            HostDraftField::JumpHost => self.jump_host = value,
            HostDraftField::ProxyCommand => self.proxy_command = value,
            HostDraftField::StartupCommand => self.startup_command = value,
            HostDraftField::Secret => self.secret_input = value,
            HostDraftField::CustomAgentPath => self.custom_agent_path = value,
            HostDraftField::ProxyHost => self.proxy_host = value,
            HostDraftField::ProxyPort => self.proxy_port = value,
            HostDraftField::ProxyUsername => self.proxy_username = value,
            HostDraftField::ProxyPassword => self.proxy_password = value,
            HostDraftField::EnvCustomLabel => self.env_custom_label = value,
            HostDraftField::EnvCustomColor => self.env_custom_color = value,
            HostDraftField::EnvWatermark => self.env_watermark = value,
            HostDraftField::CertificateFiles => self.certificate_files = value,
            HostDraftField::SetEnv => self.set_env = value,
            HostDraftField::SendEnv => self.send_env = value,
            HostDraftField::AppearanceFontFamily => self.appearance.font_family.set_text(value),
            HostDraftField::AppearanceBackgroundImage => {
                self.appearance.background_image.set_text(value);
            }
            HostDraftField::TotpSecret => self.apply_totp_secret_input(value),
            HostDraftField::TotpPeriod => self.totp_period_secs = value,
            HostDraftField::TotpPromptRegex => self.totp_prompt_regex = value,
        }
    }

    pub fn ordered_fields(&self) -> Vec<HostDraftField> {
        let mut fields = vec![
            HostDraftField::Name,
            HostDraftField::Hostname,
            HostDraftField::Port,
            HostDraftField::Username,
            HostDraftField::Group,
        ];
        if matches!(
            self.auth,
            HostAuthChoice::PrivateKey | HostAuthChoice::HardwareKey
        ) {
            fields.push(HostDraftField::IdentityFile);
        }
        if matches!(
            self.auth,
            HostAuthChoice::PrivateKey | HostAuthChoice::Password
        ) {
            fields.push(HostDraftField::Secret);
        }
        if self.agent_choice == HostAgentChoice::CustomPath {
            fields.push(HostDraftField::CustomAgentPath);
        }
        fields.push(HostDraftField::JumpHost);
        fields.push(HostDraftField::ProxyCommand);
        if self.proxy_choice != HostProxyChoice::None {
            fields.push(HostDraftField::ProxyHost);
            fields.push(HostDraftField::ProxyPort);
            fields.push(HostDraftField::ProxyUsername);
            fields.push(HostDraftField::ProxyPassword);
        }
        fields.push(HostDraftField::CertificateFiles);
        fields.push(HostDraftField::SetEnv);
        fields.push(HostDraftField::SendEnv);
        if self.totp_enabled {
            fields.push(HostDraftField::TotpSecret);
            fields.push(HostDraftField::TotpPeriod);
            fields.push(HostDraftField::TotpPromptRegex);
        }
        if self.env_choice != HostEnvironmentChoice::None {
            if self.env_choice == HostEnvironmentChoice::Custom {
                fields.push(HostDraftField::EnvCustomLabel);
            }
            fields.push(HostDraftField::EnvCustomColor);
            fields.push(HostDraftField::EnvWatermark);
        }
        if self.appearance.expanded {
            fields.push(HostDraftField::AppearanceFontFamily);
            fields.push(HostDraftField::AppearanceBackgroundImage);
        }
        fields.push(HostDraftField::StartupCommand);
        fields
    }

    /// Identifies the first invalid draft field so the Host Editor can highlight it directly.
    pub fn invalid_field(&self) -> Option<HostDraftField> {
        let hostname = self.hostname.trim();
        if hostname.is_empty() || hostname.chars().any(char::is_whitespace) {
            return Some(HostDraftField::Hostname);
        }
        if self.username.trim().is_empty() {
            return Some(HostDraftField::Username);
        }
        let port_str = self.port.trim();
        if !port_str.is_empty() && port_str.parse::<u16>().ok().is_none_or(|p| p < 1) {
            return Some(HostDraftField::Port);
        }
        if self.auth == HostAuthChoice::PrivateKey && self.identity_file.trim().is_empty() {
            return Some(HostDraftField::IdentityFile);
        }
        if self.agent_choice == HostAgentChoice::CustomPath
            && self.custom_agent_path.trim().is_empty()
        {
            return Some(HostDraftField::CustomAgentPath);
        }
        if self.proxy_command.chars().any(char::is_control) {
            return Some(HostDraftField::ProxyCommand);
        }
        if self.proxy_choice != HostProxyChoice::None {
            let p_host = self.proxy_host.trim();
            if p_host.is_empty() || p_host.chars().any(char::is_whitespace) {
                return Some(HostDraftField::ProxyHost);
            }
            let p_port_str = self.proxy_port.trim();
            if !p_port_str.is_empty() && p_port_str.parse::<u16>().ok().is_none_or(|p| p < 1) {
                return Some(HostDraftField::ProxyPort);
            }
        }
        if parse_set_env(&self.set_env).is_err() {
            return Some(HostDraftField::SetEnv);
        }
        if self.env_choice == HostEnvironmentChoice::Custom
            && self.env_custom_label.trim().is_empty()
        {
            return Some(HostDraftField::EnvCustomLabel);
        }
        if self.totp_enabled {
            if !self.totp_secret_input.trim().is_empty()
                && parse_totp_input(&self.totp_secret_input).is_err()
            {
                return Some(HostDraftField::TotpSecret);
            }
            let p = self.totp_period_secs.trim();
            if !p.is_empty()
                && p.parse::<u64>()
                    .ok()
                    .is_none_or(|v| !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&v))
            {
                return Some(HostDraftField::TotpPeriod);
            }
            let re = self.totp_prompt_regex.trim();
            if !re.is_empty() && compile_prompt_regex(re).is_err() {
                return Some(HostDraftField::TotpPromptRegex);
            }
        }
        None
    }

    /// Validates draft fields and produces a complete [`SshProfile`] ready to persist.
    pub fn validate_and_build(&self) -> Result<SshProfile, String> {
        let hostname = self.hostname.trim();
        if hostname.is_empty() {
            return Err(localize(SshKey::EditorErrHostnameRequired));
        }
        if hostname.chars().any(char::is_whitespace) {
            return Err(localize(SshKey::EditorErrHostnameWhitespace));
        }

        let username = self.username.trim();
        if username.is_empty() {
            return Err(localize(SshKey::EditorErrUsernameRequired));
        }

        let port_str = self.port.trim();
        let port: u16 = if port_str.is_empty() {
            22
        } else {
            port_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| localize(SshKey::EditorErrPortRange))?
        };

        let (auth, identity_file) = match self.auth {
            HostAuthChoice::Agent => (SshAuthMethod::Agent, None),
            HostAuthChoice::Password => (SshAuthMethod::Password, None),
            HostAuthChoice::PrivateKey => {
                let raw_path = self.identity_file.trim();
                if raw_path.is_empty() {
                    return Err(localize(SshKey::EditorErrIdentityRequired));
                }
                let path = PathBuf::from(raw_path);
                (
                    SshAuthMethod::PrivateKey {
                        path: path.clone(),
                        passphrase_protected: false,
                    },
                    Some(path),
                )
            }
            HostAuthChoice::HardwareKey => {
                let raw_path = self.identity_file.trim();
                let key_path = (!raw_path.is_empty()).then(|| PathBuf::from(raw_path));
                (
                    SshAuthMethod::HardwareKey {
                        key_path: key_path.clone(),
                        resident: self.hardware_key_resident,
                    },
                    key_path,
                )
            }
        };

        let agent = match self.agent_choice {
            HostAgentChoice::Auto => SshAgentPreference::Auto,
            HostAgentChoice::System => SshAgentPreference::System,
            HostAgentChoice::OnePassword => SshAgentPreference::OnePassword,
            HostAgentChoice::Disabled => SshAgentPreference::Disabled,
            HostAgentChoice::CustomPath => {
                let p = self.custom_agent_path.trim();
                if p.is_empty() {
                    return Err(localize(SshKey::EditorErrCustomAgentRequired));
                }
                SshAgentPreference::CustomPath {
                    path: PathBuf::from(p),
                }
            }
        };

        let proxy = match self.proxy_choice {
            HostProxyChoice::None => None,
            HostProxyChoice::HttpConnect | HostProxyChoice::Socks5 => {
                let p_host = self.proxy_host.trim();
                if p_host.is_empty() {
                    return Err(localize(SshKey::EditorErrProxyHostRequired));
                }
                if p_host.chars().any(char::is_whitespace) {
                    return Err(localize(SshKey::EditorErrProxyHostWhitespace));
                }
                let default_port = if self.proxy_choice == HostProxyChoice::HttpConnect {
                    8080
                } else {
                    1080
                };
                let p_port_str = self.proxy_port.trim();
                let p_port = if p_port_str.is_empty() {
                    default_port
                } else {
                    p_port_str
                        .parse::<u16>()
                        .ok()
                        .filter(|&p| p >= 1)
                        .ok_or_else(|| localize(SshKey::EditorErrProxyPortRange))?
                };
                let p_user = {
                    let u = self.proxy_username.trim();
                    (!u.is_empty()).then(|| u.to_string())
                };
                let auth_required = p_user.is_some()
                    && (!self.proxy_password.is_empty()
                        || (self.has_saved_proxy_password && !self.clear_saved_proxy_password));
                Some(ProxyConfig {
                    kind: if self.proxy_choice == HostProxyChoice::HttpConnect {
                        ProxyKind::HttpConnect
                    } else {
                        ProxyKind::Socks5
                    },
                    host: p_host.to_string(),
                    port: p_port,
                    username: p_user,
                    auth_required,
                })
            }
        };

        let environment = match self.env_choice {
            HostEnvironmentChoice::None => None,
            other => {
                let preset = match other {
                    HostEnvironmentChoice::Production => EnvironmentPreset::Production,
                    HostEnvironmentChoice::Staging => EnvironmentPreset::Staging,
                    HostEnvironmentChoice::Development => EnvironmentPreset::Development,
                    HostEnvironmentChoice::Testing => EnvironmentPreset::Testing,
                    HostEnvironmentChoice::Sandbox => EnvironmentPreset::Sandbox,
                    HostEnvironmentChoice::Custom => {
                        let lbl = self.env_custom_label.trim();
                        if lbl.is_empty() {
                            return Err(localize(SshKey::EditorErrEnvLabelRequired));
                        }
                        EnvironmentPreset::Custom(lbl.to_string())
                    }
                    HostEnvironmentChoice::None => unreachable!(),
                };
                let mut tag = SshEnvironmentTag::from_preset(preset);
                let c_color = self.env_custom_color.trim();
                if !c_color.is_empty() {
                    tag.top_bar_color = Some(c_color.to_string());
                    tag.border_accent_color = Some(c_color.to_string());
                }
                let wm = self.env_watermark.trim();
                if !wm.is_empty() {
                    tag.watermark_text = Some(wm.to_string());
                }
                Some(tag)
            }
        };

        let proxy_command = {
            if self.proxy_command.chars().any(char::is_control) {
                return Err(localize(SshKey::EditorErrProxyCommandInvalid));
            }
            let trimmed = self.proxy_command.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };

        let certificate_files = parse_certificate_files(&self.certificate_files);
        let set_env = parse_set_env(&self.set_env)?;
        let send_env = parse_send_env(&self.send_env);

        let totp = if self.totp_enabled {
            let mut digits = if self.totp_digits == 8 { 8 } else { 6 };
            let mut algorithm = self.totp_algorithm;
            let mut issuer = self.totp_issuer.clone();
            let mut account = self.totp_account.clone();
            let mut period_secs = {
                let p = self.totp_period_secs.trim();
                if p.is_empty() {
                    30
                } else {
                    p.parse::<u64>()
                        .ok()
                        .filter(|v| (MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(v))
                        .ok_or_else(|| localize(SshKey::EditorErrTotpPeriodRange))?
                }
            };
            if !self.totp_secret_input.trim().is_empty() {
                let parsed = parse_totp_input(&self.totp_secret_input)
                    .map_err(|_| localize(SshKey::EditorErrTotpSecretInvalid))?;
                if parsed.from_otpauth_uri {
                    digits = parsed.config.digits;
                    period_secs = parsed.config.period_secs;
                    algorithm = parsed.config.algorithm;
                    issuer = parsed.config.issuer;
                    account = parsed.config.account;
                }
            }
            let prompt_regex = {
                let re = self.totp_prompt_regex.trim();
                if re.is_empty() {
                    None
                } else {
                    compile_prompt_regex(re)
                        .map_err(|_| localize(SshKey::EditorErrTotpRegexInvalid))?;
                    Some(re.to_string())
                }
            };
            Some(TotpConfig {
                enabled: true,
                digits,
                period_secs,
                algorithm,
                prompt_regex,
                issuer,
                account,
            })
        } else {
            None
        };

        let display_name = {
            let n = self.name.trim();
            if n.is_empty() {
                if port == 22 {
                    format!("{username}@{hostname}")
                } else {
                    format!("{username}@{hostname}:{port}")
                }
            } else {
                n.to_string()
            }
        };

        let mut profile = SshProfile::new(display_name, hostname, username);
        if let Some(existing_id) = &self.editing_profile_id {
            profile.id = existing_id.clone();
        }
        profile.port = port;
        profile.auth = auth;
        profile.identity_file = identity_file;
        profile
            .identity_files
            .clone_from(&self.preserved_identity_files);
        profile.agent = agent;
        profile.proxy = proxy;
        profile.proxy_command = proxy_command;
        profile.certificate_files = certificate_files;
        profile.forward_agent = self.forward_agent;
        profile.forward_x11 = self.forward_x11;
        profile.forward_x11_trusted = self.forward_x11_trusted;
        profile.set_env = set_env;
        profile.send_env = send_env;
        profile.gssapi_authentication = self.gssapi_authentication;
        profile.gssapi_delegate_credentials =
            self.gssapi_authentication && self.gssapi_delegate_credentials;
        profile.legacy_compatibility = self.legacy_compatibility;
        profile.totp = totp;
        profile.forward_x11_timeout = self.preserved_forward_x11_timeout;
        profile.strict_host_key_checking = self.preserved_strict_host_key_checking;
        profile
            .user_known_hosts_files
            .clone_from(&self.preserved_user_known_hosts_files);
        profile
            .global_known_hosts_files
            .clone_from(&self.preserved_global_known_hosts_files);
        profile
            .host_key_alias
            .clone_from(&self.preserved_host_key_alias);
        profile.connect_timeout_secs = self.preserved_connect_timeout_secs;
        profile.connection_attempts = self.preserved_connection_attempts;
        profile
            .remote_command
            .clone_from(&self.preserved_remote_command);
        profile.request_tty = self.preserved_request_tty;
        profile.add_keys_to_agent = self.preserved_add_keys_to_agent;
        profile.ciphers.clone_from(&self.preserved_ciphers);
        profile
            .kex_algorithms
            .clone_from(&self.preserved_kex_algorithms);
        profile
            .host_key_algorithms
            .clone_from(&self.preserved_host_key_algorithms);
        profile.macs.clone_from(&self.preserved_macs);
        profile
            .pubkey_accepted_algorithms
            .clone_from(&self.preserved_pubkey_accepted_algorithms);
        profile.ssh_tag.clone_from(&self.preserved_ssh_tag);
        profile.term.clone_from(&self.preserved_term);
        profile.keepalive_interval_secs = self.preserved_keepalive_interval_secs;
        profile.keepalive_max = self.preserved_keepalive_max;
        profile.reconnect = self.preserved_reconnect;
        profile.tunnels.clone_from(&self.preserved_tunnels);
        profile.tags.clone_from(&self.preserved_tags);
        profile.notes.clone_from(&self.preserved_notes);
        profile.environment = environment;
        profile.appearance = self.appearance.to_overrides();
        profile.group = normalize_folder_path(&self.group);
        profile.favorite = self.favorite;
        profile.color_tag.clone_from(&self.color_tag);
        profile.jump_host = {
            let j = self.jump_host.trim();
            if j.is_empty() {
                None
            } else {
                Some(j.to_string())
            }
        };
        profile.remote_shell_integration = self.remote_shell_integration;
        profile.startup_command = {
            let s = self.startup_command.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        };
        profile.source = SshProfileSource::UserSaved;
        profile.sync_with_ssh_config = self.sync_with_ssh_config;
        profile.ssh_config_file.clone_from(&self.ssh_config_file);
        if self.sync_with_ssh_config {
            let derived = pawsh_ssh::derive_ssh_config_alias(&profile.name, &profile.host);
            profile.ssh_config_alias = Some(derived);
        } else {
            profile.ssh_config_alias = None;
        }

        Ok(profile)
    }
}

/// Parses comma-, semicolon-, or newline-separated OpenSSH `CertificateFile` paths.
pub fn parse_certificate_files(raw: &str) -> Vec<PathBuf> {
    split_delimited_tokens(raw, &[',', ';', '\n', '\r'])
        .into_iter()
        .map(|s| {
            let clean = strip_matching_quotes(s.trim());
            PathBuf::from(clean)
        })
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

/// Formats OpenSSH `CertificateFile` paths for editing in [`HostEditorDraft`].
pub fn format_certificate_files(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| {
            let s = p.to_string_lossy();
            if s.contains(',') || s.contains(';') {
                format!("\"{s}\"")
            } else {
                s.into_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses OpenSSH `SetEnv` `KEY=VALUE` entries (comma-, semicolon-, newline-, or whitespace-separated
/// with quoted-value support).
pub fn parse_set_env(raw: &str) -> Result<Vec<(String, String)>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let chunks = split_delimited_tokens(trimmed, &[',', ';', '\n', '\r']);
    let mut entries = Vec::new();
    for chunk in chunks {
        let sub_tokens = split_space_separated_env_pairs(&chunk);
        for token in sub_tokens {
            let item = token.trim();
            if item.is_empty() {
                continue;
            }
            let Some((raw_key, raw_val)) = item.split_once('=') else {
                return Err(localize(SshKey::EditorErrSetEnvInvalid));
            };
            let key = raw_key.trim();
            if !is_valid_env_key(key) {
                return Err(localize(SshKey::EditorErrSetEnvInvalid));
            }
            let val = unquote_env_value(raw_val.trim());
            entries.push((key.to_string(), val));
        }
    }
    Ok(entries)
}

/// Formats OpenSSH `SetEnv` `(KEY, VALUE)` pairs for lossless round-trip editing.
pub fn format_set_env(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| {
            if v.chars()
                .any(|c| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''))
            {
                let escaped = v.replace('\\', "\\\\").replace('"', "\\\"");
                format!("{k}=\"{escaped}\"")
            } else {
                format!("{k}={v}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses OpenSSH `SendEnv` variable glob patterns (space-, comma-, semicolon-, or newline-separated,
/// preserving leading `-` negation patterns such as `-LC_ALL`).
pub fn parse_send_env(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Formats OpenSSH `SendEnv` patterns for editing in [`HostEditorDraft`].
pub fn format_send_env(patterns: &[String]) -> String {
    patterns.join(" ")
}

/// Returns concise OpenSSH parity feature badges for a profile (used in host details and sidebar).
pub fn profile_openssh_badges(profile: &SshProfile) -> Vec<String> {
    let mut badges = Vec::new();
    if profile
        .proxy_command
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        badges.push("ProxyCmd".to_string());
    }
    if !profile.certificate_files.is_empty() {
        badges.push("Cert".to_string());
    }
    if profile.forward_x11 {
        if profile.forward_x11_trusted {
            badges.push("X11*".to_string());
        } else {
            badges.push("X11".to_string());
        }
    } else if profile.forward_x11_trusted {
        badges.push("X11*".to_string());
    }
    if !profile.set_env.is_empty() || !profile.send_env.is_empty() {
        badges.push("Env".to_string());
    }
    if profile.gssapi_authentication {
        badges.push("GSSAPI".to_string());
    }
    if profile.totp.as_ref().is_some_and(|t| t.enabled) {
        badges.push("TOTP".to_string());
    }
    badges
}

/// Formats the sidebar subtitle (`user@host[:port]` plus concise active OpenSSH capability tags).
pub fn profile_sidebar_subtitle(profile: &SshProfile) -> String {
    let base = profile.display_address();
    let badges = profile_openssh_badges(profile);
    if badges.is_empty() {
        base
    } else {
        format!("{base} · {}", badges.join(" · "))
    }
}

fn is_valid_env_key(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn unquote_env_value(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\'
                && let Some(next) = chars.next()
            {
                out.push(next);
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].to_string();
    }
    raw.to_string()
}

fn split_delimited_tokens(input: &str, delimiters: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quote == Some('"') {
            current.push(ch);
            escaped = true;
            continue;
        }
        if let Some(q) = in_quote {
            current.push(ch);
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            current.push(ch);
            continue;
        }
        if delimiters.contains(&ch) {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

/// Splits space-separated `KEY=VAL KEY2=VAL2` chunks (matching OpenSSH `SetEnv` syntax) while
/// keeping quoted values with spaces (e.g. `MSG="hello world"`) intact.
fn split_space_separated_env_pairs(chunk: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    let mut escaped = false;

    for ch in chunk.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quote == Some('"') {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if let Some(q) = in_quote {
            cur.push(ch);
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            cur.push(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }

    // Only keep split tokens separate when every token contains `=`; otherwise treat the chunk as
    // a single entry so an unquoted value with spaces or a malformed single item isn't mis-split.
    if parts.len() > 1 && parts.iter().all(|p| p.contains('=')) {
        parts
    } else {
        vec![chunk.trim().to_string()]
    }
}

/// Cached filtered & sorted profile index table for [`crate::sidebar`].
///
/// Recomputes ONLY when `filter` text or `profiles_version` changes — never per GPUI frame —
/// and pre-allocates row hover group names once on rebuild so per-frame sidebar rendering
/// executes zero sorts, zero string lowercasing, and zero `SshProfile` clones.
#[derive(Clone, Debug, Default)]
pub struct SidebarFilterCache {
    cached_filter: String,
    cached_profiles_version: u64,
    saved_indices: Vec<usize>,
    imported_indices: Vec<usize>,
    saved_groups: Vec<SharedString>,
    imported_groups: Vec<SharedString>,
    initialized: bool,
}

impl SidebarFilterCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensures the cached index vectors match `(filter, profiles_version)`.
    ///
    /// Returns `true` if a recomputation occurred, or `false` on an O(1) cache hit.
    pub fn ensure_fresh(
        &mut self,
        filter: &str,
        profiles_version: u64,
        saved: &[Arc<SshProfile>],
        imported: &[Arc<SshProfile>],
    ) -> bool {
        let trimmed = filter.trim();
        if self.initialized
            && self.cached_profiles_version == profiles_version
            && self.cached_filter == trimmed
        {
            return false;
        }

        self.cached_filter.clear();
        self.cached_filter.push_str(trimmed);
        self.cached_profiles_version = profiles_version;
        self.initialized = true;

        self.saved_indices.clear();
        for (idx, profile) in saved.iter().enumerate() {
            if profile_matches_query(profile, trimmed) {
                self.saved_indices.push(idx);
            }
        }
        self.saved_indices.sort_by(|&a, &b| {
            let pa = &saved[a];
            let pb = &saved[b];
            (!pa.favorite)
                .cmp(&(!pb.favorite))
                .then_with(|| cmp_ascii_case_insensitive(&pa.name, &pb.name))
        });

        self.saved_groups.clear();
        self.saved_groups.reserve(self.saved_indices.len());
        for &idx in &self.saved_indices {
            self.saved_groups.push(SharedString::from(format!(
                "ssh-sav-g-{:x}",
                saved[idx].id.as_u64()
            )));
        }

        self.imported_indices.clear();
        for (idx, profile) in imported.iter().enumerate() {
            if profile_matches_query(profile, trimmed) {
                self.imported_indices.push(idx);
            }
        }
        self.imported_indices
            .sort_by(|&a, &b| cmp_ascii_case_insensitive(&imported[a].name, &imported[b].name));

        self.imported_groups.clear();
        self.imported_groups.reserve(self.imported_indices.len());
        for &idx in &self.imported_indices {
            self.imported_groups.push(SharedString::from(format!(
                "ssh-imp-g-{:x}",
                imported[idx].id.as_u64()
            )));
        }

        true
    }

    #[inline]
    pub fn saved_indices(&self) -> &[usize] {
        &self.saved_indices
    }

    #[inline]
    pub fn imported_indices(&self) -> &[usize] {
        &self.imported_indices
    }

    #[inline]
    pub fn saved_group(&self, pos: usize) -> SharedString {
        self.saved_groups[pos].clone()
    }

    #[inline]
    pub fn imported_group(&self, pos: usize) -> SharedString {
        self.imported_groups[pos].clone()
    }

    /// Drops all cached indices and frees backing allocations (invoked on plugin deactivate).
    pub fn clear(&mut self) {
        self.cached_filter.clear();
        self.cached_filter.shrink_to_fit();
        self.saved_indices.clear();
        self.saved_indices.shrink_to_fit();
        self.imported_indices.clear();
        self.imported_indices.shrink_to_fit();
        self.saved_groups.clear();
        self.saved_groups.shrink_to_fit();
        self.imported_groups.clear();
        self.imported_groups.shrink_to_fit();
        self.initialized = false;
    }
}

/// Zero-allocation ASCII case-insensitive string comparator for sorting host names.
#[inline]
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> Ordering {
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StoredSelection {
    anchor: Option<usize>,
    cursor: usize,
    text_len: usize,
}

/// Interactive UI state owned by [`crate::SshUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct SshUiState {
    pub focused_input: Option<SshInputFocus>,
    input_selections: HashMap<SshInputFocus, StoredSelection>,
    pub sidebar_filter: String,
    /// Optional active connection-type filter in the left sidebar (`None` = All, `Some(provider_id)`).
    pub sidebar_type_filter: Option<String>,
    /// Section identifiers currently collapsed in the left connections sidebar.
    pub collapsed_sections: HashSet<String>,
    /// Nested saved-host folder paths currently collapsed in the SSH sidebar.
    pub collapsed_folders: HashSet<String>,
    /// Keyboard-accessible "Move to folder…" modal state.
    pub move_to_folder: MoveToFolderState,
    pub host_draft: HostEditorDraft,
    pub auth_input: String,
    pub auth_secret_visible: bool,
    pub auth_remember_credential: bool,
    pub auth_error: Option<String>,
    pub active_host_key: Option<HostKeyPrompt>,
    pub queued_host_keys: VecDeque<HostKeyPrompt>,
    pub active_auth: Option<AuthPrompt>,
    pub queued_auths: VecDeque<AuthPrompt>,
    pub active_hardware_touch: Option<HardwareKeyTouchPrompt>,
    /// Monotonic prompt transition counter included in modal animation IDs so consecutive
    /// queued security/auth prompts always replay entrance choreography cleanly.
    pub prompt_seq: u64,
    pub reconnect_notices: HashMap<SessionId, ReconnectNotice>,
    pub reconnect_max_attempts: HashMap<SessionId, u32>,
    pub reconnected_notice_at: HashMap<SessionId, std::time::Instant>,
    pub session_warnings: HashMap<SessionId, Vec<SshSessionWarning>>,
    /// Active SSH session IDs running with `legacy_compatibility == true` (for tab/sidebar/status badges).
    pub legacy_sessions: HashSet<SessionId>,
    pub key_manager: KeyManagerUiState,
    pub host_importer: HostImporterUiState,
    pub totp_viewer: TotpViewerState,
}

/// Validated Host Editor draft payload plus optional OS keychain edits.
#[derive(Clone, Debug)]
pub struct HostDraftSavePayload {
    pub profile: SshProfile,
    pub credential_edit: Option<HostCredentialEdit>,
    pub proxy_credential_edit: Option<HostCredentialEdit>,
    pub totp_credential_edit: Option<HostCredentialEdit>,
    pub original_ssh_alias: Option<String>,
    pub original_ssh_file: Option<PathBuf>,
}

/// High-level result produced by keyboard/paste input routing in [`SshUiState`].
#[derive(Clone, Debug)]
pub enum InputOutcome {
    /// UI state changed locally; host should trigger a repaint.
    Repaint,
    /// Host Editor validated and produced a profile plus optional OS credential edits.
    SaveHostDraft(Box<HostDraftSavePayload>),
    /// Host Editor cancelled.
    CancelHostEditor,
    /// Live TOTP viewer modal closed (Esc).
    CloseTotpViewer,
    /// User pressed Enter on a quick-connect string in the sidebar filter.
    ConnectQuickTarget(String),
    /// User submitted credentials for the active auth prompt.
    SubmitAuth {
        session_id: SessionId,
        request_id: u64,
        secret: String,
        remember: bool,
    },
    /// User cancelled the active auth prompt (Esc).
    CancelAuth {
        session_id: SessionId,
        request_id: u64,
    },
    /// User rejected the active host key prompt (Esc).
    RejectHostKey {
        session_id: SessionId,
        request_id: u64,
    },
    /// Close SSH Key Manager modal (Esc).
    CloseKeyManager,
    /// Trigger key pair generation from Enter on the Generate tab.
    SubmitGenerateKeyPair,
    /// Close Competitor Host Importer modal (Esc).
    CloseHostImporter,
    /// Trigger Preview in the Competitor Host Importer modal (Enter on Path / Ctrl+Enter on Paste).
    PreviewImport,
    /// Confirm the active "Move to folder…" modal target.
    ConfirmMoveToFolder,
    /// Cancel and close the "Move to folder…" modal.
    CloseMoveToFolder,
    /// Move selection up (`-1`) or down (`+1`) in the "Move to folder…" suggestion list.
    StepMoveFolderSuggestion(isize),
}

impl SshUiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_new_host(&mut self) {
        self.open_new_host_with_sync(false);
    }

    pub fn open_new_host_with_sync(&mut self, sync_default: bool) {
        let mut draft = HostEditorDraft::new_blank();
        draft.sync_with_ssh_config = sync_default;
        self.host_draft = draft;
        self.clear_host_draft_selections();
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn open_edit_host(&mut self, profile: &SshProfile) {
        self.host_draft = HostEditorDraft::from_profile(profile);
        self.clear_host_draft_selections();
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn open_edit_host_with_sync(&mut self, profile: &SshProfile, sync_enabled: bool) {
        let mut draft = HostEditorDraft::from_profile(profile);
        if !sync_enabled {
            draft.sync_with_ssh_config = false;
        }
        self.host_draft = draft;
        self.clear_host_draft_selections();
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    fn bump_prompt_seq(&mut self) {
        self.prompt_seq = self.prompt_seq.wrapping_add(1);
    }

    pub fn set_hardware_touch(&mut self, prompt: HardwareKeyTouchPrompt) {
        self.bump_prompt_seq();
        self.active_hardware_touch = Some(prompt);
    }

    pub fn enqueue_host_key(&mut self, prompt: HostKeyPrompt) -> bool {
        if self.active_host_key.is_none() {
            self.bump_prompt_seq();
            self.active_host_key = Some(prompt);
            self.focused_input = None;
            true
        } else {
            self.queued_host_keys.push_back(prompt);
            false
        }
    }

    pub fn enqueue_auth(&mut self, prompt: AuthPrompt, save_by_default: bool) -> bool {
        if self.active_auth.is_none() {
            let echo = matches!(
                &prompt.kind,
                pawsh_ssh::AuthPromptKind::KeyboardInteractive { echo: true, .. }
            );
            self.bump_prompt_seq();
            self.auth_input.zeroize();
            self.clear_selection(SshInputFocus::AuthSecret);
            self.auth_secret_visible = echo;
            self.auth_remember_credential = prompt.can_save && save_by_default;
            self.auth_error = None;
            self.active_auth = Some(prompt);
            self.focused_input = Some(SshInputFocus::AuthSecret);
            true
        } else {
            self.queued_auths.push_back(prompt);
            false
        }
    }

    /// Pops the next queued host-key prompt into `active_host_key`. Returns `true` if another prompt is ready.
    pub fn advance_host_key_queue(&mut self) -> bool {
        self.active_host_key = self.queued_host_keys.pop_front();
        if self.active_host_key.is_some() {
            self.bump_prompt_seq();
            self.focused_input = None;
            true
        } else {
            false
        }
    }

    /// Pops the next queued auth prompt into `active_auth`. Returns `true` if another prompt is ready.
    pub fn advance_auth_queue(&mut self, save_by_default: bool) -> bool {
        self.auth_input.zeroize();
        self.clear_selection(SshInputFocus::AuthSecret);
        self.auth_error = None;
        self.active_auth = self.queued_auths.pop_front();
        if let Some(ref next) = self.active_auth {
            let echo = matches!(
                &next.kind,
                pawsh_ssh::AuthPromptKind::KeyboardInteractive { echo: true, .. }
            );
            let remember = next.can_save && save_by_default;
            self.bump_prompt_seq();
            self.auth_secret_visible = echo;
            self.auth_remember_credential = remember;
            self.focused_input = Some(SshInputFocus::AuthSecret);
            true
        } else {
            self.auth_remember_credential = false;
            if self.focused_input == Some(SshInputFocus::AuthSecret) {
                self.focused_input = None;
            }
            false
        }
    }

    /// Records a session warning (channel request denial or keychain save failure), deduplicating
    /// identical warnings for the same session.
    pub fn push_session_warning(&mut self, warning: SshSessionWarning) {
        let entry = self.session_warnings.entry(warning.session_id).or_default();
        if !entry.contains(&warning) {
            entry.push(warning);
        }
    }

    /// Removes a specific expired/cancelled prompt by `(session_id, request_id)` from active or
    /// queued prompt lists. Returns `true` when the active modal overlay state changed.
    pub fn dismiss_expired_prompt(
        &mut self,
        session_id: SessionId,
        request_id: u64,
        save_by_default: bool,
    ) -> bool {
        self.queued_host_keys
            .retain(|p| !(p.session_id == session_id && p.request_id == request_id));
        self.queued_auths
            .retain(|p| !(p.session_id == session_id && p.request_id == request_id));
        let mut active_changed = false;
        if self
            .active_host_key
            .as_ref()
            .is_some_and(|p| p.session_id == session_id && p.request_id == request_id)
        {
            self.advance_host_key_queue();
            active_changed = true;
        }
        if self
            .active_auth
            .as_ref()
            .is_some_and(|p| p.session_id == session_id && p.request_id == request_id)
        {
            self.advance_auth_queue(save_by_default);
            active_changed = true;
        }
        active_changed
    }

    pub fn close_host_editor(&mut self) {
        if matches!(self.focused_input, Some(SshInputFocus::HostDraft(_))) {
            self.focused_input = None;
        }
        self.clear_host_draft_selections();
        self.host_draft.zeroize_secret();
        self.host_draft.clear_saved_secret = false;
        self.host_draft.clear_saved_proxy_password = false;
        self.host_draft.clear_saved_totp_secret = false;
        self.host_draft.validation_error = None;
    }

    pub fn close_key_manager(&mut self) {
        if matches!(self.focused_input, Some(SshInputFocus::KeyManager(_))) {
            self.focused_input = None;
        }
        self.input_selections
            .retain(|focus, _| !matches!(focus, SshInputFocus::KeyManager(_)));
        self.key_manager.zeroize_secrets();
        self.key_manager.validation_error = None;
    }

    pub fn close_host_importer(&mut self) {
        if matches!(self.focused_input, Some(SshInputFocus::ImportHosts(_))) {
            self.focused_input = None;
        }
        self.input_selections
            .retain(|focus, _| !matches!(focus, SshInputFocus::ImportHosts(_)));
    }

    pub fn open_move_to_folder(&mut self, profile: &SshProfile) {
        self.move_to_folder.open_for_profile(profile);
        self.clear_selection(SshInputFocus::MoveFolderPath);
        self.focused_input = Some(SshInputFocus::MoveFolderPath);
    }

    pub fn close_move_to_folder(&mut self) {
        if self.focused_input == Some(SshInputFocus::MoveFolderPath) {
            self.focused_input = None;
        }
        self.clear_selection(SshInputFocus::MoveFolderPath);
        self.move_to_folder.clear();
    }

    /// Removes all active/queued prompts and notices associated with a closed session.
    /// Returns `(active_host_key_changed, active_auth_changed, hardware_touch_cleared)`.
    pub fn purge_session_prompts(
        &mut self,
        session_id: SessionId,
        save_by_default: bool,
    ) -> (bool, bool, bool) {
        self.queued_host_keys.retain(|p| p.session_id != session_id);
        self.queued_auths.retain(|p| p.session_id != session_id);
        self.reconnect_notices.remove(&session_id);
        self.reconnect_max_attempts.remove(&session_id);
        self.reconnected_notice_at.remove(&session_id);
        self.session_warnings.remove(&session_id);

        let hk_changed = if self
            .active_host_key
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.advance_host_key_queue();
            true
        } else {
            false
        };

        let auth_changed = if self
            .active_auth
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.advance_auth_queue(save_by_default);
            true
        } else {
            false
        };

        let touch_cleared = if self
            .active_hardware_touch
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.active_hardware_touch = None;
            true
        } else {
            false
        };

        (hk_changed, auth_changed, touch_cleared)
    }

    /// Clears all transient UI state, inputs, drafts, and queued prompts (used on plugin deactivate).
    pub fn reset_all(&mut self) {
        self.focused_input = None;
        self.input_selections.clear();
        self.sidebar_filter.clear();
        self.sidebar_filter.shrink_to_fit();
        self.sidebar_type_filter = None;
        self.collapsed_sections.clear();
        self.collapsed_folders.clear();
        self.move_to_folder.clear();
        self.host_draft.zeroize_secret();
        self.host_draft = HostEditorDraft::new_blank();
        self.auth_input.zeroize();
        self.auth_input.shrink_to_fit();
        self.auth_secret_visible = false;
        self.auth_remember_credential = false;
        self.auth_error = None;
        self.active_host_key = None;
        self.queued_host_keys.clear();
        self.active_auth = None;
        self.queued_auths.clear();
        self.active_hardware_touch = None;
        self.reconnect_notices.clear();
        self.reconnect_max_attempts.clear();
        self.reconnected_notice_at.clear();
        self.session_warnings.clear();
        self.legacy_sessions.clear();
        self.key_manager.zeroize_secrets();
        self.key_manager = KeyManagerUiState::new();
        self.host_importer.reset_all();
        self.totp_viewer.clear();
    }

    /// Clears stored caret/selection metadata for a single input field.
    pub fn clear_selection(&mut self, focus: SshInputFocus) {
        self.input_selections.remove(&focus);
    }

    /// Clears stored caret/selection metadata for all Host Editor fields.
    pub fn clear_host_draft_selections(&mut self) {
        self.input_selections
            .retain(|focus, _| !matches!(focus, SshInputFocus::HostDraft(_)));
    }

    /// Returns the text buffer backing `focus`.
    pub fn input_text(&self, focus: SshInputFocus) -> &str {
        match focus {
            SshInputFocus::SidebarFilter => &self.sidebar_filter,
            SshInputFocus::HostDraft(field) => self.host_draft.field_value(field),
            SshInputFocus::AuthSecret => &self.auth_input,
            SshInputFocus::KeyManager(field) => self.key_manager.field_value(field),
            SshInputFocus::ImportHosts(field) => self.host_importer.field_value(field),
            SshInputFocus::MoveFolderPath => &self.move_to_folder.path_input,
        }
    }

    /// Returns the active `(selection_anchor, cursor)` UTF-8 byte offsets for `focus`.
    pub fn input_selection(&self, focus: SshInputFocus) -> (Option<usize>, usize) {
        let text = self.input_text(focus);
        if let Some(st) = self.input_selections.get(&focus)
            && st.text_len == text.len()
        {
            return (st.anchor, st.cursor);
        }
        (None, text.len())
    }

    /// Updates focus and caret/selection offsets for `focus` from mouse click/drag events.
    pub fn set_input_selection(
        &mut self,
        focus: SshInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    ) {
        self.focused_input = Some(focus);
        let mut edit = TextEditState::new(self.input_text(focus));
        edit.set_selection(anchor, cursor);
        if focus == SshInputFocus::HostDraft(HostDraftField::AppearanceFontFamily) {
            self.host_draft
                .appearance
                .font_family
                .set_selection(anchor, cursor);
        } else if focus == SshInputFocus::HostDraft(HostDraftField::AppearanceBackgroundImage) {
            self.host_draft
                .appearance
                .background_image
                .set_selection(anchor, cursor);
        }
        self.input_selections.insert(
            focus,
            StoredSelection {
                anchor: edit.selection_anchor(),
                cursor: edit.cursor(),
                text_len: edit.len(),
            },
        );
    }

    /// Returns `true` when `focus` currently masks its content (blocking copy/cut).
    pub fn is_focus_masked(&self, focus: SshInputFocus) -> bool {
        match focus {
            SshInputFocus::AuthSecret => {
                let force_echo = self.active_auth.as_ref().is_some_and(|p| {
                    matches!(
                        p.kind,
                        pawsh_ssh::AuthPromptKind::KeyboardInteractive { echo: true, .. }
                    )
                });
                !force_echo && !self.auth_secret_visible
            }
            SshInputFocus::HostDraft(HostDraftField::Secret) => !self.host_draft.secret_visible,
            SshInputFocus::HostDraft(HostDraftField::ProxyPassword) => {
                !self.host_draft.proxy_password_visible
            }
            SshInputFocus::HostDraft(HostDraftField::TotpSecret) => {
                !self.host_draft.totp_secret_visible
            }
            SshInputFocus::KeyManager(
                KeyManagerField::Passphrase | KeyManagerField::ConfirmPassphrase,
            ) => !self.key_manager.passphrase_visible,
            _ => false,
        }
    }

    fn build_edit_state(&self, focus: SshInputFocus) -> TextEditState {
        let mut edit = TextEditState::new(self.input_text(focus));
        let (anchor, cursor) = self.input_selection(focus);
        edit.set_selection(anchor, cursor);
        edit
    }

    fn commit_edit_state(
        &mut self,
        focus: SshInputFocus,
        mut edit: TextEditState,
        text_changed: bool,
    ) {
        if matches!(
            focus,
            SshInputFocus::HostDraft(HostDraftField::Port | HostDraftField::ProxyPort)
        ) && edit.len() > 5
        {
            let truncated: String = edit.text().chars().take(5).collect();
            let cur = edit.cursor().min(truncated.len());
            let anc = edit.selection_anchor().map(|a| a.min(truncated.len()));
            edit.set_text(truncated);
            edit.set_selection(anc, cur);
        }
        let text_len = edit.len();
        let anchor = edit.selection_anchor();
        let cursor = edit.cursor();
        if focus == SshInputFocus::HostDraft(HostDraftField::AppearanceFontFamily) {
            self.host_draft.appearance.font_family = edit.clone();
            if text_changed {
                self.host_draft.validation_error = None;
            }
        } else if focus == SshInputFocus::HostDraft(HostDraftField::AppearanceBackgroundImage) {
            self.host_draft.appearance.background_image = edit.clone();
            if text_changed {
                self.host_draft.validation_error = None;
            }
        } else if text_changed {
            match focus {
                SshInputFocus::SidebarFilter => {
                    self.sidebar_filter = edit.text().to_string();
                }
                SshInputFocus::HostDraft(field) => {
                    self.host_draft
                        .set_field_value(field, edit.text().to_string());
                    self.host_draft.validation_error = None;
                    if field == HostDraftField::Secret && !self.host_draft.secret_input.is_empty() {
                        self.host_draft.clear_saved_secret = false;
                    } else if field == HostDraftField::ProxyPassword
                        && !self.host_draft.proxy_password.is_empty()
                    {
                        self.host_draft.clear_saved_proxy_password = false;
                    }
                }
                SshInputFocus::AuthSecret => {
                    self.auth_input = edit.text().to_string();
                    self.auth_error = None;
                }
                SshInputFocus::KeyManager(field) => {
                    *self.key_manager.field_value_mut(field) = edit.text().to_string();
                    self.key_manager.validation_error = None;
                    if field == KeyManagerField::Filename {
                        self.key_manager.filename_customized = true;
                        self.key_manager.overwrite_confirmed = false;
                    }
                }
                SshInputFocus::ImportHosts(field) => {
                    *self.host_importer.field_value_mut(field) = edit.text().to_string();
                    self.host_importer.error = None;
                }
                SshInputFocus::MoveFolderPath => {
                    self.move_to_folder.path_input = edit.text().to_string();
                    self.move_to_folder.selected_index = None;
                }
            }
        }
        self.input_selections.insert(
            focus,
            StoredSelection {
                anchor,
                cursor,
                text_len,
            },
        );
    }

    fn active_text_focus(
        &self,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> Option<SshInputFocus> {
        if active_overlay == Some(crate::OVERLAY_AUTH) {
            return Some(SshInputFocus::AuthSecret);
        }
        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            return match self.focused_input {
                Some(focus @ SshInputFocus::HostDraft(_)) => Some(focus),
                _ => Some(SshInputFocus::HostDraft(HostDraftField::Name)),
            };
        }
        if active_overlay == Some(crate::OVERLAY_KEY_MANAGER) {
            if self.key_manager.active_tab == KeyManagerTab::Generate {
                return match self.focused_input {
                    Some(focus @ SshInputFocus::KeyManager(_)) => Some(focus),
                    _ => Some(SshInputFocus::KeyManager(KeyManagerField::Filename)),
                };
            }
            return None;
        }
        if active_overlay == Some(crate::OVERLAY_IMPORT_HOSTS) {
            return Some(match self.focused_input {
                Some(focus @ SshInputFocus::ImportHosts(_)) => focus,
                _ => SshInputFocus::ImportHosts(self.host_importer.active_field()),
            });
        }
        if active_overlay == Some(crate::OVERLAY_MOVE_TO_FOLDER) {
            return Some(SshInputFocus::MoveFolderPath);
        }
        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            return Some(SshInputFocus::SidebarFilter);
        }
        None
    }

    /// Returns selected text for `UiPlugin::handle_copy` when an SSH text input is active.
    ///
    /// Returns `Some("")` for masked secrets or empty selections while focused so `Ctrl/Cmd+C`
    /// is safely consumed instead of leaking to the terminal underneath.
    pub fn copy_focused_selection(
        &self,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> Option<String> {
        let focus = self.active_text_focus(active_overlay, sidebar_visible)?;
        let edit = self.build_edit_state(focus);
        let masked = self.is_focus_masked(focus);
        Some(edit.copy_text(masked).unwrap_or_default())
    }

    /// Routes a keystroke for the active modal or focused sidebar filter with GPUI clipboard
    /// access (`Ctrl/Cmd+C/V/X/A`, cursor navigation, shift-selection, word navigation).
    pub fn handle_key_down_with_cx(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
        cx: &mut App,
    ) -> Option<InputOutcome> {
        self.route_key_down(keystroke, active_overlay, sidebar_visible, Some(cx))
    }

    /// Routes a keystroke for the active modal or focused sidebar filter (headless-safe).
    ///
    /// Returns `Some(outcome)` when consumed, or `None` to let the keystroke reach the terminal.
    pub fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> Option<InputOutcome> {
        self.route_key_down(keystroke, active_overlay, sidebar_visible, None)
    }

    fn route_key_down(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
        cx: Option<&mut App>,
    ) -> Option<InputOutcome> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        // 1. Blocking Host Key verification sheet captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_TOTP_CODE) {
            if key == "escape" {
                self.totp_viewer.clear();
                return Some(InputOutcome::CloseTotpViewer);
            }
            return Some(InputOutcome::Repaint);
        }

        if active_overlay == Some(crate::OVERLAY_HOST_KEY) {
            if key == "escape"
                && let Some(prompt) = &self.active_host_key
            {
                return Some(InputOutcome::RejectHostKey {
                    session_id: prompt.session_id,
                    request_id: prompt.request_id,
                });
            }
            return Some(InputOutcome::Repaint);
        }

        // 2. Blocking Auth prompt sheet captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_AUTH) {
            self.focused_input = Some(SshInputFocus::AuthSecret);
            if key == "escape" {
                if let Some(prompt) = &self.active_auth {
                    return Some(InputOutcome::CancelAuth {
                        session_id: prompt.session_id,
                        request_id: prompt.request_id,
                    });
                }
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                if let Some(prompt) = &self.active_auth {
                    let session_id = prompt.session_id;
                    let request_id = prompt.request_id;
                    let remember = prompt.can_save && self.auth_remember_credential;
                    let secret = std::mem::take(&mut self.auth_input);
                    self.clear_selection(SshInputFocus::AuthSecret);
                    return Some(InputOutcome::SubmitAuth {
                        session_id,
                        request_id,
                        secret,
                        remember,
                    });
                }
                return Some(InputOutcome::Repaint);
            }
            let _ = self.apply_keystroke_to_focus(SshInputFocus::AuthSecret, keystroke, cx);
            return Some(InputOutcome::Repaint);
        }

        // 3. Host Editor modal captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            let current_field = if let Some(SshInputFocus::HostDraft(f)) = self.focused_input {
                f
            } else {
                self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
                HostDraftField::Name
            };
            if key == "escape" {
                self.close_host_editor();
                return Some(InputOutcome::CancelHostEditor);
            }
            if key == "tab" {
                let order = self.host_draft.ordered_fields();
                if let Some(pos) = order.iter().position(|&f| f == current_field) {
                    let next_pos = if mods.shift {
                        if pos == 0 { order.len() - 1 } else { pos - 1 }
                    } else {
                        (pos + 1) % order.len()
                    };
                    self.focused_input = Some(SshInputFocus::HostDraft(order[next_pos]));
                }
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                return match self.host_draft.validate_and_build() {
                    Ok(profile) => {
                        let credential_edit = self.host_draft.pending_credential_action(&profile);
                        let proxy_credential_edit =
                            self.host_draft.pending_proxy_credential_action(&profile);
                        let totp_credential_edit =
                            self.host_draft.pending_totp_credential_action(&profile);
                        let original_ssh_alias = self.host_draft.original_ssh_alias.clone();
                        let original_ssh_file = self.host_draft.ssh_config_file.clone();
                        self.close_host_editor();
                        Some(InputOutcome::SaveHostDraft(Box::new(
                            HostDraftSavePayload {
                                profile,
                                credential_edit,
                                proxy_credential_edit,
                                totp_credential_edit,
                                original_ssh_alias,
                                original_ssh_file,
                            },
                        )))
                    }
                    Err(err) => {
                        self.host_draft.validation_error = Some(err);
                        Some(InputOutcome::Repaint)
                    }
                };
            }
            let _ = self.apply_keystroke_to_focus(
                SshInputFocus::HostDraft(current_field),
                keystroke,
                cx,
            );
            return Some(InputOutcome::Repaint);
        }

        // 3b. Built-in SSH Key Manager modal captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_KEY_MANAGER) {
            if key == "escape" {
                self.close_key_manager();
                return Some(InputOutcome::CloseKeyManager);
            }
            if self.key_manager.active_tab == KeyManagerTab::Generate {
                let current_field = if let Some(SshInputFocus::KeyManager(f)) = self.focused_input {
                    f
                } else {
                    self.focused_input = Some(SshInputFocus::KeyManager(KeyManagerField::Filename));
                    KeyManagerField::Filename
                };
                if key == "tab" {
                    let order = self.key_manager.ordered_fields();
                    if let Some(pos) = order.iter().position(|&f| f == current_field) {
                        let next_pos = if mods.shift {
                            if pos == 0 { order.len() - 1 } else { pos - 1 }
                        } else {
                            (pos + 1) % order.len()
                        };
                        self.focused_input = Some(SshInputFocus::KeyManager(order[next_pos]));
                    }
                    return Some(InputOutcome::Repaint);
                }
                if key == "enter" {
                    return Some(InputOutcome::SubmitGenerateKeyPair);
                }
                let _ = self.apply_keystroke_to_focus(
                    SshInputFocus::KeyManager(current_field),
                    keystroke,
                    cx,
                );
            }
            return Some(InputOutcome::Repaint);
        }

        // 3c. Competitor Host Importer modal captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_IMPORT_HOSTS) {
            if key == "escape" {
                self.close_host_importer();
                return Some(InputOutcome::CloseHostImporter);
            }
            let active_field = if let Some(SshInputFocus::ImportHosts(f)) = self.focused_input {
                f
            } else {
                let f = self.host_importer.active_field();
                self.focused_input = Some(SshInputFocus::ImportHosts(f));
                f
            };
            let focus = SshInputFocus::ImportHosts(active_field);
            if active_field == ImportHostsField::PasteContent {
                if key == "enter" {
                    if mods.control || mods.platform {
                        return Some(InputOutcome::PreviewImport);
                    }
                    let _ = self.insert_multiline_at_focus(focus, "\n");
                    return Some(InputOutcome::Repaint);
                }
                let primary = if cfg!(target_os = "macos") {
                    mods.platform && !mods.control && !mods.alt
                } else {
                    mods.control && !mods.platform && !mods.alt
                };
                if primary && !mods.shift && key == "v" {
                    if let Some(app_cx) = cx
                        && let Some(clip) =
                            app_cx.read_from_clipboard().and_then(|item| item.text())
                    {
                        let _ = self.insert_multiline_at_focus(focus, &clip);
                    }
                    return Some(InputOutcome::Repaint);
                }
            } else if key == "enter" {
                return Some(InputOutcome::PreviewImport);
            }
            let _ = self.apply_keystroke_to_focus(focus, keystroke, cx);
            return Some(InputOutcome::Repaint);
        }

        // 3d. Keyboard-accessible "Move to folder…" modal captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_MOVE_TO_FOLDER) {
            self.focused_input = Some(SshInputFocus::MoveFolderPath);
            if key == "escape" {
                self.close_move_to_folder();
                return Some(InputOutcome::CloseMoveToFolder);
            }
            if key == "enter" {
                return Some(InputOutcome::ConfirmMoveToFolder);
            }
            if key == "up" {
                return Some(InputOutcome::StepMoveFolderSuggestion(-1));
            }
            if key == "down" {
                return Some(InputOutcome::StepMoveFolderSuggestion(1));
            }
            let _ = self.apply_keystroke_to_focus(SshInputFocus::MoveFolderPath, keystroke, cx);
            return Some(InputOutcome::Repaint);
        }

        // 4. Sidebar filter input (only when no other modal is open and sidebar is visible).
        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            if key == "escape" {
                self.focused_input = None;
                self.sidebar_filter.clear();
                self.clear_selection(SshInputFocus::SidebarFilter);
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                if let Some(target) = parse_quick_connect_target(&self.sidebar_filter) {
                    return Some(InputOutcome::ConnectQuickTarget(target));
                }
                return Some(InputOutcome::Repaint);
            }
            match self.apply_keystroke_to_focus(SshInputFocus::SidebarFilter, keystroke, cx) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return Some(InputOutcome::Repaint);
                }
                TextEditOutcome::Ignored => {}
            }
        }

        None
    }

    /// Routes clipboard paste text to the focused SSH text input, if any.
    pub fn handle_paste(
        &mut self,
        text: &str,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> bool {
        if active_overlay == Some(crate::OVERLAY_IMPORT_HOSTS) {
            let field = match self.focused_input {
                Some(SshInputFocus::ImportHosts(f)) => f,
                _ => self.host_importer.active_field(),
            };
            let focus = SshInputFocus::ImportHosts(field);
            self.focused_input = Some(focus);
            if field == ImportHostsField::PasteContent {
                return self.insert_multiline_at_focus(focus, text);
            }
            let sanitized: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
            if sanitized.is_empty() {
                return false;
            }
            return self.insert_text_at_focus(focus, &sanitized);
        }

        let sanitized: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if sanitized.is_empty() {
            return false;
        }

        if active_overlay == Some(crate::OVERLAY_AUTH) {
            self.focused_input = Some(SshInputFocus::AuthSecret);
            return self.insert_text_at_focus(SshInputFocus::AuthSecret, &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            let field = match self.focused_input {
                Some(SshInputFocus::HostDraft(f)) => f,
                _ => HostDraftField::Hostname,
            };
            return self.insert_text_at_focus(SshInputFocus::HostDraft(field), &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_KEY_MANAGER)
            && self.key_manager.active_tab == KeyManagerTab::Generate
        {
            let field = match self.focused_input {
                Some(SshInputFocus::KeyManager(f)) => f,
                _ => KeyManagerField::Filename,
            };
            let focus = SshInputFocus::KeyManager(field);
            self.focused_input = Some(focus);
            return self.insert_text_at_focus(focus, &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_MOVE_TO_FOLDER) {
            self.focused_input = Some(SshInputFocus::MoveFolderPath);
            return self.insert_text_at_focus(SshInputFocus::MoveFolderPath, &sanitized);
        }

        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            return self.insert_text_at_focus(SshInputFocus::SidebarFilter, &sanitized);
        }

        false
    }

    /// Routes committed keyboard/IME text to the focused SSH text input, if any.
    pub fn handle_text_input(
        &mut self,
        text: &str,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> bool {
        let sanitized: String = text.chars().filter(|c| !c.is_control()).collect();
        if sanitized.is_empty() {
            return false;
        }

        if active_overlay == Some(crate::OVERLAY_MOVE_TO_FOLDER) {
            self.focused_input = Some(SshInputFocus::MoveFolderPath);
            return self.insert_text_at_focus(SshInputFocus::MoveFolderPath, &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_AUTH) {
            self.focused_input = Some(SshInputFocus::AuthSecret);
            return self.insert_text_at_focus(SshInputFocus::AuthSecret, &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            let field = if let Some(SshInputFocus::HostDraft(f)) = self.focused_input {
                f
            } else {
                self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
                HostDraftField::Name
            };
            return self.insert_text_at_focus(SshInputFocus::HostDraft(field), &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_KEY_MANAGER)
            && self.key_manager.active_tab == KeyManagerTab::Generate
        {
            let field = if let Some(SshInputFocus::KeyManager(f)) = self.focused_input {
                f
            } else {
                self.focused_input = Some(SshInputFocus::KeyManager(KeyManagerField::Filename));
                KeyManagerField::Filename
            };
            return self.insert_text_at_focus(SshInputFocus::KeyManager(field), &sanitized);
        }

        if active_overlay == Some(crate::OVERLAY_IMPORT_HOSTS) {
            let field = if let Some(SshInputFocus::ImportHosts(f)) = self.focused_input {
                f
            } else {
                let f = self.host_importer.active_field();
                self.focused_input = Some(SshInputFocus::ImportHosts(f));
                f
            };
            return self.insert_text_at_focus(SshInputFocus::ImportHosts(field), &sanitized);
        }

        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            return self.insert_text_at_focus(SshInputFocus::SidebarFilter, &sanitized);
        }

        false
    }

    fn apply_keystroke_to_focus(
        &mut self,
        focus: SshInputFocus,
        keystroke: &Keystroke,
        cx: Option<&mut App>,
    ) -> TextEditOutcome {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "u" && mods.control && !mods.platform && !mods.alt {
            let mut edit = self.build_edit_state(focus);
            let changed = !edit.is_empty();
            edit.clear();
            self.commit_edit_state(focus, edit, changed);
            return if changed {
                TextEditOutcome::TextChanged
            } else {
                TextEditOutcome::SelectionChanged
            };
        }

        if let Some(cx) = cx {
            let masked = self.is_focus_masked(focus);
            let mut edit = self.build_edit_state(focus);
            let outcome = if matches!(
                focus,
                SshInputFocus::HostDraft(HostDraftField::Port | HostDraftField::ProxyPort)
            ) {
                edit.handle_keystroke_with_filter(keystroke, cx, false, |c| c.is_ascii_digit())
            } else {
                edit.handle_keystroke(keystroke, cx, masked)
            };
            match outcome {
                TextEditOutcome::TextChanged => {
                    self.commit_edit_state(focus, edit, true);
                    return TextEditOutcome::TextChanged;
                }
                TextEditOutcome::SelectionChanged => {
                    self.commit_edit_state(focus, edit, false);
                    return TextEditOutcome::SelectionChanged;
                }
                TextEditOutcome::Ignored => {}
            }
        } else {
            let clear_line = key == "backspace" && (mods.platform || mods.control);
            if clear_line {
                let mut edit = self.build_edit_state(focus);
                let changed = !edit.is_empty();
                edit.clear();
                self.commit_edit_state(focus, edit, changed);
                return if changed {
                    TextEditOutcome::TextChanged
                } else {
                    TextEditOutcome::SelectionChanged
                };
            }
            if key == "backspace" {
                let mut edit = self.build_edit_state(focus);
                let changed = edit.backspace();
                self.commit_edit_state(focus, edit, changed);
                return if changed {
                    TextEditOutcome::TextChanged
                } else {
                    TextEditOutcome::SelectionChanged
                };
            }
            if key == "a" && (mods.platform || mods.control) && !mods.alt {
                let mut edit = self.build_edit_state(focus);
                edit.select_all();
                self.commit_edit_state(focus, edit, false);
                return TextEditOutcome::SelectionChanged;
            }
        }

        // Let unhandled Cmd/Ctrl shortcuts (e.g. Cmd+B toggle, Cmd+T new tab) pass through cleanly.
        if mods.platform || mods.control {
            return TextEditOutcome::Ignored;
        }

        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        let Some(text) = text_to_insert else {
            return TextEditOutcome::Ignored;
        };

        if self.insert_text_at_focus(focus, text) {
            TextEditOutcome::TextChanged
        } else {
            TextEditOutcome::SelectionChanged
        }
    }

    fn insert_text_at_focus(&mut self, focus: SshInputFocus, text: &str) -> bool {
        let mut edit = self.build_edit_state(focus);
        if matches!(
            focus,
            SshInputFocus::HostDraft(HostDraftField::Port | HostDraftField::ProxyPort)
        ) {
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            if digits.is_empty() {
                return false;
            }
            let sel_len = edit.selection_range().map_or(0, |r| r.end - r.start);
            let avail = 5usize.saturating_sub(edit.len().saturating_sub(sel_len));
            if avail == 0 {
                return false;
            }
            let clamped: String = digits.chars().take(avail).collect();
            let changed = edit.insert_filtered(&clamped, |c| c.is_ascii_digit());
            self.commit_edit_state(focus, edit, changed);
            return changed;
        }

        let changed = edit.insert_single_line(text);
        self.commit_edit_state(focus, edit, changed);
        changed
    }

    fn insert_multiline_at_focus(&mut self, focus: SshInputFocus, text: &str) -> bool {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let cleaned: String = normalized
            .chars()
            .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
            .collect();
        if cleaned.is_empty() {
            return false;
        }
        let mut edit = self.build_edit_state(focus);
        let changed = edit.insert_str(&cleaned);
        self.commit_edit_state(focus, edit, changed);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    fn ks(key: &str, key_char: Option<&str>) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn host_draft_validation_and_build() {
        let mut draft = HostEditorDraft::new_blank();
        draft.hostname = String::new();
        draft.username = "ubuntu".into();
        draft.validate_and_build().unwrap_err();

        draft.hostname = "10.0.0.5".into();
        draft.port = "2222".into();
        draft.group = "Production".into();
        draft.auth = HostAuthChoice::PrivateKey;
        draft.identity_file = "~/.ssh/id_ed25519".into();
        draft.favorite = true;

        let profile = draft.validate_and_build().expect("valid profile");
        assert_eq!(profile.name, "ubuntu@10.0.0.5:2222");
        assert_eq!(profile.port, 2222);
        assert_eq!(profile.group.as_deref(), Some("Production"));
        assert!(profile.favorite);
        assert!(matches!(profile.auth, SshAuthMethod::PrivateKey { .. }));
    }

    #[test]
    fn sidebar_filter_cache_hits_and_recomputes_only_on_change() {
        let mut p1 = SshProfile::new("zeta-box", "10.0.0.1", "ops");
        p1.favorite = false;
        let mut p2 = SshProfile::new("alpha-box", "10.0.0.2", "ops");
        p2.favorite = false;
        let mut p3 = SshProfile::new("prod-fav", "10.0.0.3", "deploy");
        p3.favorite = true;

        let saved = vec![Arc::new(p1), Arc::new(p2), Arc::new(p3)];
        let imported = vec![
            Arc::new(SshProfile::new("bastion-z", "bastion-z.local", "root")),
            Arc::new(SshProfile::new("bastion-a", "bastion-a.local", "root")),
        ];

        let mut cache = SidebarFilterCache::new();
        // First call computes and sorts (favorites first, then alphabetical)
        assert!(cache.ensure_fresh("", 1, &saved, &imported));
        assert_eq!(cache.saved_indices(), &[2, 1, 0]);
        assert_eq!(cache.imported_indices(), &[1, 0]);

        // Identical filter & version -> O(1) cache hit (no recompute!)
        assert!(!cache.ensure_fresh("", 1, &saved, &imported));
        assert!(!cache.ensure_fresh("   ", 1, &saved, &imported));

        // Changing filter invalidates & recomputes
        assert!(cache.ensure_fresh("box", 1, &saved, &imported));
        assert_eq!(cache.saved_indices(), &[1, 0]);
        assert_eq!(cache.imported_indices(), [] as [usize; 0]);

        // Same filter, bumped profiles_version -> recomputes
        assert!(cache.ensure_fresh("box", 2, &saved, &imported));
    }

    #[test]
    fn auth_and_host_editor_keyboard_and_paste_routing() {
        let mut ui = SshUiState::new();
        let sid = SessionId::new();
        ui.enqueue_auth(
            AuthPrompt {
                request_id: 42,
                session_id: sid,
                host: "example.com".into(),
                port: 22,
                username: "ops".into(),
                kind: pawsh_ssh::AuthPromptKind::Password,
                can_save: true,
                status_hint: None,
            },
            true,
        );

        assert!(matches!(
            ui.handle_key_down(&ks("p", Some("p")), Some(crate::OVERLAY_AUTH), true),
            Some(InputOutcome::Repaint)
        ));
        assert!(ui.handle_paste("ass\n", Some(crate::OVERLAY_AUTH), true));
        assert_eq!(ui.auth_input, "pass");

        assert!(matches!(
            ui.handle_key_down(&ks("backspace", None), Some(crate::OVERLAY_AUTH), true),
            Some(InputOutcome::Repaint)
        ));
        match ui.handle_key_down(&ks("enter", None), Some(crate::OVERLAY_AUTH), true) {
            Some(InputOutcome::SubmitAuth {
                request_id: 42,
                secret,
                remember,
                ..
            }) => {
                assert_eq!(secret, "pas");
                assert!(remember);
            }
            other => panic!("expected SubmitAuth, got {other:?}"),
        }

        // Port field accepts digits only on paste too
        ui.open_new_host();
        ui.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Port));
        ui.host_draft.port.clear();
        assert!(ui.handle_paste("22abc22", Some(crate::OVERLAY_HOST_EDITOR), true));
        assert_eq!(ui.host_draft.port, "2222");
    }

    #[test]
    fn host_draft_credential_edit_store_delete_keep_and_zeroize() {
        let mut draft = HostEditorDraft::new_blank();
        draft.hostname = "db.internal".into();
        draft.port = "2222".into();
        draft.username = "admin".into();
        draft.auth = HostAuthChoice::Password;
        draft.secret_input = "vault-pw!".into();

        let profile = draft.validate_and_build().expect("valid password profile");
        // Verify TOML serialization of profile NEVER contains the secret.
        let toml_str = toml::to_string(&profile).expect("serialize profile");
        assert!(!toml_str.contains("vault-pw!"));

        match draft.pending_credential_action(&profile) {
            Some(HostCredentialEdit::Store { key, secret }) => {
                assert_eq!(key, CredentialKey::password("db.internal", 2222, "admin"));
                assert_eq!(secret.expose(), "vault-pw!");
            }
            other => panic!("expected Store, got {other:?}"),
        }

        // Zeroize wipes secret and keeps existing stored secret untouched when blank.
        draft.zeroize_secret();
        assert_eq!(draft.secret_input, "");
        assert!(!draft.secret_visible);
        assert!(draft.pending_credential_action(&profile).is_none());

        // Explicit clear produces Delete.
        draft.clear_saved_secret = true;
        match draft.pending_credential_action(&profile) {
            Some(HostCredentialEdit::Delete { key }) => {
                assert_eq!(key, CredentialKey::password("db.internal", 2222, "admin"));
            }
            other => panic!("expected Delete, got {other:?}"),
        }

        // Typing a new secret clears `clear_saved_secret` automatically.
        let mut ui = SshUiState::new();
        ui.host_draft = draft;
        ui.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Secret));
        assert!(ui.handle_paste("replacement", Some(crate::OVERLAY_HOST_EDITOR), true));
        assert!(!ui.host_draft.clear_saved_secret);
        assert_eq!(ui.host_draft.secret_input, "replacement");

        // Closing host editor zeroizes secret.
        ui.close_host_editor();
        assert_eq!(ui.host_draft.secret_input, "");
    }

    #[test]
    fn host_draft_supports_proxy_jump_http_socks5_agent_fido2_and_env_tag() {
        let mut draft = HostEditorDraft::new_blank();
        draft.name = "prod-k8s".into();
        draft.hostname = "10.99.0.10".into();
        draft.username = "deploy".into();
        draft.auth = HostAuthChoice::HardwareKey;
        draft.identity_file = "~/.ssh/id_ed25519_sk".into();
        draft.hardware_key_resident = true;
        draft.agent_choice = HostAgentChoice::OnePassword;
        draft.jump_host = "bastion1,ops@bastion2:2222".into();
        draft.proxy_choice = HostProxyChoice::HttpConnect;
        draft.proxy_host = "proxy.corp.local".into();
        draft.proxy_port = "8443".into();
        draft.proxy_username = "corpuser".into();
        draft.proxy_password = "proxy-secret-val".into();
        draft.env_choice = HostEnvironmentChoice::Production;
        draft.env_custom_color = "#DC2626".into();
        draft.env_watermark = "PROD-CLUSTER".into();

        let profile = draft.validate_and_build().expect("valid advanced profile");
        assert!(matches!(
            profile.auth,
            SshAuthMethod::HardwareKey {
                resident: true,
                key_path: Some(_)
            }
        ));
        assert_eq!(profile.agent, SshAgentPreference::OnePassword);
        assert_eq!(
            profile.jump_host.as_deref(),
            Some("bastion1,ops@bastion2:2222")
        );
        let proxy = profile.proxy.as_ref().expect("proxy present");
        assert_eq!(proxy.kind, ProxyKind::HttpConnect);
        assert_eq!(proxy.host, "proxy.corp.local");
        assert_eq!(proxy.port, 8443);
        assert!(proxy.auth_required);

        // Proxy password NEVER appears in TOML; instead produces HostCredentialEdit::Store.
        let toml_str = toml::to_string(&profile).unwrap();
        assert!(!toml_str.contains("proxy-secret-val"));
        match draft.pending_proxy_credential_action(&profile) {
            Some(HostCredentialEdit::Store { key, secret }) => {
                assert_eq!(
                    key,
                    CredentialKey::proxy_password("proxy.corp.local", 8443, "corpuser")
                );
                assert_eq!(secret.expose(), "proxy-secret-val");
            }
            other => panic!("expected proxy Store edit, got {other:?}"),
        }

        // Environment tag populates SessionTarget.env_tag!
        let env = profile.environment.as_ref().expect("env present");
        assert_eq!(env.preset, EnvironmentPreset::Production);
        assert_eq!(env.watermark_text.as_deref(), Some("PROD-CLUSTER"));
        assert_eq!(profile.to_session_target().env_tag.as_deref(), Some("prod"));

        // Roundtrip back into HostEditorDraft preserves all fields.
        let reloaded = HostEditorDraft::from_profile(&profile);
        assert_eq!(reloaded.auth, HostAuthChoice::HardwareKey);
        assert!(reloaded.hardware_key_resident);
        assert_eq!(reloaded.agent_choice, HostAgentChoice::OnePassword);
        assert_eq!(reloaded.proxy_choice, HostProxyChoice::HttpConnect);
        assert_eq!(reloaded.proxy_host, "proxy.corp.local");
        assert_eq!(reloaded.proxy_port, "8443");
        assert_eq!(reloaded.env_choice, HostEnvironmentChoice::Production);
        assert_eq!(reloaded.env_watermark, "PROD-CLUSTER");
    }

    #[test]
    fn queued_prompts_advance_monotonic_prompt_seq() {
        let mut ui = SshUiState::new();
        let sid = SessionId::new();
        assert_eq!(ui.prompt_seq, 0);

        let make_auth = |req_id: u64| AuthPrompt {
            request_id: req_id,
            session_id: sid,
            host: "prod.example.com".into(),
            port: 22,
            username: "ops".into(),
            kind: pawsh_ssh::AuthPromptKind::Password,
            can_save: true,
            status_hint: None,
        };

        assert!(ui.enqueue_auth(make_auth(1), true));
        let seq1 = ui.prompt_seq;
        assert_eq!(seq1, 1);

        // Queueing a second prompt behind an active prompt must NOT bump seq until promoted.
        assert!(!ui.enqueue_auth(make_auth(2), true));
        assert_eq!(ui.prompt_seq, seq1);

        // Advancing promotes prompt #2 and strictly bumps prompt_seq so modal enter replays.
        assert!(ui.advance_auth_queue(true));
        let seq2 = ui.prompt_seq;
        assert!(seq2 > seq1);

        // Advancing with empty queue does not bump unnecessarily.
        assert!(!ui.advance_auth_queue(true));
        assert_eq!(ui.prompt_seq, seq2);

        // Host-key and hardware-touch prompts also bump prompt_seq monotonically.
        ui.set_hardware_touch(HardwareKeyTouchPrompt {
            session_id: sid,
            host: "prod.example.com".into(),
            key_type: "sk-ssh-ed25519@openssh.com".into(),
            application: "ssh:".into(),
            fingerprint: "SHA256:test".into(),
        });
        assert!(ui.prompt_seq > seq2);
        let seq3 = ui.prompt_seq;

        // `reset_all()` preserves monotonic counter so reactivating never collides with prior IDs.
        ui.reset_all();
        assert_eq!(ui.prompt_seq, seq3);
    }

    #[test]
    fn text_selection_replace_and_masked_secret_copy_protection() {
        let mut ui = SshUiState::new();
        // 1. Sidebar filter: select slice, copy it, and replace via paste/text_input.
        ui.sidebar_filter = "prod-web-01".into();
        ui.set_input_selection(SshInputFocus::SidebarFilter, Some(5), 8);
        assert_eq!(
            ui.copy_focused_selection(None, true).as_deref(),
            Some("web")
        );
        assert!(ui.handle_paste("api", None, true));
        assert_eq!(ui.sidebar_filter, "prod-api-01");
        assert_eq!(ui.input_selection(SshInputFocus::SidebarFilter), (None, 8));

        // 2. Host Editor port field replaces selection and enforces 5-digit cap.
        ui.open_new_host();
        ui.host_draft.port = "22".into();
        ui.set_input_selection(SshInputFocus::HostDraft(HostDraftField::Port), Some(0), 2);
        assert!(ui.handle_paste("222299", Some(crate::OVERLAY_HOST_EDITOR), true));
        assert_eq!(ui.host_draft.port, "22229");

        // 3. Host Editor secret field blocks copy while masked and allows copy once revealed.
        ui.host_draft.secret_input = "s3cr3t!".into();
        ui.host_draft.secret_visible = false;
        ui.set_input_selection(SshInputFocus::HostDraft(HostDraftField::Secret), Some(0), 7);
        assert_eq!(
            ui.copy_focused_selection(Some(crate::OVERLAY_HOST_EDITOR), true)
                .as_deref(),
            Some("")
        );
        ui.host_draft.secret_visible = true;
        assert_eq!(
            ui.copy_focused_selection(Some(crate::OVERLAY_HOST_EDITOR), true)
                .as_deref(),
            Some("s3cr3t!")
        );

        // 4. Auth modal masked secret blocks copy while hidden, allows replace on paste.
        let sid = SessionId::new();
        ui.enqueue_auth(
            AuthPrompt {
                request_id: 1,
                session_id: sid,
                host: "prod.example.com".into(),
                port: 22,
                username: "ops".into(),
                kind: pawsh_ssh::AuthPromptKind::Password,
                can_save: false,
                status_hint: None,
            },
            false,
        );
        ui.auth_input = "old-pass".into();
        ui.set_input_selection(SshInputFocus::AuthSecret, Some(0), 3);
        assert_eq!(
            ui.copy_focused_selection(Some(crate::OVERLAY_AUTH), true)
                .as_deref(),
            Some("")
        );
        assert!(ui.handle_paste("new", Some(crate::OVERLAY_AUTH), true));
        assert_eq!(ui.auth_input, "new-pass");

        // 5. Validation invalid_field highlights exact missing field.
        let mut draft = HostEditorDraft::new_blank();
        draft.hostname.clear();
        assert_eq!(draft.invalid_field(), Some(HostDraftField::Hostname));
        draft.hostname = "10.0.0.1".into();
        draft.username.clear();
        assert_eq!(draft.invalid_field(), Some(HostDraftField::Username));
        draft.username = "ops".into();
        draft.port = "99999".into();
        assert_eq!(draft.invalid_field(), Some(HostDraftField::Port));
    }

    #[test]
    fn host_draft_openssh_parity_roundtrip_parsing_and_badges() {
        // Parsing helpers: certificate_files, set_env, send_env
        let certs = parse_certificate_files(
            "~/.ssh/id_ed25519-cert.pub, \"/etc/ssh/corp,cert.pub\"\n~/.ssh/extra-cert.pub",
        );
        assert_eq!(
            certs,
            vec![
                PathBuf::from("~/.ssh/id_ed25519-cert.pub"),
                PathBuf::from("/etc/ssh/corp,cert.pub"),
                PathBuf::from("~/.ssh/extra-cert.pub"),
            ]
        );
        let formatted_certs = format_certificate_files(&certs);
        assert_eq!(parse_certificate_files(&formatted_certs), certs);

        let envs = parse_set_env(
            "COLORTERM=truecolor, MSG=\"hello, world\", EMPTY=, OPTS=a=1\nTEAM=core MODE=fast",
        )
        .expect("valid set_env");
        assert_eq!(
            envs,
            vec![
                ("COLORTERM".into(), "truecolor".into()),
                ("MSG".into(), "hello, world".into()),
                ("EMPTY".into(), String::new()),
                ("OPTS".into(), "a=1".into()),
                ("TEAM".into(), "core".into()),
                ("MODE".into(), "fast".into()),
            ]
        );
        let formatted_envs = format_set_env(&envs);
        assert_eq!(parse_set_env(&formatted_envs).unwrap(), envs);
        parse_set_env("MISSING_EQUALS").unwrap_err();
        parse_set_env("123BAD=val").unwrap_err();

        let send = parse_send_env("LANG, LC_* -LC_ALL\nCOLORTERM");
        assert_eq!(send, vec!["LANG", "LC_*", "-LC_ALL", "COLORTERM"]);
        assert_eq!(parse_send_env(&format_send_env(&send)), send);

        // Full HostEditorDraft -> SshProfile -> TOML -> SshProfile -> HostEditorDraft roundtrip
        let mut draft = HostEditorDraft::new_blank();
        draft.name = "ssm-prod".into();
        draft.hostname = "i-0123456789abcdef".into();
        draft.username = "ec2-user".into();
        draft.proxy_command =
            "aws ssm start-session --target %h --document-name AWS-StartSSHSession".into();
        draft.certificate_files = "~/.ssh/id_ed25519-cert.pub, ~/.ssh/alt-cert.pub".into();
        draft.forward_agent = true;
        draft.forward_x11 = true;
        draft.forward_x11_trusted = true;
        draft.set_env = "COLORTERM=truecolor, GREETING=\"hi there\"".into();
        draft.send_env = "LANG LC_* -LC_ALL".into();
        draft.gssapi_authentication = true;
        draft.gssapi_delegate_credentials = true;

        let profile = draft.validate_and_build().expect("valid OpenSSH profile");
        assert_eq!(
            profile.proxy_command.as_deref(),
            Some("aws ssm start-session --target %h --document-name AWS-StartSSHSession")
        );
        assert_eq!(
            profile.certificate_files,
            vec![
                PathBuf::from("~/.ssh/id_ed25519-cert.pub"),
                PathBuf::from("~/.ssh/alt-cert.pub"),
            ]
        );
        assert!(profile.forward_agent);
        assert!(profile.forward_x11);
        assert!(profile.forward_x11_trusted);
        assert_eq!(
            profile.set_env,
            vec![
                ("COLORTERM".into(), "truecolor".into()),
                ("GREETING".into(), "hi there".into()),
            ]
        );
        assert_eq!(profile.send_env, vec!["LANG", "LC_*", "-LC_ALL"]);
        assert!(profile.gssapi_authentication);
        assert!(profile.gssapi_delegate_credentials);

        let badges = profile_openssh_badges(&profile);
        assert_eq!(badges, vec!["ProxyCmd", "Cert", "X11*", "Env", "GSSAPI"]);
        assert!(profile_sidebar_subtitle(&profile).contains("ProxyCmd"));
        assert!(profile_sidebar_subtitle(&profile).contains("GSSAPI"));

        let encoded = toml::to_string(&profile).expect("encode toml");
        let decoded: SshProfile = toml::from_str(&encoded).expect("decode toml");
        assert_eq!(decoded, profile);

        let reloaded = HostEditorDraft::from_profile(&decoded);
        let rebuilt = reloaded.validate_and_build().expect("rebuilt profile");
        assert_eq!(rebuilt.proxy_command, profile.proxy_command);
        assert_eq!(rebuilt.certificate_files, profile.certificate_files);
        assert_eq!(rebuilt.forward_agent, profile.forward_agent);
        assert_eq!(rebuilt.forward_x11, profile.forward_x11);
        assert_eq!(rebuilt.forward_x11_trusted, profile.forward_x11_trusted);
        assert_eq!(rebuilt.set_env, profile.set_env);
        assert_eq!(rebuilt.send_env, profile.send_env);
        assert_eq!(rebuilt.gssapi_authentication, profile.gssapi_authentication);
        assert_eq!(
            rebuilt.gssapi_delegate_credentials,
            profile.gssapi_delegate_credentials
        );

        // Invalid SetEnv highlights SetEnv field directly
        let mut bad = HostEditorDraft::new_blank();
        bad.hostname = "10.0.0.1".into();
        bad.username = "ops".into();
        bad.set_env = "INVALID_PAIR".into();
        assert_eq!(bad.invalid_field(), Some(HostDraftField::SetEnv));
        bad.validate_and_build().unwrap_err();
    }

    #[test]
    fn key_manager_and_host_importer_keyboard_and_multiline_paste_routing() {
        let mut ui = SshUiState::new();

        // 1. Key Manager Generate tab: Tab cycles fields, masked passphrase blocks copy, Enter submits.
        ui.key_manager.active_tab = KeyManagerTab::Generate;
        ui.focused_input = Some(SshInputFocus::KeyManager(KeyManagerField::Filename));
        assert!(matches!(
            ui.handle_key_down(&ks("tab", None), Some(crate::OVERLAY_KEY_MANAGER), true),
            Some(InputOutcome::Repaint)
        ));
        assert_eq!(
            ui.focused_input,
            Some(SshInputFocus::KeyManager(KeyManagerField::Comment))
        );
        assert!(matches!(
            ui.handle_key_down(&ks("tab", None), Some(crate::OVERLAY_KEY_MANAGER), true),
            Some(InputOutcome::Repaint)
        ));
        assert_eq!(
            ui.focused_input,
            Some(SshInputFocus::KeyManager(KeyManagerField::Passphrase))
        );
        assert!(ui.handle_paste("my-pass", Some(crate::OVERLAY_KEY_MANAGER), true));
        assert_eq!(ui.key_manager.passphrase, "my-pass");
        ui.set_input_selection(
            SshInputFocus::KeyManager(KeyManagerField::Passphrase),
            Some(0),
            7,
        );
        assert_eq!(
            ui.copy_focused_selection(Some(crate::OVERLAY_KEY_MANAGER), true)
                .as_deref(),
            Some("")
        );
        assert!(matches!(
            ui.handle_key_down(&ks("enter", None), Some(crate::OVERLAY_KEY_MANAGER), true),
            Some(InputOutcome::SubmitGenerateKeyPair)
        ));
        assert!(matches!(
            ui.handle_key_down(&ks("escape", None), Some(crate::OVERLAY_KEY_MANAGER), true),
            Some(InputOutcome::CloseKeyManager)
        ));
        assert_eq!(ui.key_manager.passphrase, "");

        // 2. Host Importer PasteContent preserves multi-line CRLF/LF text and Enter inserts newline.
        ui.host_importer.input_mode = ImportInputMode::Paste;
        ui.focused_input = Some(SshInputFocus::ImportHosts(ImportHostsField::PasteContent));
        assert!(ui.handle_paste(
            "Label,Hostname,Port,Username\r\nweb,10.0.0.1,22,ops",
            Some(crate::OVERLAY_IMPORT_HOSTS),
            true
        ));
        assert_eq!(
            ui.host_importer.paste_content,
            "Label,Hostname,Port,Username\nweb,10.0.0.1,22,ops"
        );
        assert!(matches!(
            ui.handle_key_down(&ks("enter", None), Some(crate::OVERLAY_IMPORT_HOSTS), true),
            Some(InputOutcome::Repaint)
        ));
        assert!(ui.host_importer.paste_content.ends_with('\n'));
        assert!(matches!(
            ui.handle_key_down(&ks("escape", None), Some(crate::OVERLAY_IMPORT_HOSTS), true),
            Some(InputOutcome::CloseHostImporter)
        ));
    }

    #[test]
    fn host_editor_appearance_overrides_roundtrip_and_route_text_input() {
        let mut ui = SshUiState::new();
        ui.open_new_host();
        ui.host_draft.name = "prod-db".to_string();
        ui.host_draft.hostname = "db.prod.example.com".to_string();
        ui.host_draft.username = "ops".to_string();
        ui.host_draft.appearance.expanded = true;
        ui.host_draft.appearance.theme = Some("tokyo-night".to_string());
        ui.host_draft.appearance.font_size_tenths = Some(155);
        ui.host_draft.appearance.line_height_hundredths = Some(135);
        ui.host_draft.appearance.cursor_shape = Some(pawsh_core::CursorShape::Beam);
        ui.host_draft.appearance.cursor_blink = Some(false);
        ui.host_draft.appearance.opacity_pct = Some(86);
        ui.host_draft.appearance.background_image_fit =
            Some(pawsh_core::BackgroundImageFit::Contain);
        ui.host_draft.appearance.background_image_opacity_pct = Some(30);

        // Type into AppearanceFontFamily and AppearanceBackgroundImage via handle_text_input.
        ui.focused_input = Some(SshInputFocus::HostDraft(
            HostDraftField::AppearanceFontFamily,
        ));
        assert!(ui.handle_text_input("Fira Code", Some(crate::OVERLAY_HOST_EDITOR), true));
        assert_eq!(ui.host_draft.appearance.font_family.text(), "Fira Code");

        ui.focused_input = Some(SshInputFocus::HostDraft(
            HostDraftField::AppearanceBackgroundImage,
        ));
        assert!(ui.handle_text_input(
            "~/Pictures/prod.png",
            Some(crate::OVERLAY_HOST_EDITOR),
            true
        ));
        assert_eq!(
            ui.host_draft.appearance.background_image.text(),
            "~/Pictures/prod.png"
        );

        let profile = ui
            .host_draft
            .validate_and_build()
            .expect("valid profile with appearance");
        let ov = profile.appearance.as_ref().expect("appearance persisted");
        assert_eq!(ov.theme.as_deref(), Some("tokyo-night"));
        assert_eq!(ov.font_family.as_deref(), Some("Fira Code"));
        assert_eq!(ov.font_size, Some(15.5));
        assert_eq!(ov.line_height, Some(1.35));
        assert_eq!(ov.cursor_shape, Some(pawsh_core::CursorShape::Beam));
        assert_eq!(ov.cursor_blink, Some(false));
        assert_eq!(ov.opacity, Some(0.86));
        assert_eq!(ov.background_image.as_deref(), Some("~/Pictures/prod.png"));
        assert_eq!(ov.background_image_opacity, Some(0.30));
        assert_eq!(
            ov.background_image_fit,
            Some(pawsh_core::BackgroundImageFit::Contain)
        );

        let encoded = toml::to_string(&profile).expect("toml serialize");
        let decoded: SshProfile = toml::from_str(&encoded).expect("toml deserialize");
        assert_eq!(decoded.appearance, profile.appearance);

        let reloaded = HostEditorDraft::from_profile(&decoded);
        assert!(reloaded.appearance.expanded);
        assert_eq!(reloaded.appearance.to_overrides(), profile.appearance);
    }
}
