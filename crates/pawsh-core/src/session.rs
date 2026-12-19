use crate::id::{ProfileId, SessionId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Configuration for spawning a local PTY shell session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalShellConfig {
    /// Explicit shell executable path; `None` selects the OS default shell.
    pub program: Option<String>,
    /// Optional shell arguments (e.g. `["-l"]`).
    pub args: Vec<String>,
    /// Initial working directory; `None` inherits the user's home or process cwd.
    pub working_dir: Option<PathBuf>,
    /// Extra environment variables injected into the PTY process.
    pub env: BTreeMap<String, String>,
}

/// Authentication strategy for an SSH session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SshAuthMethod {
    /// Try SSH agent, then configured/default private keys, then interactive password/KBI.
    #[default]
    Auto,
    /// Authenticate via the platform SSH agent (`SSH_AUTH_SOCK` / Windows OpenSSH agent / Pageant).
    Agent,
    /// Authenticate using a private key file on disk.
    PrivateKey {
        path: PathBuf,
        #[serde(default)]
        passphrase_protected: bool,
    },
    /// Prompt interactively for a password (never persisted in plaintext config).
    Password,
    /// Use SSH keyboard-interactive challenge-response prompts.
    KeyboardInteractive,
}

/// Origin of an [`SshProfile`] entry shown in the SSH sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SshProfileSource {
    #[default]
    UserSaved,
    ImportedSshConfig,
    QuickConnect,
}

/// Connection profile for an SSH host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshProfile {
    pub id: ProfileId,
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth: SshAuthMethod,
    #[serde(default)]
    pub identity_file: Option<PathBuf>,
    #[serde(default)]
    pub jump_host: Option<String>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default = "default_keepalive_secs")]
    pub keepalive_interval_secs: Option<u64>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    #[serde(default)]
    pub startup_command: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub source: SshProfileSource,
}

fn default_ssh_port() -> u16 {
    22
}

fn default_keepalive_secs() -> Option<u64> {
    Some(30)
}

impl SshProfile {
    pub fn new(
        name: impl Into<String>,
        host: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            id: ProfileId::new(),
            name: name.into(),
            host: host.into(),
            port: default_ssh_port(),
            username: username.into(),
            auth: SshAuthMethod::Auto,
            identity_file: None,
            jump_host: None,
            forward_agent: false,
            keepalive_interval_secs: default_keepalive_secs(),
            group: None,
            favorite: false,
            tags: Vec::new(),
            color_tag: None,
            startup_command: None,
            notes: None,
            source: SshProfileSource::UserSaved,
        }
    }

    /// Formats `user@host` (or `user@host:port` when port != 22).
    pub fn display_address(&self) -> String {
        if self.port == 22 {
            format!("{}@{}", self.username, self.host)
        } else {
            format!("{}@{}:{}", self.username, self.host, self.port)
        }
    }
}

/// Target endpoint for a terminal session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ConnectionTarget {
    LocalShell(LocalShellConfig),
    Ssh(SshProfile),
}

impl ConnectionTarget {
    pub fn local_default() -> Self {
        Self::LocalShell(LocalShellConfig::default())
    }

    pub fn is_ssh(&self) -> bool {
        matches!(self, Self::Ssh(_))
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::LocalShell(cfg) => cfg
                .program
                .as_deref()
                .and_then(|p| std::path::Path::new(p).file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("Local Shell")
                .to_string(),
            Self::Ssh(profile) => {
                if profile.name.is_empty() {
                    profile.display_address()
                } else {
                    profile.name.clone()
                }
            }
        }
    }
}

/// Lifecycle state of a session transport.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionState {
    Connecting,
    Authenticating,
    Connected,
    Reconnecting { attempt: u32 },
    Disconnected { reason: Option<String> },
    Failed { error: String },
}

/// Reason a host key prompt is being shown to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostKeyStatus {
    /// Host is not yet present in `known_hosts`.
    Unknown,
    /// Host key differs from the stored fingerprint (potential MITM warning).
    Mismatch { expected_fingerprint: String },
}

/// Interactive prompt requesting user confirmation of an SSH server's host key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeyPrompt {
    pub request_id: u64,
    pub session_id: SessionId,
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint_sha256: String,
    pub status: HostKeyStatus,
}

/// User decision in response to a [`HostKeyPrompt`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostKeyDecision {
    AcceptOnce,
    AcceptAndSave,
    Reject,
}

/// Specific kind of interactive SSH authentication challenge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthPromptKind {
    Password,
    KeyPassphrase {
        key_path: PathBuf,
    },
    KeyboardInteractive {
        instruction: String,
        prompt: String,
        echo: bool,
    },
}

/// Interactive prompt requesting credentials from the UI during SSH authentication.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthPrompt {
    pub request_id: u64,
    pub session_id: SessionId,
    pub host: String,
    pub username: String,
    pub kind: AuthPromptKind,
}

/// User response to an [`AuthPrompt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthResponse {
    Submit(String),
    Cancel,
}

/// Asynchronous events emitted by a [`crate::SessionTransport`] back to the session controller / UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// Raw VT/ANSI byte stream received from the PTY or SSH channel.
    Output(Vec<u8>),
    /// Transport lifecycle state transition.
    StateChanged(ConnectionState),
    /// Window/tab title update (e.g. OSC 0/2).
    TitleChanged(String),
    /// Terminal bell notification (BEL / 0x07).
    Bell,
    /// SSH server presented an unknown or changed host key requiring user decision.
    HostKeyChallenge(HostKeyPrompt),
    /// SSH server requires interactive credentials (password, key passphrase, or KBI).
    AuthChallenge(AuthPrompt),
    /// Remote or local process terminated cleanly with an optional exit status.
    Exited { code: Option<i32> },
    /// Non-fatal or fatal transport error message.
    Error(String),
}
