//! SSH domain types, profile descriptors, interactive challenge models, and
//! [`pawsh_core::SessionTarget`] / [`pawsh_core::TransportControl`] / [`pawsh_core::TransportPluginEvent`]
//! conversion helpers owned exclusively by `pawsh-ssh`.

use pawsh_core::{
    SessionId, SessionTarget, TransportControl, TransportError, TransportPluginEvent,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use uuid::Uuid;

/// Transport scheme identifier owned by the SSH transport & plugin (`"ssh"`).
pub const SSH_TRANSPORT_ID: &str = "ssh";

/// [`TransportPluginEvent::kind`] emitted when an SSH server presents an unknown or changed host key.
pub const SSH_EVENT_HOST_KEY_CHALLENGE: &str = "ssh.host_key_challenge";

/// [`TransportPluginEvent::kind`] emitted when an SSH server requests interactive credentials.
pub const SSH_EVENT_AUTH_CHALLENGE: &str = "ssh.auth_challenge";

/// [`TransportControl::kind`] sent back to resolve an active [`HostKeyPrompt`].
pub const SSH_CONTROL_HOST_KEY_RESPONSE: &str = "ssh.host_key_response";

/// [`TransportControl::kind`] sent back to resolve an active [`AuthPrompt`].
pub const SSH_CONTROL_AUTH_RESPONSE: &str = "ssh.auth_response";

/// Stable identifier for a saved or imported SSH profile (slug or UUID string).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(pub String);

impl ProfileId {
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

    /// Computes a deterministic 64-bit FNV-1a hash suitable for zero-allocation GPUI tuple `ElementId`s.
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

impl Default for ProfileId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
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
    #[serde(default)]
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

    /// Returns the preferred human-readable display name (`name`, falling back to `user@host[:port]`).
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            self.display_address()
        } else {
            self.name.clone()
        }
    }

    /// Encodes this [`SshProfile`] as a transport-agnostic [`SessionTarget`] (`transport_id = "ssh"`).
    pub fn to_session_target(&self) -> SessionTarget {
        let addr = self.display_address();
        let label = if self.name.is_empty() {
            addr.clone()
        } else {
            self.name.clone()
        };
        let payload = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        SessionTarget {
            transport_id: SSH_TRANSPORT_ID.to_string(),
            label,
            subtitle: Some(addr),
            icon_path: Some("icons/server.svg".to_string()),
            color_tag: self.color_tag.clone(),
            payload,
        }
    }

    /// Decodes an [`SshProfile`] from a [`SessionTarget`] whose `transport_id == "ssh"`.
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        if target.transport_id != SSH_TRANSPORT_ID {
            return Err(TransportError::Unsupported(format!(
                "SshTransport requires transport_id='{SSH_TRANSPORT_ID}', got '{}'",
                target.transport_id
            )));
        }
        target.decode_payload::<Self>().map_err(|err| {
            TransportError::ConnectionFailed(format!("invalid SSH profile payload: {err}"))
        })
    }
}

/// Returns `true` when `target` targets the `"ssh"` transport scheme.
#[inline]
pub fn is_ssh_target(target: &SessionTarget) -> bool {
    target.transport_id == SSH_TRANSPORT_ID
}

/// Reason a host key prompt is being shown to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostKeyStatus {
    /// Host is not yet present in `known_hosts`.
    Unknown,
    /// Host key differs from the stored fingerprint (potential MITM warning).
    Mismatch { expected_fingerprint: String },
}

/// Alias for [`HostKeyStatus`] for clarity across UI and transport layers.
pub type HostKeyPromptKind = HostKeyStatus;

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

/// Alias for [`HostKeyDecision`] describing the action taken for a known_hosts prompt.
pub type SshKnownHostAction = HostKeyDecision;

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

/// Typed SSH control commands sent from the UI plugin to a running [`crate::SshTransport`]
/// via [`pawsh_core::SessionTransport::send_control`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshTransportControl {
    HostKeyResponse {
        request_id: u64,
        decision: HostKeyDecision,
    },
    AuthResponse {
        request_id: u64,
        response: AuthResponse,
    },
}

impl SshTransportControl {
    /// Wraps this SSH control command into a transport-agnostic [`TransportControl`].
    pub fn into_transport_control(self) -> TransportControl {
        let kind = match &self {
            Self::HostKeyResponse { .. } => SSH_CONTROL_HOST_KEY_RESPONSE,
            Self::AuthResponse { .. } => SSH_CONTROL_AUTH_RESPONSE,
        };
        TransportControl::new(kind, self)
    }

    /// Extracts an [`SshTransportControl`] from an opaque [`TransportControl`].
    pub fn from_transport_control(control: &TransportControl) -> Option<Self> {
        control.downcast_ref::<Self>().cloned()
    }
}

/// Typed interactive events emitted by [`crate::SshTransport`] over
/// [`pawsh_core::SessionControlEvent::PluginEvent`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshPluginEvent {
    HostKeyChallenge(HostKeyPrompt),
    AuthChallenge(AuthPrompt),
}

impl SshPluginEvent {
    /// Wraps this SSH challenge into a transport-agnostic [`TransportPluginEvent`].
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        let kind = match &self {
            Self::HostKeyChallenge(_) => SSH_EVENT_HOST_KEY_CHALLENGE,
            Self::AuthChallenge(_) => SSH_EVENT_AUTH_CHALLENGE,
        };
        TransportPluginEvent::new(SSH_TRANSPORT_ID, session_id, kind, self)
    }

    /// Extracts an [`SshPluginEvent`] from an opaque [`TransportPluginEvent`].
    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.transport_id != SSH_TRANSPORT_ID {
            return None;
        }
        if let Some(ev) = event.downcast_ref::<Self>() {
            return Some(ev.clone());
        }
        if let Some(prompt) = event.downcast_ref::<HostKeyPrompt>() {
            return Some(Self::HostKeyChallenge(prompt.clone()));
        }
        if let Some(prompt) = event.downcast_ref::<AuthPrompt>() {
            return Some(Self::AuthChallenge(prompt.clone()));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_profile_roundtrips_through_session_target() {
        let mut profile = SshProfile::new("prod-api", "10.0.1.42", "deploy");
        profile.port = 2222;
        profile.group = Some("Production".into());
        profile.color_tag = Some("accent".into());
        profile.favorite = true;
        profile.auth = SshAuthMethod::PrivateKey {
            path: PathBuf::from("/Users/dev/.ssh/id_prod"),
            passphrase_protected: true,
        };

        let target = profile.to_session_target();
        assert!(is_ssh_target(&target));
        assert_eq!(target.transport_id, "ssh");
        assert_eq!(target.label, "prod-api");
        assert_eq!(target.subtitle.as_deref(), Some("deploy@10.0.1.42:2222"));
        assert_eq!(target.icon_path.as_deref(), Some("icons/server.svg"));
        assert_eq!(target.color_tag.as_deref(), Some("accent"));

        let decoded = SshProfile::from_session_target(&target).expect("decode SshProfile");
        assert_eq!(decoded, profile);

        let local = SessionTarget::local_default();
        assert!(!is_ssh_target(&local));
        assert!(matches!(
            SshProfile::from_session_target(&local),
            Err(TransportError::Unsupported(_))
        ));
    }

    #[test]
    fn ssh_transport_control_and_plugin_event_roundtrip() {
        let sid = SessionId::new();
        let hk_ctrl = SshTransportControl::HostKeyResponse {
            request_id: 7,
            decision: HostKeyDecision::AcceptAndSave,
        };
        let raw_ctrl = hk_ctrl.clone().into_transport_control();
        assert_eq!(raw_ctrl.kind, SSH_CONTROL_HOST_KEY_RESPONSE);
        assert_eq!(
            SshTransportControl::from_transport_control(&raw_ctrl),
            Some(hk_ctrl)
        );

        let auth_prompt = AuthPrompt {
            request_id: 9,
            session_id: sid,
            host: "bastion.local".into(),
            username: "ops".into(),
            kind: AuthPromptKind::Password,
        };
        let ev = SshPluginEvent::AuthChallenge(auth_prompt.clone()).into_plugin_event(sid);
        assert_eq!(ev.transport_id, SSH_TRANSPORT_ID);
        assert_eq!(ev.kind, SSH_EVENT_AUTH_CHALLENGE);
        assert_eq!(
            SshPluginEvent::from_plugin_event(&ev),
            Some(SshPluginEvent::AuthChallenge(auth_prompt))
        );
    }

    #[test]
    fn ssh_profile_deserializes_legacy_minimal_host_json() {
        let raw = serde_json::json!({
            "id": "prod-1",
            "name": "Prod",
            "host": "10.0.0.1",
            "username": "ubuntu"
        });
        let profile: SshProfile = serde_json::from_value(raw).expect("legacy host json");
        assert_eq!(profile.id, ProfileId::from_slug("prod-1"));
        assert_eq!(profile.port, 22);
        assert_eq!(profile.keepalive_interval_secs, Some(30));
        assert_eq!(profile.source, SshProfileSource::UserSaved);
        assert_eq!(profile.auth, SshAuthMethod::Auto);
    }
}
