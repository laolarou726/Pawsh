//! SSH domain types, profile descriptors, interactive challenge models, and
//! [`pawsh_core::SessionTarget`] / [`pawsh_core::TransportControl`] / [`pawsh_core::TransportPluginEvent`]
//! conversion helpers owned exclusively by `pawsh-ssh`.

use crate::agent::SshAgentPreference;
use crate::reconnect::{ReconnectNotice, ReconnectPolicy};
use crate::tunnels::TunnelConfig;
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

/// [`TransportPluginEvent::kind`] emitted when a FIDO2/hardware security key requires physical touch or PIN.
pub const SSH_EVENT_HARDWARE_KEY_TOUCH_REQUIRED: &str = "ssh.hardware_key_touch_required";

/// [`TransportPluginEvent::kind`] emitted once a FIDO2/hardware security key touch interaction completes.
pub const SSH_EVENT_HARDWARE_KEY_TOUCH_CLEARED: &str = "ssh.hardware_key_touch_cleared";

/// [`TransportPluginEvent::kind`] emitted during seamless reconnect transitions.
pub const SSH_EVENT_RECONNECT_NOTICE: &str = "ssh.reconnect_notice";

/// [`TransportPluginEvent::kind`] emitted when an SSH channel request is denied or a credential
/// save to the OS keychain fails (surfaced as a bilingual terminal banner & notice).
pub const SSH_EVENT_SESSION_WARNING: &str = "ssh.session_warning";

/// [`TransportPluginEvent::kind`] emitted when a pending interactive SSH prompt expires or is
/// cancelled on the transport side so any stale UI prompt modal closes cleanly.
pub const SSH_EVENT_PROMPT_EXPIRED: &str = "ssh.prompt_expired";

/// [`TransportControl::kind`] sent back to resolve an active [`HostKeyPrompt`].
pub const SSH_CONTROL_HOST_KEY_RESPONSE: &str = "ssh.host_key_response";

/// [`TransportControl::kind`] sent back to resolve an active [`AuthPrompt`].
pub const SSH_CONTROL_AUTH_RESPONSE: &str = "ssh.auth_response";

/// [`TransportControl::kind`] instructing a live SSH transport to trigger an immediate reconnect attempt.
pub const SSH_CONTROL_RECONNECT_NOW: &str = "ssh.reconnect_now";

/// [`TransportControl::kind`] cancelling an in-progress seamless reconnect loop.
pub const SSH_CONTROL_CANCEL_RECONNECT: &str = "ssh.cancel_reconnect";

/// [`TransportControl::kind`] cancelling an in-progress FIDO2 hardware key touch wait (`CTAPHID_CANCEL`).
pub const SSH_CONTROL_CANCEL_HARDWARE_TOUCH: &str = "ssh.cancel_hardware_touch";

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

/// Network proxy protocol used to tunnel the outer SSH TCP connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyKind {
    HttpConnect,
    Socks5,
}

/// Optional HTTP CONNECT or SOCKS5 proxy configuration for an [`SshProfile`].
///
/// Proxy passwords are NEVER stored in plaintext config — when `auth_required` is `true`,
/// they are resolved from [`crate::CredentialStore`] via [`crate::CredentialKey::proxy_password`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub auth_required: bool,
}

/// Semantic environment tier for visual isolation (preventing Prod vs Dev operational errors).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentPreset {
    Production,
    Staging,
    #[default]
    Development,
    Testing,
    Sandbox,
    Custom(String),
}

impl EnvironmentPreset {
    /// Canonical lowercase environment slug (matches `pawsh-core` preset IDs).
    pub fn slug(&self) -> &str {
        match self {
            Self::Production => "prod",
            Self::Staging => "staging",
            Self::Development => "dev",
            Self::Testing => "testing",
            Self::Sandbox => "sandbox",
            Self::Custom(name) => name.as_str(),
        }
    }

    pub fn default_label(&self) -> &str {
        match self {
            Self::Production => "PROD",
            Self::Staging => "STAGING",
            Self::Development => "DEV",
            Self::Testing => "TEST",
            Self::Sandbox => "SANDBOX",
            Self::Custom(name) => name.as_str(),
        }
    }

    pub fn default_color(&self) -> Option<&'static str> {
        match self {
            Self::Production => Some("#E5484D"),
            Self::Staging => Some("#F5A623"),
            Self::Development => Some("#30A46C"),
            Self::Testing => Some("#3B82F6"),
            Self::Sandbox => Some("#A855F7"),
            Self::Custom(_) => None,
        }
    }
}

/// Visual environment isolation metadata stored on an [`SshProfile`].
///
/// Uses integer `watermark_opacity_pct` (`0..=35`) so `SshEnvironmentTag` and `SshProfile`
/// remain strictly `Eq` and serialize deterministically without floating-point noise.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshEnvironmentTag {
    pub preset: EnvironmentPreset,
    pub label: Option<String>,
    pub top_bar_color: Option<String>,
    pub border_accent_color: Option<String>,
    pub watermark_text: Option<String>,
    /// Watermark opacity percentage clamped to `0..=35` (default `6` => `0.06`).
    pub watermark_opacity_pct: u8,
    pub enabled: bool,
}

impl Default for SshEnvironmentTag {
    fn default() -> Self {
        Self::from_preset(EnvironmentPreset::Development)
    }
}

impl SshEnvironmentTag {
    pub fn from_preset(preset: EnvironmentPreset) -> Self {
        let color = preset.default_color().map(str::to_string);
        let (watermark, opacity_pct) = match &preset {
            EnvironmentPreset::Production => (Some("PRODUCTION".to_string()), 6),
            EnvironmentPreset::Staging => (Some("STAGING".to_string()), 5),
            EnvironmentPreset::Development => (Some("DEV".to_string()), 4),
            EnvironmentPreset::Testing => (Some("TESTING".to_string()), 4),
            EnvironmentPreset::Sandbox => (Some("SANDBOX".to_string()), 4),
            EnvironmentPreset::Custom(name) => (Some(name.to_ascii_uppercase()), 5),
        };
        Self {
            label: Some(preset.default_label().to_string()),
            top_bar_color: color.clone(),
            border_accent_color: color,
            watermark_text: watermark,
            watermark_opacity_pct: opacity_pct,
            enabled: true,
            preset,
        }
    }

    #[inline]
    pub fn watermark_opacity(&self) -> f32 {
        f32::from(self.watermark_opacity_pct.min(35)) / 100.0
    }

    pub fn effective_label(&self) -> &str {
        self.label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.preset.default_label())
    }

    pub fn effective_top_bar_color(&self) -> Option<&str> {
        self.top_bar_color
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.preset.default_color())
    }

    pub fn effective_border_color(&self) -> Option<&str> {
        self.border_accent_color
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.effective_top_bar_color())
    }

    /// Converts this SSH profile environment tag into a clamped [`pawsh_core::EnvironmentVisualStyle`]
    /// for UI chrome/border/watermark rendering.
    pub fn to_visual_style(&self) -> pawsh_core::EnvironmentVisualStyle {
        let mut style = pawsh_core::EnvironmentVisualStyle::preset(self.preset.slug())
            .unwrap_or_else(|| pawsh_core::EnvironmentVisualStyle {
                id: self.preset.slug().to_ascii_lowercase(),
                label: self.effective_label().to_ascii_uppercase(),
                ..pawsh_core::EnvironmentVisualStyle::dev()
            });
        style.label = self.effective_label().to_string();
        if let Some(hex) = self.effective_top_bar_color()
            && let Ok(rgb) = pawsh_core::parse_hex_color(hex)
        {
            style.titlebar_tint = Some(rgb);
            style.tab_accent = Some(rgb);
        }
        if let Some(hex) = self.effective_border_color()
            && let Ok(rgb) = pawsh_core::parse_hex_color(hex)
        {
            style.border_color = Some(rgb);
        }
        if let Some(ref wm) = self.watermark_text {
            let trimmed = wm.trim();
            style.watermark_text = (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        style.watermark_opacity = self.watermark_opacity();
        style.clamped()
    }
}

/// Authentication strategy for an SSH session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SshAuthMethod {
    /// Try SSH agent, then configured/default private keys (incl. FIDO2 `*_sk`), then interactive password/KBI.
    #[default]
    Auto,
    /// Authenticate via the platform/1Password SSH agent (`SSH_AUTH_SOCK` / Windows OpenSSH agent / Pageant).
    Agent,
    /// Authenticate using a private key file on disk (supports software keys and OpenSSH FIDO2 `sk-*` key handles).
    PrivateKey {
        path: PathBuf,
        #[serde(default)]
        passphrase_protected: bool,
    },
    /// Authenticate using a FIDO2/YubiKey hardware security key (`sk-ssh-ed25519` / `sk-ecdsa-sha2-nistp256`),
    /// either via an explicit key-handle file (`id_ed25519_sk` / `id_ecdsa_sk`) or resident key via agent.
    HardwareKey {
        #[serde(default)]
        key_path: Option<PathBuf>,
        #[serde(default)]
        resident: bool,
    },
    /// Prompt interactively for a password (never persisted in plaintext config).
    Password,
    /// Use SSH keyboard-interactive challenge-response prompts.
    KeyboardInteractive,
}

/// Opt-in per-host remote shell-integration bootstrap strategy for SSH sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteShellIntegrationMode {
    /// Do not inject or install remote shell integration (default, opt-in only).
    #[default]
    Off,
    /// Bootstrap OSC 133 + OSC 7 + OSC 1337 integration in-memory over the interactive
    /// SSH channel at login without writing any files to the remote host.
    InjectMemory,
    /// Atomically install Pawsh's integration script into `~/.config/pawsh/shell-integration.sh`
    /// on the remote host and source it for the session (explicit user opt-in).
    InstallRemote,
}

impl RemoteShellIntegrationMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::InjectMemory, Self::InstallRemote];

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::InjectMemory => 1,
            Self::InstallRemote => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::InjectMemory,
            2 => Self::InstallRemote,
            _ => Self::Off,
        }
    }

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::InjectMemory => "inject_memory",
            Self::InstallRemote => "install_remote",
        }
    }

    #[inline]
    pub const fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }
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

/// OpenSSH `StrictHostKeyChecking` policy controlling how unknown and changed server host keys
/// are handled during SSH handshake verification.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrictHostKeyChecking {
    /// Prompt interactively (TOFU for unknown keys, MITM alert for changed keys).
    #[default]
    Ask,
    /// Automatically reject unknown and changed host keys without prompting (`yes`).
    Yes,
    /// Auto-accept and record unknown host keys, but automatically refuse changed keys (`accept-new`).
    AcceptNew,
    /// Bypass host-key verification with a loud warning log (`no` / `off`).
    No,
}

impl StrictHostKeyChecking {
    /// Parses an OpenSSH `StrictHostKeyChecking` value (`yes`, `accept-new`, `no`, `off`, `ask`).
    pub fn parse_openssh(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(Self::Yes),
            "accept-new" | "accept_new" => Some(Self::AcceptNew),
            "no" | "off" | "false" => Some(Self::No),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }

    pub const fn as_openssh_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Yes => "yes",
            Self::AcceptNew => "accept-new",
            Self::No => "no",
        }
    }
}

/// OpenSSH `RequestTTY` directive controlling PTY allocation for interactive shells and `RemoteCommand`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestTty {
    /// Allocate a PTY for interactive shells, skip PTY when `RemoteCommand` is set (`auto`).
    #[default]
    Auto,
    /// Allocate a PTY whenever running in a terminal session (`yes`).
    Yes,
    /// Never allocate a PTY (`no`).
    No,
    /// Always force PTY allocation, including with `RemoteCommand` (`force`).
    Force,
}

impl RequestTty {
    /// Parses an OpenSSH `RequestTTY` value (`yes`, `no`, `force`, `auto`).
    pub fn parse_openssh(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => Some(Self::Yes),
            "no" | "false" => Some(Self::No),
            "force" => Some(Self::Force),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Returns whether a remote PTY should be requested for this session.
    #[inline]
    pub const fn should_request_pty(self, has_remote_command: bool) -> bool {
        match self {
            Self::No => false,
            Self::Yes | Self::Force => true,
            Self::Auto => !has_remote_command,
        }
    }
}

/// OpenSSH `AddKeysToAgent` policy controlling whether unlocked private keys are added to
/// a reachable SSH agent after authentication.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AddKeysToAgent {
    #[default]
    No,
    Yes,
    Confirm {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lifetime_secs: Option<u32>,
    },
    Ask {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lifetime_secs: Option<u32>,
    },
    Timed {
        lifetime_secs: u32,
    },
}

impl AddKeysToAgent {
    #[inline]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::No)
    }

    #[inline]
    pub const fn lifetime_secs(self) -> Option<u32> {
        match self {
            Self::No | Self::Yes => None,
            Self::Confirm { lifetime_secs } | Self::Ask { lifetime_secs } => lifetime_secs,
            Self::Timed { lifetime_secs } => Some(lifetime_secs),
        }
    }

    #[inline]
    pub const fn requires_confirmation(self) -> bool {
        matches!(self, Self::Confirm { .. } | Self::Ask { .. })
    }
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
    /// Additional ordered OpenSSH `IdentityFile` candidates (supplementing `identity_file`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_files: Vec<PathBuf>,
    #[serde(default)]
    pub jump_host: Option<String>,
    /// Optional OpenSSH `ProxyCommand` subprocess template (`%h`, `%p`, `%r`, `%n`, `%%`)
    /// for AWS SSM, `cloudflared`, Tailscale, Teleport, and custom bastions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_command: Option<String>,
    /// Optional HTTP CONNECT or SOCKS5 proxy for the outer TCP connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    /// Explicit OpenSSH `CertificateFile` paths paired with private keys (supplementing automatic `*-cert.pub`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub certificate_files: Vec<PathBuf>,
    /// SSH agent preference (Auto / System / 1Password / custom `IdentityAgent` / Disabled).
    #[serde(default)]
    pub agent: SshAgentPreference,
    #[serde(default)]
    pub forward_agent: bool,
    /// OpenSSH `ForwardX11` directive enabling X11 channel forwarding on interactive sessions.
    #[serde(default, skip_serializing_if = "is_false")]
    pub forward_x11: bool,
    /// OpenSSH `ForwardX11Trusted` directive.
    #[serde(default, skip_serializing_if = "is_false")]
    pub forward_x11_trusted: bool,
    /// OpenSSH `ForwardX11Timeout` directive in seconds for untrusted X11 forwarding.
    /// `None` defaults to 1200 seconds (20 minutes) per OpenSSH; `Some(0)` disables timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_x11_timeout: Option<u64>,
    /// OpenSSH `SetEnv` explicit `NAME=VALUE` pairs sent on SSH channel startup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set_env: Vec<(String, String)>,
    /// OpenSSH `SendEnv` local environment variable glob patterns (including `-pattern` removals).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub send_env: Vec<String>,
    /// OpenSSH `GSSAPIAuthentication` preference (parsed cleanly; pure-Rust build uses [`crate::transport::gssapi::GssapiProvider`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub gssapi_authentication: bool,
    /// OpenSSH `GSSAPIDelegateCredentials` preference.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gssapi_delegate_credentials: bool,
    /// OpenSSH `StrictHostKeyChecking` policy (`ask` | `yes` | `accept-new` | `no`).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub strict_host_key_checking: StrictHostKeyChecking,
    /// OpenSSH `UserKnownHostsFile` paths (`None` = default `~/.ssh/known_hosts`; `Some([])` = `none`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_known_hosts_files: Option<Vec<PathBuf>>,
    /// OpenSSH `GlobalKnownHostsFile` read-only paths (`None` = unset; `Some([])` = `none`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_known_hosts_files: Option<Vec<PathBuf>>,
    /// OpenSSH `HostKeyAlias` alternate hostname key used for `known_hosts` lookup/storage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key_alias: Option<String>,
    /// OpenSSH `ConnectTimeout` in seconds (`None` = transport default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_secs: Option<u64>,
    /// OpenSSH `ConnectionAttempts` bounded retry count on initial refusal/timeout (`1..=10`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_attempts: Option<u8>,
    /// OpenSSH `RemoteCommand` executed on connect instead of an interactive login shell
    /// (supports `%h`, `%n`, `%p`, `%r`, `%u`, `%d`, `%%` token expansion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_command: Option<String>,
    /// OpenSSH `RequestTTY` controlling PTY allocation (`auto` | `yes` | `no` | `force`).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub request_tty: RequestTty,
    /// OpenSSH `AddKeysToAgent` policy (`no` | `yes` | `confirm` | `ask` | `<time>`).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub add_keys_to_agent: AddKeysToAgent,
    /// OpenSSH `Ciphers` specification (explicit comma list or `+`/`-`/`^` modifier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ciphers: Option<String>,
    /// OpenSSH `KexAlgorithms` specification (explicit comma list or `+`/`-`/`^` modifier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kex_algorithms: Option<String>,
    /// OpenSSH `HostKeyAlgorithms` specification (explicit comma list or `+`/`-`/`^` modifier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key_algorithms: Option<String>,
    /// OpenSSH `MACs` specification (explicit comma list or `+`/`-`/`^` modifier).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macs: Option<String>,
    /// OpenSSH `PubkeyAcceptedAlgorithms` (and `PubkeyAcceptedKeyTypes`) specification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pubkey_accepted_algorithms: Option<String>,
    /// OpenSSH `Tag` directive value attached to this host for `Match tagged` evaluation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_tag: Option<String>,
    /// Per-host opt-in legacy crypto compatibility toggle enabling SHA-1 host/pubkeys (`ssh-rsa`),
    /// legacy DH SHA-1 KEX (`diffie-hellman-group1-sha1`, `diffie-hellman-group14-sha1`,
    /// `diffie-hellman-group-exchange-sha1`), AES-CBC ciphers, and `hmac-sha1` MACs for older
    /// routers/switches/embedded devices. Strictly `false` by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub legacy_compatibility: bool,
    /// Optional non-secret per-host TOTP (RFC 6238) MFA metadata.
    /// The shared secret is NEVER stored here — it lives exclusively in the OS keychain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totp: Option<crate::totp::TotpConfig>,
    #[serde(default = "default_keepalive_secs")]
    pub keepalive_interval_secs: Option<u64>,
    /// Maximum unanswered keepalives before declaring connection dead (`ServerAliveCountMax`, default `3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepalive_max: Option<usize>,
    /// Optional per-host seamless reconnect policy override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectPolicy>,
    /// Optional visual environment isolation metadata (Prod / Staging / Dev / Custom).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<SshEnvironmentTag>,
    /// Optional per-host terminal appearance overrides (theme, font, cursor, opacity, background image).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<pawsh_core::AppearanceOverrides>,
    /// Optional host-attached port forwarding tunnels (`-L`, `-R`, `-D`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tunnels: Vec<TunnelConfig>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    /// Optional per-host `TERM` value sent in SSH `pty-req` (overrides global `terminal.term`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    #[serde(default)]
    pub startup_command: Option<String>,
    /// Opt-in per-host remote shell-integration bootstrap mode (`off`, `inject_memory`, `install_remote`).
    #[serde(default, skip_serializing_if = "is_default_value")]
    pub remote_shell_integration: RemoteShellIntegrationMode,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub source: SshProfileSource,
    /// OpenSSH `Host` alias linked to this profile when synced with `~/.ssh/config` or an `Include` file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_config_alias: Option<String>,
    /// Source OpenSSH config file backing this profile (e.g. `~/.ssh/config` or `config.d/work.conf`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_config_file: Option<PathBuf>,
    /// When `true`, Pawsh edits/deletions write back to the linked OpenSSH hosts file and external
    /// file changes reconcile back into this profile.
    #[serde(default)]
    pub sync_with_ssh_config: bool,
}

fn default_ssh_port() -> u16 {
    22
}

fn is_default_value<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "required by serde skip_serializing_if callback signature"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

#[allow(
    clippy::unnecessary_wraps,
    reason = "required by serde default callback for Option<u64>"
)]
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
            identity_files: Vec::new(),
            jump_host: None,
            proxy_command: None,
            proxy: None,
            certificate_files: Vec::new(),
            agent: SshAgentPreference::Auto,
            forward_agent: false,
            forward_x11: false,
            forward_x11_trusted: false,
            forward_x11_timeout: None,
            set_env: Vec::new(),
            send_env: Vec::new(),
            gssapi_authentication: false,
            gssapi_delegate_credentials: false,
            strict_host_key_checking: StrictHostKeyChecking::Ask,
            user_known_hosts_files: None,
            global_known_hosts_files: None,
            host_key_alias: None,
            connect_timeout_secs: None,
            connection_attempts: None,
            remote_command: None,
            request_tty: RequestTty::Auto,
            add_keys_to_agent: AddKeysToAgent::No,
            ciphers: None,
            kex_algorithms: None,
            host_key_algorithms: None,
            macs: None,
            pubkey_accepted_algorithms: None,
            ssh_tag: None,
            legacy_compatibility: false,
            totp: None,
            keepalive_interval_secs: default_keepalive_secs(),
            keepalive_max: None,
            reconnect: None,
            environment: None,
            appearance: None,
            tunnels: Vec::new(),
            group: None,
            favorite: false,
            tags: Vec::new(),
            color_tag: None,
            term: None,
            startup_command: None,
            remote_shell_integration: RemoteShellIntegrationMode::Off,
            notes: None,
            source: SshProfileSource::UserSaved,
            ssh_config_alias: None,
            ssh_config_file: None,
            sync_with_ssh_config: false,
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

    /// Resolves the effective `TERM` value for SSH `pty-req`, preferring this profile's
    /// explicit `term` override, then `default_term`, and finally `"xterm-256color"`.
    pub fn effective_term(&self, default_term: &str) -> String {
        if let Some(ref custom) = self.term
            && let Some(clean) = sanitize_ssh_term(custom)
        {
            return clean;
        }
        if let Some(clean) = sanitize_ssh_term(default_term) {
            return clean;
        }
        DEFAULT_SSH_TERM.to_string()
    }

    /// Returns the bounded initial connection attempt count (`1..=10`, default `1`).
    #[inline]
    pub fn effective_connection_attempts(&self) -> u8 {
        self.connection_attempts.unwrap_or(1).clamp(1, 10)
    }

    /// Resolves the effective TCP/SSH connect timeout, honoring `ConnectTimeout` when set.
    #[inline]
    pub fn effective_connect_timeout(&self, fallback: std::time::Duration) -> std::time::Duration {
        self.connect_timeout_secs
            .filter(|&secs| secs > 0)
            .map_or(fallback, std::time::Duration::from_secs)
    }

    /// Returns the `(host, port)` tuple used for `known_hosts` lookup and persistence,
    /// honoring OpenSSH `HostKeyAlias` (bare alias with default port 22) when configured.
    pub fn effective_known_hosts_target(&self) -> (&str, u16) {
        if let Some(alias) = self
            .host_key_alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            (alias, 22)
        } else {
            (self.host.as_str(), self.port)
        }
    }

    /// Resolves and expands OpenSSH `%` tokens in [`Self::remote_command`], if configured.
    ///
    /// Returns `None` when unset, empty, or explicitly `"none"`.
    pub fn resolved_remote_command(&self) -> Option<String> {
        let raw = self.remote_command.as_deref()?.trim();
        if raw.is_empty() || raw.eq_ignore_ascii_case("none") {
            return None;
        }
        let alias = self
            .ssh_config_alias
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(self.name.as_str());
        let local_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "root".to_string());
        let home_dir = dirs::home_dir();
        Some(expand_remote_command_tokens(
            raw,
            alias,
            &self.host,
            self.port,
            &self.username,
            &local_user,
            home_dir.as_deref(),
        ))
    }

    /// Encodes this [`SshProfile`] as a transport-agnostic [`SessionTarget`] (`transport_id = "ssh"`).
    pub fn to_session_target(&self) -> SessionTarget {
        let addr = self.display_address();
        let label = if self.name.is_empty() {
            addr.clone()
        } else {
            self.name.clone()
        };
        let color_tag = self.color_tag.clone().or_else(|| {
            self.environment
                .as_ref()
                .filter(|e| e.enabled)
                .and_then(|e| e.effective_top_bar_color().map(str::to_string))
        });
        let env_tag = self
            .environment
            .as_ref()
            .filter(|e| e.enabled)
            .map(|e| e.preset.slug().trim().to_string())
            .filter(|s| !s.is_empty());
        let payload = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        SessionTarget {
            transport_id: SSH_TRANSPORT_ID.to_string(),
            label,
            subtitle: Some(addr),
            icon_path: Some("icons/server.svg".to_string()),
            color_tag,
            env_tag,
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

/// Default SSH `pty-req` terminal type when neither profile nor global config specifies one.
pub const DEFAULT_SSH_TERM: &str = "xterm-256color";

/// Expands OpenSSH `%` tokens (`%h`, `%n`, `%p`, `%r`, `%u`, `%d`, `%%`) inside `RemoteCommand`.
pub fn expand_remote_command_tokens(
    raw: &str,
    alias: &str,
    hostname: &str,
    port: u16,
    remote_user: &str,
    local_user: &str,
    home_dir: Option<&std::path::Path>,
) -> String {
    let mut out = String::with_capacity(raw.len() + 16);
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.peek().copied() {
                Some('h') => {
                    chars.next();
                    out.push_str(hostname);
                }
                Some('n') => {
                    chars.next();
                    out.push_str(alias);
                }
                Some('p') => {
                    chars.next();
                    out.push_str(&port.to_string());
                }
                Some('r') => {
                    chars.next();
                    out.push_str(remote_user);
                }
                Some('u') => {
                    chars.next();
                    out.push_str(local_user);
                }
                Some('d') => {
                    chars.next();
                    if let Some(home) = home_dir {
                        out.push_str(&home.to_string_lossy());
                    }
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(other) => {
                    chars.next();
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Validates and sanitizes an SSH `TERM` value (`1..=64` ASCII graphic chars, no whitespace/NUL).
pub fn sanitize_ssh_term(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
    {
        Some(trimmed.to_string())
    } else {
        None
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
    /// FIDO2 / CTAP2 hardware security key PIN entry (`authenticatorClientPin`).
    Fido2Pin {
        key_type: String,
        application: String,
        fingerprint: String,
    },
}

/// Interactive prompt requesting credentials from the UI during SSH authentication.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthPrompt {
    pub request_id: u64,
    pub session_id: SessionId,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    pub kind: AuthPromptKind,
    #[serde(default)]
    pub can_save: bool,
    #[serde(default)]
    pub status_hint: Option<String>,
}

/// User response to an [`AuthPrompt`].
#[derive(Clone, PartialEq, Eq)]
pub enum AuthResponse {
    Submit(String),
    SubmitAndSave(String),
    Cancel,
}

impl AuthResponse {
    /// Extracts the submitted secret wrapped in a zeroizing [`crate::SecretString`]
    /// alongside whether the user requested saving it to the OS credential store.
    pub fn into_secret_and_save(self) -> Option<(crate::credentials::SecretString, bool)> {
        match self {
            Self::Submit(secret) => Some((crate::credentials::SecretString::new(secret), false)),
            Self::SubmitAndSave(secret) => {
                Some((crate::credentials::SecretString::new(secret), true))
            }
            Self::Cancel => None,
        }
    }
}

impl fmt::Debug for AuthResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Submit(_) => f.write_str("AuthResponse::Submit([REDACTED])"),
            Self::SubmitAndSave(_) => f.write_str("AuthResponse::SubmitAndSave([REDACTED])"),
            Self::Cancel => f.write_str("AuthResponse::Cancel"),
        }
    }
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
    /// Triggers an immediate reconnect attempt (skipping backoff wait if currently reconnecting).
    ReconnectNow,
    /// Cancels an active seamless reconnect retry loop.
    CancelReconnect,
    /// Cancels an in-progress FIDO2 hardware security key touch wait (`CTAPHID_CANCEL`).
    CancelHardwareTouch,
}

impl SshTransportControl {
    /// Wraps this SSH control command into a transport-agnostic [`TransportControl`].
    pub fn into_transport_control(self) -> TransportControl {
        let kind = match &self {
            Self::HostKeyResponse { .. } => SSH_CONTROL_HOST_KEY_RESPONSE,
            Self::AuthResponse { .. } => SSH_CONTROL_AUTH_RESPONSE,
            Self::ReconnectNow => SSH_CONTROL_RECONNECT_NOW,
            Self::CancelReconnect => SSH_CONTROL_CANCEL_RECONNECT,
            Self::CancelHardwareTouch => SSH_CONTROL_CANCEL_HARDWARE_TOUCH,
        };
        TransportControl::new(kind, self)
    }

    /// Extracts an [`SshTransportControl`] from an opaque [`TransportControl`].
    pub fn from_transport_control(control: &TransportControl) -> Option<Self> {
        control.downcast_ref::<Self>().cloned()
    }
}

pawsh_core::define_catalog! {
    /// Bilingual (`en` + `zh-CN`) translation catalog for SSH session notices & warnings.
    pub catalog SshNoticeKey (namespace = "ssh_notice") {
        AgentForwardingDenied => "agent_forwarding_denied" (fn agent_forwarding_denied(host)) {
            en: "SSH server denied agent forwarding for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的代理转发请求",
        },
        X11ForwardingDenied => "x11_forwarding_denied" (fn x11_forwarding_denied(host)) {
            en: "SSH server denied X11 forwarding for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的 X11 转发请求",
        },
        EnvVarsRejected => "env_vars_rejected" (fn env_vars_rejected(host, vars)) {
            en: "SSH server rejected environment variables on {host}: {vars}",
            zh_cn: "SSH 服务器拒绝了 {host} 上的环境变量：{vars}",
        },
        PtyAllocationDenied => "pty_allocation_denied" (fn pty_allocation_denied(host)) {
            en: "SSH server denied PTY allocation for {host}",
            zh_cn: "SSH 服务器拒绝了 {host} 的 PTY 分配请求",
        },
        CredentialSaveFailed => "credential_save_failed" (fn credential_save_failed(backend, detail)) {
            en: "Could not save SSH credential to {backend}: {detail}",
            zh_cn: "无法将 SSH 凭据保存到 {backend}：{detail}",
        },
        PromptTimedOut => "prompt_timed_out" (fn prompt_timed_out(secs)) {
            en: "SSH interactive prompt timed out after {secs}s",
            zh_cn: "SSH 交互式提示在 {secs} 秒后超时",
        },
        RemoteShellIntegrationFailed => "remote_shell_integration_failed" (fn remote_shell_integration_failed(host, detail)) {
            en: "Remote shell integration install failed on {host}: {detail}",
            zh_cn: "在 {host} 上安装远程 Shell 集成失败：{detail}",
        },
        TotpAutoFilled => "totp_auto_filled" (fn totp_auto_filled(host)) {
            en: "Auto-filled TOTP code for {host}",
            zh_cn: "已为 {host} 自动填充 TOTP 动态验证码",
        },
        TotpAutoFillRejected => "totp_auto_fill_rejected" (fn totp_auto_fill_rejected(host)) {
            en: "Auto-filled TOTP code was rejected by {host}. Enter code manually.",
            zh_cn: "{host} 拒绝了自动填充的 TOTP 验证码，请手动输入。",
        },
        Fido2PinInvalid => "fido2_pin_invalid" {
            en: "Incorrect FIDO2 PIN. Please try again.",
            zh_cn: "FIDO2 PIN 错误，请重试。",
        },
    }
}

/// Specific non-fatal warning surfaced for an SSH session (channel request denials or OS keychain
/// save failures).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SshSessionWarningKind {
    AgentForwardingDenied,
    X11ForwardingDenied,
    EnvVarsRejected { vars: Vec<String> },
    PtyAllocationDenied,
    CredentialSaveFailed { backend: String, detail: String },
    RemoteShellIntegrationFailed { detail: String },
}

/// Session-scoped SSH warning payload carried by [`SshPluginEvent::SessionWarning`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshSessionWarning {
    pub session_id: SessionId,
    pub host: String,
    pub kind: SshSessionWarningKind,
}

impl SshSessionWarning {
    /// Formats a localized user-facing warning message for `locale` (`en` or `zh-CN`).
    pub fn localized_message(&self, locale: pawsh_core::Locale) -> String {
        match &self.kind {
            SshSessionWarningKind::AgentForwardingDenied => {
                SshNoticeKey::agent_forwarding_denied(&self.host).format_static(locale)
            }
            SshSessionWarningKind::X11ForwardingDenied => {
                SshNoticeKey::x11_forwarding_denied(&self.host).format_static(locale)
            }
            SshSessionWarningKind::EnvVarsRejected { vars } => {
                let joined = vars.join(", ");
                SshNoticeKey::env_vars_rejected(&self.host, &joined).format_static(locale)
            }
            SshSessionWarningKind::PtyAllocationDenied => {
                SshNoticeKey::pty_allocation_denied(&self.host).format_static(locale)
            }
            SshSessionWarningKind::CredentialSaveFailed { backend, detail } => {
                SshNoticeKey::credential_save_failed(backend, detail).format_static(locale)
            }
            SshSessionWarningKind::RemoteShellIntegrationFailed { detail } => {
                SshNoticeKey::remote_shell_integration_failed(&self.host, detail)
                    .format_static(locale)
            }
        }
    }
}

/// Typed interactive events emitted by [`crate::SshTransport`] over
/// [`pawsh_core::SessionControlEvent::PluginEvent`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshPluginEvent {
    HostKeyChallenge(HostKeyPrompt),
    AuthChallenge(AuthPrompt),
    HardwareKeyTouchRequired {
        session_id: SessionId,
        host: String,
        key_type: String,
        application: String,
        fingerprint: String,
    },
    HardwareKeyTouchCleared {
        session_id: SessionId,
    },
    ReconnectNotice(ReconnectNotice),
    SessionWarning(SshSessionWarning),
    PromptExpired {
        session_id: SessionId,
        request_id: u64,
    },
}

impl SshPluginEvent {
    /// Wraps this SSH event into a transport-agnostic [`TransportPluginEvent`].
    pub fn into_plugin_event(self, session_id: SessionId) -> TransportPluginEvent {
        let kind = match &self {
            Self::HostKeyChallenge(_) => SSH_EVENT_HOST_KEY_CHALLENGE,
            Self::AuthChallenge(_) => SSH_EVENT_AUTH_CHALLENGE,
            Self::HardwareKeyTouchRequired { .. } => SSH_EVENT_HARDWARE_KEY_TOUCH_REQUIRED,
            Self::HardwareKeyTouchCleared { .. } => SSH_EVENT_HARDWARE_KEY_TOUCH_CLEARED,
            Self::ReconnectNotice(_) => SSH_EVENT_RECONNECT_NOTICE,
            Self::SessionWarning(_) => SSH_EVENT_SESSION_WARNING,
            Self::PromptExpired { .. } => SSH_EVENT_PROMPT_EXPIRED,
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
        if let Some(notice) = event.downcast_ref::<ReconnectNotice>() {
            return Some(Self::ReconnectNotice(notice.clone()));
        }
        if let Some(warning) = event.downcast_ref::<SshSessionWarning>() {
            return Some(Self::SessionWarning(warning.clone()));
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
            port: 22,
            username: "ops".into(),
            kind: AuthPromptKind::Password,
            can_save: true,
            status_hint: None,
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
        assert_eq!(profile.forward_x11_timeout, None);
        assert_eq!(profile.appearance, None);
    }

    #[test]
    fn ssh_profile_appearance_overrides_roundtrip_through_json_and_session_target() {
        let mut profile = SshProfile::new("prod-web", "prod.example.com", "deploy");
        profile.appearance = Some(pawsh_core::AppearanceOverrides {
            theme: Some("tokyo-night".to_string()),
            font_family: Some("Fira Code".to_string()),
            font_size: Some(15.0),
            line_height: Some(1.32),
            cursor_shape: Some(pawsh_core::CursorShape::Beam),
            cursor_blink: Some(false),
            opacity: Some(0.86),
            background_image: Some("~/bg/prod.png".to_string()),
            background_image_opacity: Some(0.28),
            background_image_fit: Some(pawsh_core::BackgroundImageFit::Cover),
        });

        let target = profile.to_session_target();
        assert_eq!(target.profile_id(), Some(profile.id.as_str()));
        assert_eq!(target.appearance_overrides(), profile.appearance);

        let decoded = SshProfile::from_session_target(&target).expect("decode ssh profile");
        assert_eq!(decoded.appearance, profile.appearance);
    }

    #[test]
    fn ssh_environment_tag_populates_session_target_env_tag_and_visual_style() {
        let mut profile = SshProfile::new("prod-db", "10.0.0.5", "admin");
        let mut env = SshEnvironmentTag::from_preset(EnvironmentPreset::Production);
        env.top_bar_color = Some("#DC2626".into());
        env.watermark_opacity_pct = 8;
        profile.environment = Some(env.clone());

        let target = profile.to_session_target();
        assert_eq!(target.env_tag.as_deref(), Some("prod"));
        assert_eq!(target.color_tag.as_deref(), Some("#DC2626"));

        let style = env.to_visual_style();
        assert_eq!(style.id, "prod");
        assert!(style.require_broadcast_confirm);
        assert_eq!(style.watermark_text.as_deref(), Some("PRODUCTION"));
        assert!((style.watermark_opacity - 0.08).abs() < 1e-6);
    }

    #[test]
    fn remote_shell_integration_mode_defaults_off_roundtrips_and_localizes_warnings() {
        // Legacy JSON missing `remote_shell_integration` defaults safely to Off.
        let legacy: SshProfile = serde_json::from_value(serde_json::json!({
            "id": "legacy-host",
            "name": "Legacy",
            "host": "10.0.0.2",
            "username": "ops"
        }))
        .expect("legacy json");
        assert_eq!(
            legacy.remote_shell_integration,
            RemoteShellIntegrationMode::Off
        );

        // Off is skipped during serialization so existing profiles stay compact.
        let encoded_off = serde_json::to_value(&legacy).expect("serialize off");
        assert!(encoded_off.get("remote_shell_integration").is_none());

        for (mode, slug) in [
            (RemoteShellIntegrationMode::Off, "off"),
            (RemoteShellIntegrationMode::InjectMemory, "inject_memory"),
            (RemoteShellIntegrationMode::InstallRemote, "install_remote"),
        ] {
            assert_eq!(
                RemoteShellIntegrationMode::from_index(mode.to_index()),
                mode
            );
            assert_eq!(mode.as_str(), slug);

            let mut profile = SshProfile::new("srv", "10.0.0.9", "root");
            profile.remote_shell_integration = mode;
            let decoded =
                SshProfile::from_session_target(&profile.to_session_target()).expect("roundtrip");
            assert_eq!(decoded.remote_shell_integration, mode);
        }

        let warn = SshSessionWarning {
            session_id: SessionId::new(),
            host: "prod-1".into(),
            kind: SshSessionWarningKind::RemoteShellIntegrationFailed {
                detail: "permission denied".into(),
            },
        };
        let en = warn.localized_message(pawsh_core::Locale::En);
        let zh = warn.localized_message(pawsh_core::Locale::ZhCn);
        assert!(en.contains("prod-1") && en.contains("permission denied"));
        assert!(zh.contains("prod-1") && zh.contains("permission denied"));
    }

    #[test]
    fn sanitize_ssh_term_matches_local_term_validation_and_rejects_path_separators() {
        assert_eq!(sanitize_ssh_term("pawsh").as_deref(), Some("pawsh"));
        assert_eq!(
            sanitize_ssh_term("  xterm-256color  ").as_deref(),
            Some("xterm-256color")
        );
        assert_eq!(
            sanitize_ssh_term("tmux+256color.v1_test").as_deref(),
            Some("tmux+256color.v1_test")
        );
        // Reject path separators (`/`, `\`), whitespace, control bytes, empty, and >64 chars.
        assert_eq!(sanitize_ssh_term("xterm/evil"), None);
        assert_eq!(sanitize_ssh_term("../pawsh"), None);
        assert_eq!(sanitize_ssh_term(r"xterm\evil"), None);
        assert_eq!(sanitize_ssh_term("xterm 256"), None);
        assert_eq!(sanitize_ssh_term("xterm\0"), None);
        assert_eq!(sanitize_ssh_term(""), None);
        assert_eq!(sanitize_ssh_term(&"a".repeat(65)), None);
    }
}
