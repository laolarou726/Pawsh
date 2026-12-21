//! Interactive UI state, Add/Edit Host draft validation, cached sidebar filtering/sorting,
//! and GPUI keyboard/paste input routing for `pawsh-plugin-ssh`.

use crate::quick_connect::{parse_quick_connect_target, profile_matches_query};
use gpui::{App, Keystroke, SharedString};
use pawsh_core::SessionId;
use pawsh_ssh::{
    AuthPrompt, CredentialKey, EnvironmentPreset, HostKeyDecision, HostKeyPrompt, ProfileId,
    ProxyConfig, ProxyKind, ReconnectNotice, SecretString, SshAgentPreference, SshAuthMethod,
    SshEnvironmentTag, SshProfile, SshProfileSource,
};
use pawsh_ui::{TextEditOutcome, TextEditState};
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroize;

/// Identifies which text input inside `pawsh.ssh` currently receives keyboard typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SshInputFocus {
    SidebarFilter,
    HostDraft(HostDraftField),
    AuthSecret,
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
    StartupCommand = 7,
    Secret = 8,
    CustomAgentPath = 9,
    ProxyHost = 10,
    ProxyPort = 11,
    ProxyUsername = 12,
    ProxyPassword = 13,
    EnvCustomLabel = 14,
    EnvCustomColor = 15,
    EnvWatermark = 16,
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
    ConnectProfile(Arc<SshProfile>),
    ConnectProfileInSplit(Arc<SshProfile>),
    ConnectQuickTarget(String),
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
    // Feature 13: Seamless reconnect settings & quick controls
    SetReconnectEnabled(bool),
    SetReconnectOnWake(bool),
    SetReconnectOnNetworkChange(bool),
    SetReconnectMaxAttempts(u32),
    TriggerReconnectNow(SessionId),
    CancelSessionReconnect(SessionId),
    DismissReconnectNotice(SessionId),
    // Cross-plugin quick links (SFTP / Tunnels)
    OpenSftpForSession {
        session_id: Option<SessionId>,
        title: String,
    },
    OpenTunnelsView {
        session_id: Option<SessionId>,
    },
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
    pub favorite: bool,
    pub color_tag: Option<String>,
    pub jump_host: String,
    pub startup_command: String,
    pub secret_input: String,
    pub secret_visible: bool,
    pub has_saved_secret: bool,
    pub clear_saved_secret: bool,
    pub sync_with_ssh_config: bool,
    pub original_ssh_alias: Option<String>,
    pub ssh_config_file: Option<PathBuf>,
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
            favorite: false,
            color_tag: None,
            jump_host: String::new(),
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
            favorite: profile.favorite,
            color_tag: profile.color_tag.clone(),
            jump_host: profile.jump_host.clone().unwrap_or_default(),
            startup_command: profile.startup_command.clone().unwrap_or_default(),
            secret_input: String::new(),
            secret_visible: false,
            has_saved_secret: false,
            clear_saved_secret: false,
            sync_with_ssh_config: profile.sync_with_ssh_config,
            original_ssh_alias: profile.ssh_config_alias.clone(),
            ssh_config_file: profile.ssh_config_file.clone(),
            validation_error: None,
        }
    }

    /// Wipes any typed secrets (host password / key passphrase / proxy password) from memory.
    pub fn zeroize_secret(&mut self) {
        self.secret_input.zeroize();
        self.secret_input.shrink_to_fit();
        self.secret_visible = false;
        self.proxy_password.zeroize();
        self.proxy_password.shrink_to_fit();
        self.proxy_password_visible = false;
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
        }
    }

    pub fn field_value_mut(&mut self, field: HostDraftField) -> &mut String {
        match field {
            HostDraftField::Name => &mut self.name,
            HostDraftField::Hostname => &mut self.hostname,
            HostDraftField::Port => &mut self.port,
            HostDraftField::Username => &mut self.username,
            HostDraftField::Group => &mut self.group,
            HostDraftField::IdentityFile => &mut self.identity_file,
            HostDraftField::JumpHost => &mut self.jump_host,
            HostDraftField::StartupCommand => &mut self.startup_command,
            HostDraftField::Secret => &mut self.secret_input,
            HostDraftField::CustomAgentPath => &mut self.custom_agent_path,
            HostDraftField::ProxyHost => &mut self.proxy_host,
            HostDraftField::ProxyPort => &mut self.proxy_port,
            HostDraftField::ProxyUsername => &mut self.proxy_username,
            HostDraftField::ProxyPassword => &mut self.proxy_password,
            HostDraftField::EnvCustomLabel => &mut self.env_custom_label,
            HostDraftField::EnvCustomColor => &mut self.env_custom_color,
            HostDraftField::EnvWatermark => &mut self.env_watermark,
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
        if self.proxy_choice != HostProxyChoice::None {
            fields.push(HostDraftField::ProxyHost);
            fields.push(HostDraftField::ProxyPort);
            fields.push(HostDraftField::ProxyUsername);
            fields.push(HostDraftField::ProxyPassword);
        }
        if self.env_choice != HostEnvironmentChoice::None {
            if self.env_choice == HostEnvironmentChoice::Custom {
                fields.push(HostDraftField::EnvCustomLabel);
            }
            fields.push(HostDraftField::EnvCustomColor);
            fields.push(HostDraftField::EnvWatermark);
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
        if self.env_choice == HostEnvironmentChoice::Custom
            && self.env_custom_label.trim().is_empty()
        {
            return Some(HostDraftField::EnvCustomLabel);
        }
        None
    }

    /// Validates draft fields and produces a complete [`SshProfile`] ready to persist.
    pub fn validate_and_build(&self) -> Result<SshProfile, String> {
        let hostname = self.hostname.trim();
        if hostname.is_empty() {
            return Err(t_fallback(
                "ssh.editor.err_hostname_required",
                "Hostname or IP address is required.",
            ));
        }
        if hostname.chars().any(char::is_whitespace) {
            return Err(t_fallback(
                "ssh.editor.err_hostname_whitespace",
                "Hostname must not contain whitespace.",
            ));
        }

        let username = self.username.trim();
        if username.is_empty() {
            return Err(t_fallback(
                "ssh.editor.err_username_required",
                "Username is required.",
            ));
        }

        let port_str = self.port.trim();
        let port: u16 = if port_str.is_empty() {
            22
        } else {
            port_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| {
                    t_fallback(
                        "ssh.editor.err_port_range",
                        "Port must be a number between 1 and 65535.",
                    )
                })?
        };

        let (auth, identity_file) = match self.auth {
            HostAuthChoice::Agent => (SshAuthMethod::Agent, None),
            HostAuthChoice::Password => (SshAuthMethod::Password, None),
            HostAuthChoice::PrivateKey => {
                let raw_path = self.identity_file.trim();
                if raw_path.is_empty() {
                    return Err(t_fallback(
                        "ssh.editor.err_identity_required",
                        "Identity file path is required when using Private Key auth.",
                    ));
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
                    return Err(t_fallback(
                        "ssh.editor.err_custom_agent_required",
                        "Custom SSH agent socket/pipe path is required when Custom agent is selected.",
                    ));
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
                    return Err(t_fallback(
                        "ssh.editor.err_proxy_host_required",
                        "Proxy host is required when proxy routing is enabled.",
                    ));
                }
                if p_host.chars().any(char::is_whitespace) {
                    return Err(t_fallback(
                        "ssh.editor.err_proxy_host_whitespace",
                        "Proxy host must not contain whitespace.",
                    ));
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
                        .ok_or_else(|| {
                            t_fallback(
                                "ssh.editor.err_proxy_port_range",
                                "Proxy port must be a number between 1 and 65535.",
                            )
                        })?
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
                            return Err(t_fallback(
                                "ssh.editor.err_env_label_required",
                                "Custom environment label is required when Custom environment is selected.",
                            ));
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
        profile.agent = agent;
        profile.proxy = proxy;
        profile.environment = environment;
        profile.group = {
            let g = self.group.trim();
            if g.is_empty() {
                None
            } else {
                Some(g.to_string())
            }
        };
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

#[inline]
fn t_fallback(key: &str, fallback: &str) -> String {
    let localized = pawsh_core::t(key);
    if localized.as_ref() == key {
        fallback.to_string()
    } else {
        localized.into_owned()
    }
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
}

/// High-level result produced by keyboard/paste input routing in [`SshUiState`].
#[derive(Clone, Debug)]
pub enum InputOutcome {
    /// UI state changed locally; host should trigger a repaint.
    Repaint,
    /// Host Editor validated and produced a profile plus optional OS credential edits.
    SaveHostDraft {
        profile: Box<SshProfile>,
        credential_edit: Option<HostCredentialEdit>,
        proxy_credential_edit: Option<HostCredentialEdit>,
        original_ssh_alias: Option<String>,
        original_ssh_file: Option<PathBuf>,
    },
    /// Host Editor cancelled.
    CancelHostEditor,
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

    pub fn close_host_editor(&mut self) {
        if matches!(self.focused_input, Some(SshInputFocus::HostDraft(_))) {
            self.focused_input = None;
        }
        self.clear_host_draft_selections();
        self.host_draft.zeroize_secret();
        self.host_draft.clear_saved_secret = false;
        self.host_draft.clear_saved_proxy_password = false;
        self.host_draft.validation_error = None;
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
        if text_changed {
            match focus {
                SshInputFocus::SidebarFilter => {
                    self.sidebar_filter = edit.text().to_string();
                }
                SshInputFocus::HostDraft(field) => {
                    *self.host_draft.field_value_mut(field) = edit.text().to_string();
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
                        let original_ssh_alias = self.host_draft.original_ssh_alias.clone();
                        let original_ssh_file = self.host_draft.ssh_config_file.clone();
                        self.close_host_editor();
                        Some(InputOutcome::SaveHostDraft {
                            profile: Box::new(profile),
                            credential_edit,
                            proxy_credential_edit,
                            original_ssh_alias,
                            original_ssh_file,
                        })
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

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
        assert!(draft.validate_and_build().is_err());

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
}
