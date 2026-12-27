//! Capabilities, user-approved per-plugin permissions, domain/path allow-list validation,
//! and optional Ed25519 package signature verification (`ring::signature::ED25519`) for
//! Pawsh's external plugin runtime.

use crate::api::RuntimeError;
use bitflags::bitflags;
use pawsh_core::PluginId;
use pawsh_plugin_api::PluginCapabilities;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Filename of persisted per-plugin capability/domain/path approvals under `<config_dir>/plugins/`.
pub const EXTERNAL_PERMISSIONS_FILENAME: &str = "external-permissions.json";

/// Optional detached signature sidecar filename inside an external plugin directory.
pub const PLUGIN_SIGNATURE_FILENAME: &str = "plugin.sig";

bitflags! {
    /// Fine-grained capabilities enforceable per external plugin (manifest-requested and
    /// live-toggleable by users in Preferences -> Plugins).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct ExternalCapabilities: u32 {
        /// Read bounded, redacted scrollback lines from a terminal session.
        const TERMINAL_READ    = 1 << 0;
        /// Send text to a terminal session (permission-gated + respects env-isolation).
        const TERMINAL_WRITE   = 1 << 1;
        /// Subscribe to session opened/closed/focused/title/cwd/command-finished events.
        const SESSION_EVENTS   = 1 << 2;
        /// Render declarative UI panels and drawers natively in GPUI.
        const DECLARATIVE_UI   = 1 << 3;
        /// Contribute status-bar items (label, icon, tooltip, click action).
        const STATUS_BAR       = 1 << 4;
        /// Register Command Palette entries.
        const COMMAND_PALETTE  = 1 << 5;
        /// Perform real outbound HTTPS requests restricted to approved domain allow-lists.
        const NETWORK_IO       = 1 << 6;
        /// Read local files restricted to canonicalized approved directory allow-lists.
        const FILESYSTEM_READ  = 1 << 7;
        /// Register keybindings for plugin commands.
        const KEYBINDINGS      = 1 << 8;
        /// Register custom terminal output row highlight rules.
        const ROW_HIGHLIGHTER  = 1 << 9;
        /// Register Quick Connect entries.
        const QUICK_CONNECT    = 1 << 10;
        /// Declare plugin settings schemas.
        const SETTINGS_UI      = 1 << 11;
        /// Emit non-blocking toast notifications.
        const OVERLAY_UI       = 1 << 12;
    }
}

/// Risk level shown alongside each capability in the Install & Permission Approval Modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRisk {
    Low,
    Moderate,
    High,
}

/// Enumerated external capability descriptors for UI display and per-permission toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExternalCapabilityKind {
    TerminalRead,
    TerminalWrite,
    SessionEvents,
    DeclarativeUi,
    StatusBar,
    CommandPalette,
    NetworkIo,
    FilesystemRead,
    Keybindings,
    RowHighlighter,
    QuickConnect,
    SettingsUi,
    OverlayUi,
}

impl ExternalCapabilityKind {
    /// Ordered list of all external capabilities.
    pub const ALL: &'static [Self] = &[
        Self::TerminalRead,
        Self::TerminalWrite,
        Self::SessionEvents,
        Self::DeclarativeUi,
        Self::StatusBar,
        Self::CommandPalette,
        Self::NetworkIo,
        Self::FilesystemRead,
        Self::Keybindings,
        Self::RowHighlighter,
        Self::QuickConnect,
        Self::SettingsUi,
        Self::OverlayUi,
    ];

    /// Converts this enum variant to its single-bit [`ExternalCapabilities`] flag.
    pub const fn bit(self) -> ExternalCapabilities {
        match self {
            Self::TerminalRead => ExternalCapabilities::TERMINAL_READ,
            Self::TerminalWrite => ExternalCapabilities::TERMINAL_WRITE,
            Self::SessionEvents => ExternalCapabilities::SESSION_EVENTS,
            Self::DeclarativeUi => ExternalCapabilities::DECLARATIVE_UI,
            Self::StatusBar => ExternalCapabilities::STATUS_BAR,
            Self::CommandPalette => ExternalCapabilities::COMMAND_PALETTE,
            Self::NetworkIo => ExternalCapabilities::NETWORK_IO,
            Self::FilesystemRead => ExternalCapabilities::FILESYSTEM_READ,
            Self::Keybindings => ExternalCapabilities::KEYBINDINGS,
            Self::RowHighlighter => ExternalCapabilities::ROW_HIGHLIGHTER,
            Self::QuickConnect => ExternalCapabilities::QUICK_CONNECT,
            Self::SettingsUi => ExternalCapabilities::SETTINGS_UI,
            Self::OverlayUi => ExternalCapabilities::OVERLAY_UI,
        }
    }

    /// Canonical manifest / API name (`"TERMINAL_READ"`, `"NETWORK_IO"`, etc.).
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::TerminalRead => "TERMINAL_READ",
            Self::TerminalWrite => "TERMINAL_WRITE",
            Self::SessionEvents => "SESSION_EVENTS",
            Self::DeclarativeUi => "DECLARATIVE_UI",
            Self::StatusBar => "STATUS_BAR",
            Self::CommandPalette => "COMMAND_PALETTE",
            Self::NetworkIo => "NETWORK_IO",
            Self::FilesystemRead => "FILESYSTEM_READ",
            Self::Keybindings => "KEYBINDINGS",
            Self::RowHighlighter => "ROW_HIGHLIGHTER",
            Self::QuickConnect => "QUICK_CONNECT",
            Self::SettingsUi => "SETTINGS_UI",
            Self::OverlayUi => "OVERLAY_UI",
        }
    }

    /// Security risk classification for approval prompts.
    pub const fn risk(self) -> CapabilityRisk {
        match self {
            Self::TerminalWrite | Self::NetworkIo | Self::FilesystemRead => CapabilityRisk::High,
            Self::TerminalRead | Self::SessionEvents => CapabilityRisk::Moderate,
            Self::DeclarativeUi
            | Self::StatusBar
            | Self::CommandPalette
            | Self::Keybindings
            | Self::RowHighlighter
            | Self::QuickConnect
            | Self::SettingsUi
            | Self::OverlayUi => CapabilityRisk::Low,
        }
    }

    /// Parses a canonical or alias capability string.
    pub fn parse(raw: &str) -> Option<Self> {
        let key: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, '_' | '-' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "terminalread" | "scrollbackread" => Some(Self::TerminalRead),
            "terminalwrite" | "terminalsend" => Some(Self::TerminalWrite),
            "sessionevents" | "sessionhooks" | "hooks" => Some(Self::SessionEvents),
            "declarativeui" | "panels" | "panelui" | "sidebarui" | "sidebar" => {
                Some(Self::DeclarativeUi)
            }
            "statusbar" | "statusbarui" => Some(Self::StatusBar),
            "commandpalette" | "commands" | "command" => Some(Self::CommandPalette),
            "networkio" | "network" | "http" => Some(Self::NetworkIo),
            "filesystemread" | "filesystem" | "fsread" => Some(Self::FilesystemRead),
            "keybindings" | "keybinding" => Some(Self::Keybindings),
            "rowhighlighter" | "highlighter" | "highlight" => Some(Self::RowHighlighter),
            "quickconnect" => Some(Self::QuickConnect),
            "settingsui" | "settings" | "configstorage" | "config" => Some(Self::SettingsUi),
            "overlayui" | "overlay" | "toast" | "toasts" => Some(Self::OverlayUi),
            _ => None,
        }
    }
}

impl ExternalCapabilities {
    /// Returns every individual [`ExternalCapabilityKind`] set in `self`.
    pub fn kinds(self) -> Vec<ExternalCapabilityKind> {
        ExternalCapabilityKind::ALL
            .iter()
            .copied()
            .filter(|k| self.contains(k.bit()))
            .collect()
    }

    /// Converts external capabilities into the closest core [`PluginCapabilities`] bitmask
    /// for interoperability with `pawsh-plugin-api`.
    pub fn to_core_capabilities(self) -> PluginCapabilities {
        let mut out = PluginCapabilities::empty();
        if self.contains(Self::COMMAND_PALETTE) {
            out |= PluginCapabilities::COMMANDS;
        }
        if self.contains(Self::KEYBINDINGS) {
            out |= PluginCapabilities::KEYBINDINGS;
        }
        if self.contains(Self::STATUS_BAR) {
            out |= PluginCapabilities::STATUS_BAR_UI;
        }
        if self.contains(Self::ROW_HIGHLIGHTER) {
            out |= PluginCapabilities::ROW_HIGHLIGHTER;
        }
        if self.contains(Self::QUICK_CONNECT) {
            out |= PluginCapabilities::QUICK_CONNECT;
        }
        if self.contains(Self::SESSION_EVENTS) {
            out |= PluginCapabilities::SESSION_HOOKS;
        }
        if self.contains(Self::SETTINGS_UI) {
            out |= PluginCapabilities::SETTINGS_UI;
        }
        if self.contains(Self::OVERLAY_UI) {
            out |= PluginCapabilities::OVERLAY_UI;
        }
        if self.contains(Self::DECLARATIVE_UI) {
            out |= PluginCapabilities::SIDEBAR_UI;
        }
        if self.contains(Self::NETWORK_IO) {
            out |= PluginCapabilities::NETWORK_IO;
        }
        if self.contains(Self::FILESYSTEM_READ) {
            out |= PluginCapabilities::FILESYSTEM_READ;
        }
        out
    }

    /// Converts legacy [`PluginCapabilities`] flags into [`ExternalCapabilities`].
    pub fn from_core_capabilities(core: PluginCapabilities) -> Self {
        let mut out = Self::empty();
        if core.contains(PluginCapabilities::COMMANDS) {
            out |= Self::COMMAND_PALETTE;
        }
        if core.contains(PluginCapabilities::KEYBINDINGS) {
            out |= Self::KEYBINDINGS;
        }
        if core.contains(PluginCapabilities::STATUS_BAR_UI) {
            out |= Self::STATUS_BAR;
        }
        if core.contains(PluginCapabilities::ROW_HIGHLIGHTER) {
            out |= Self::ROW_HIGHLIGHTER;
        }
        if core.contains(PluginCapabilities::QUICK_CONNECT) {
            out |= Self::QUICK_CONNECT;
        }
        if core.contains(PluginCapabilities::SESSION_HOOKS) {
            out |= Self::SESSION_EVENTS;
        }
        if core.contains(PluginCapabilities::SETTINGS_UI)
            || core.contains(PluginCapabilities::CONFIG_STORAGE)
        {
            out |= Self::SETTINGS_UI;
        }
        if core.contains(PluginCapabilities::OVERLAY_UI) {
            out |= Self::OVERLAY_UI;
        }
        if core.contains(PluginCapabilities::SIDEBAR_UI) {
            out |= Self::DECLARATIVE_UI;
        }
        if core.contains(PluginCapabilities::NETWORK_IO) {
            out |= Self::NETWORK_IO;
        }
        if core.contains(PluginCapabilities::FILESYSTEM_READ) {
            out |= Self::FILESYSTEM_READ;
        }
        out
    }
}

/// Optional Ed25519 signature metadata embedded in `plugin.toml` (`[signature]`) or detached
/// `plugin.sig`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSignatureSpec {
    /// Logical signer key ID (e.g. `"pawsh-community-2026"`).
    #[serde(default)]
    pub key_id: Option<String>,
    /// 32-byte Ed25519 public key encoded as 64 hex characters (optional if `key_id` is in keyring).
    #[serde(default)]
    pub public_key_hex: Option<String>,
    /// 64-byte Ed25519 signature encoded as 128 hex characters (or standard base64).
    pub signature: String,
}

/// Verification result for an external plugin package's optional Ed25519 signature.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SignatureStatus {
    Verified {
        key_id: String,
        public_key_hex: String,
    },
    #[default]
    Unsigned,
    Invalid {
        reason: String,
    },
}

impl SignatureStatus {
    pub const fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. })
    }

    pub const fn is_invalid(&self) -> bool {
        matches!(self, Self::Invalid { .. })
    }
}

/// Registry of trusted Ed25519 public keys (`key_id -> 32-byte raw public key`).
#[derive(Clone, Debug, Default)]
pub struct TrustedKeyring {
    keys_by_id: BTreeMap<String, [u8; 32]>,
    ids_by_key: BTreeMap<[u8; 32], String>,
}

impl TrustedKeyring {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a trusted 32-byte Ed25519 public key encoded as 64 hex characters.
    pub fn add_key_hex(
        &mut self,
        key_id: impl Into<String>,
        public_key_hex: &str,
    ) -> Result<(), RuntimeError> {
        let bytes = decode_ed25519_pubkey_hex(public_key_hex)?;
        let id = key_id.into();
        self.keys_by_id.insert(id.clone(), bytes);
        self.ids_by_key.insert(bytes, id);
        Ok(())
    }

    /// Registers a trusted 32-byte raw Ed25519 public key.
    pub fn add_key_bytes(&mut self, key_id: impl Into<String>, key: [u8; 32]) {
        let id = key_id.into();
        self.keys_by_id.insert(id.clone(), key);
        self.ids_by_key.insert(key, id);
    }

    pub fn lookup_by_id(&self, key_id: &str) -> Option<[u8; 32]> {
        self.keys_by_id.get(key_id).copied()
    }

    pub fn key_id_for_bytes(&self, key: &[u8; 32]) -> Option<&str> {
        self.ids_by_key.get(key).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.keys_by_id.is_empty()
    }
}

fn decode_ed25519_pubkey_hex(raw: &str) -> Result<[u8; 32], RuntimeError> {
    let trimmed = raw.trim();
    let decoded = hex::decode(trimmed).map_err(|err| {
        RuntimeError::InvalidSignature(format!("invalid Ed25519 public key hex: {err}"))
    })?;
    let arr: [u8; 32] = decoded.try_into().map_err(|_| {
        RuntimeError::InvalidSignature("Ed25519 public key must be exactly 32 bytes".to_string())
    })?;
    Ok(arr)
}

fn decode_ed25519_signature(raw: &str) -> Result<[u8; 64], RuntimeError> {
    let trimmed = raw.trim();
    let bytes = if trimmed.len() == 128 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        hex::decode(trimmed).map_err(|err| {
            RuntimeError::InvalidSignature(format!("invalid Ed25519 signature hex: {err}"))
        })?
    } else {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(trimmed)
            .map_err(|err| {
                RuntimeError::InvalidSignature(format!(
                    "invalid Ed25519 signature encoding (expected 128-char hex or base64): {err}"
                ))
            })?
    };
    let arr: [u8; 64] = bytes.try_into().map_err(|_| {
        RuntimeError::InvalidSignature("Ed25519 signature must be exactly 64 bytes".to_string())
    })?;
    Ok(arr)
}

/// Canonical manifest & entrypoint fields bound into an Ed25519 plugin signing digest.
#[derive(Clone, Debug)]
pub struct PluginSigningInput<'a> {
    pub plugin_id: &'a str,
    pub version: &'a str,
    pub api_version: u32,
    pub min_pawsh_version: Option<&'a str>,
    pub entry_rel: &'a str,
    pub capabilities: ExternalCapabilities,
    pub allowed_domains: &'a [String],
    pub allowed_paths: &'a [PathBuf],
    pub entry_bytes: &'a [u8],
}

fn update_len_prefixed(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// Computes the deterministic SHA-256 signing digest over a plugin's canonical manifest fields
/// (identity, compatibility, permissions, allow-lists) and entrypoint binary/script bytes.
///
/// Domain-separated with `b"pawsh-plugin-sig-v2\0"` so detached `plugin.sig` and inline
/// `[signature]` signatures verify identically regardless of `[signature]` block placement,
/// while tampering with `min_pawsh_version`, `capabilities`, `allowed_domains`, or
/// `allowed_paths` immediately invalidates the signature.
pub fn compute_plugin_signing_digest(input: &PluginSigningInput<'_>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"pawsh-plugin-sig-v2\0");
    update_len_prefixed(&mut hasher, input.plugin_id.as_bytes());
    update_len_prefixed(&mut hasher, input.version.as_bytes());
    hasher.update(input.api_version.to_le_bytes());

    let min_ver = input.min_pawsh_version.map_or("", str::trim);
    update_len_prefixed(&mut hasher, min_ver.as_bytes());

    let mut caps: Vec<&'static str> = ExternalCapabilityKind::ALL
        .iter()
        .copied()
        .filter(|k| input.capabilities.contains(k.bit()))
        .map(ExternalCapabilityKind::canonical_name)
        .collect();
    caps.sort_unstable();
    hasher.update((caps.len() as u64).to_le_bytes());
    for cap in caps {
        update_len_prefixed(&mut hasher, cap.as_bytes());
    }

    let mut domains: Vec<String> = input
        .allowed_domains
        .iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    domains.sort();
    domains.dedup();
    hasher.update((domains.len() as u64).to_le_bytes());
    for domain in &domains {
        update_len_prefixed(&mut hasher, domain.as_bytes());
    }

    let mut paths: Vec<String> = input
        .allowed_paths
        .iter()
        .map(|p| p.to_string_lossy().trim().replace('\\', "/"))
        .filter(|p| !p.is_empty())
        .collect();
    paths.sort();
    paths.dedup();
    hasher.update((paths.len() as u64).to_le_bytes());
    for path in &paths {
        update_len_prefixed(&mut hasher, path.as_bytes());
    }

    update_len_prefixed(&mut hasher, input.entry_rel.as_bytes());
    update_len_prefixed(&mut hasher, input.entry_bytes);
    hasher.finalize().into()
}

/// Convenience wrapper computing the canonical signing digest directly from a
/// [`ValidatedExternalManifest`](crate::manifest::ValidatedExternalManifest) and entrypoint bytes.
pub fn compute_plugin_signing_digest_for_manifest(
    manifest: &crate::manifest::ValidatedExternalManifest,
    entry_bytes: &[u8],
) -> [u8; 32] {
    let entry_rel = manifest.entry_relative.to_string_lossy();
    compute_plugin_signing_digest(&PluginSigningInput {
        plugin_id: manifest.id.as_str(),
        version: &manifest.version,
        api_version: manifest.api_version,
        min_pawsh_version: manifest.min_pawsh_version.as_deref(),
        entry_rel: entry_rel.as_ref(),
        capabilities: manifest.external_capabilities,
        allowed_domains: &manifest.allowed_domains,
        allowed_paths: &manifest.allowed_paths,
        entry_bytes,
    })
}

/// Signs a plugin digest using a 32-byte Ed25519 seed, returning `(public_key_hex, signature_hex)`.
///
/// Useful for tooling, release pipelines, and deterministic cryptographic verification tests.
pub fn sign_plugin_digest_with_seed(
    seed_32: &[u8; 32],
    digest: &[u8; 32],
) -> Result<(String, String), RuntimeError> {
    let keypair = Ed25519KeyPair::from_seed_unchecked(seed_32).map_err(|err| {
        RuntimeError::InvalidSignature(format!("failed to construct Ed25519 keypair: {err}"))
    })?;
    let sig = keypair.sign(digest);
    Ok((
        hex::encode(keypair.public_key().as_ref()),
        hex::encode(sig.as_ref()),
    ))
}

/// Loads an optional detached `plugin.sig` (TOML or JSON) from `plugin_dir`.
pub fn load_detached_signature(
    plugin_dir: &Path,
) -> Result<Option<PluginSignatureSpec>, RuntimeError> {
    let sig_path = plugin_dir.join(PLUGIN_SIGNATURE_FILENAME);
    if !sig_path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&sig_path).map_err(|source| RuntimeError::Io {
        path: sig_path.clone(),
        source,
    })?;
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let spec: PluginSignatureSpec = serde_json::from_str(trimmed).map_err(|err| {
            RuntimeError::InvalidSignature(format!("failed to parse plugin.sig JSON: {err}"))
        })?;
        Ok(Some(spec))
    } else {
        let spec: PluginSignatureSpec = toml::from_str(trimmed).map_err(|err| {
            RuntimeError::InvalidSignature(format!("failed to parse plugin.sig TOML: {err}"))
        })?;
        Ok(Some(spec))
    }
}

/// Verifies an optional Ed25519 signature against `digest` and `keyring`.
///
/// - `None` signature -> [`SignatureStatus::Unsigned`]
/// - Valid signature matching a trusted key in `keyring` -> [`SignatureStatus::Verified`]
/// - Tampered bytes, malformed key/sig, or untrusted signer when `keyring` is non-empty ->
///   [`SignatureStatus::Invalid`]
pub fn verify_plugin_signature(
    digest: &[u8; 32],
    spec: Option<&PluginSignatureSpec>,
    keyring: &TrustedKeyring,
) -> SignatureStatus {
    let Some(spec) = spec else {
        return SignatureStatus::Unsigned;
    };

    let sig_bytes = match decode_ed25519_signature(&spec.signature) {
        Ok(b) => b,
        Err(err) => {
            return SignatureStatus::Invalid {
                reason: err.to_string(),
            };
        }
    };

    let resolved_key: Result<(String, [u8; 32]), String> =
        if let Some(ref pub_hex) = spec.public_key_hex {
            match decode_ed25519_pubkey_hex(pub_hex) {
                Ok(key_bytes) => {
                    if let Some(trusted_id) = keyring.key_id_for_bytes(&key_bytes) {
                        Ok((trusted_id.to_string(), key_bytes))
                    } else if keyring.is_empty() {
                        Err("signer public key is not in Pawsh's trusted keyring".to_string())
                    } else {
                        Err("signer public key is not trusted".to_string())
                    }
                }
                Err(err) => Err(err.to_string()),
            }
        } else if let Some(ref key_id) = spec.key_id {
            keyring
                .lookup_by_id(key_id)
                .map(|b| (key_id.clone(), b))
                .ok_or_else(|| format!("unknown signing key_id '{key_id}'"))
        } else {
            Err("signature missing both `public_key_hex` and `key_id`".to_string())
        };

    let (key_id, pub_bytes) = match resolved_key {
        Ok(pair) => pair,
        Err(reason) => return SignatureStatus::Invalid { reason },
    };

    let verifier = UnparsedPublicKey::new(&ED25519, &pub_bytes);
    match verifier.verify(digest, &sig_bytes) {
        Ok(()) => SignatureStatus::Verified {
            key_id,
            public_key_hex: hex::encode(pub_bytes),
        },
        Err(_) => SignatureStatus::Invalid {
            reason: "Ed25519 signature verification failed (package may have been tampered with)"
                .to_string(),
        },
    }
}

/// Validates a manifest-declared domain allow-list pattern (`"api.github.com"`, `"*.example.com"`,
/// or `"127.0.0.1"` / `"localhost"`).
pub fn validate_domain_pattern(pattern: &str) -> Result<String, RuntimeError> {
    let normalized = pattern.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 253 {
        return Err(RuntimeError::ManifestValidation(
            "allowed domain pattern must be 1..=253 characters".to_string(),
        ));
    }
    if normalized.contains("://")
        || normalized.contains('/')
        || normalized.contains('@')
        || normalized.contains('?')
        || normalized.contains('#')
        || normalized.chars().any(char::is_whitespace)
    {
        return Err(RuntimeError::ManifestValidation(format!(
            "allowed domain '{pattern}' must be a bare host or '*.domain.tld' pattern"
        )));
    }
    let body = normalized.strip_prefix("*.").unwrap_or(&normalized);
    if body.is_empty()
        || body.contains('*')
        || body.starts_with('.')
        || body.ends_with('.')
        || body.contains("..")
    {
        return Err(RuntimeError::ManifestValidation(format!(
            "invalid wildcard or dot placement in allowed domain '{pattern}'"
        )));
    }
    Ok(normalized)
}

/// Returns `true` when `host` matches `pattern` (`"example.com"` exact or `"*.example.com"`
/// matching strict subdomains only, never `"evil-example.com"`).
pub fn domain_matches_pattern(host: &str, pattern: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    let p = pattern.trim().to_ascii_lowercase();
    if h.is_empty() || p.is_empty() {
        return false;
    }
    if let Some(suffix) = p.strip_prefix("*.") {
        // Must be a strict subdomain (`sub.suffix`), never `evilsuffix` or bare `suffix`.
        h.len() > suffix.len() + 1
            && h.ends_with(suffix)
            && h.as_bytes()[h.len() - suffix.len() - 1] == b'.'
    } else {
        h == p
    }
}

/// Returns `true` if `host` is permitted by at least one entry in `approved_domains`.
pub fn is_domain_approved(host: &str, approved_domains: &[String]) -> bool {
    approved_domains
        .iter()
        .any(|pat| domain_matches_pattern(host, pat))
}

/// Expands a leading `~` or `~/` in a configured path against the user's home directory.
pub fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = dirs_home_fallback()
    {
        return home;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs_home_fallback()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

fn dirs_home_fallback() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Validates and canonicalizes `requested_path` against `approved_roots`, rejecting `..`
/// traversal components, null bytes, and symlink escapes outside every canonicalized root.
pub fn canonicalize_and_verify_jail(
    plugin_id: &PluginId,
    requested_path: &str,
    approved_roots: &[PathBuf],
) -> Result<PathBuf, RuntimeError> {
    if requested_path.trim().is_empty() || requested_path.contains('\0') {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: "empty or NUL-containing path".to_string(),
        });
    }
    if approved_roots.is_empty() {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: "no approved readable directories configured for this plugin".to_string(),
        });
    }

    let raw_path = expand_user_path(requested_path);
    // Reject any explicit `..` component before canonicalization as defense-in-depth.
    for comp in raw_path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(RuntimeError::FilesystemDenied {
                plugin_id: plugin_id.clone(),
                path: requested_path.to_string(),
                reason: "path traversal ('..') is forbidden".to_string(),
            });
        }
    }

    let mut canonical_roots = Vec::with_capacity(approved_roots.len());
    for root in approved_roots {
        if let Ok(canon_root) = std::fs::canonicalize(root)
            && canon_root.is_dir()
        {
            canonical_roots.push(canon_root);
        }
    }
    if canonical_roots.is_empty() {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: "none of the approved directories currently exist".to_string(),
        });
    }

    let candidate = if raw_path.is_absolute() {
        raw_path
    } else {
        canonical_roots[0].join(&raw_path)
    };

    let canonical_target =
        std::fs::canonicalize(&candidate).map_err(|err| RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: format!("cannot resolve path: {err}"),
        })?;

    if !canonical_roots
        .iter()
        .any(|root| canonical_target.starts_with(root))
    {
        return Err(RuntimeError::FilesystemDenied {
            plugin_id: plugin_id.clone(),
            path: requested_path.to_string(),
            reason: "resolved path escapes approved directory jail (symlink or out-of-scope)"
                .to_string(),
        });
    }

    Ok(canonical_target)
}

/// User-approved permission policy for a single installed external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermissionGrant {
    pub plugin_id: String,
    pub approved: bool,
    pub granted_capabilities: ExternalCapabilities,
    #[serde(default)]
    pub approved_domains: Vec<String>,
    #[serde(default)]
    pub approved_paths: Vec<PathBuf>,
    #[serde(default)]
    pub signature_status: SignatureStatus,
}

impl PluginPermissionGrant {
    /// Creates an approved grant matching every requested capability, domain, and path.
    pub fn allow_all(
        plugin_id: &PluginId,
        capabilities: ExternalCapabilities,
        domains: Vec<String>,
        paths: Vec<PathBuf>,
        signature_status: SignatureStatus,
    ) -> Self {
        Self {
            plugin_id: plugin_id.as_str().to_string(),
            approved: true,
            granted_capabilities: capabilities,
            approved_domains: domains,
            approved_paths: paths,
            signature_status,
        }
    }

    pub fn set_capability(&mut self, cap: ExternalCapabilities, enabled: bool) {
        if enabled {
            self.granted_capabilities |= cap;
        } else {
            self.granted_capabilities.remove(cap);
        }
    }
}

/// Persisted map of per-plugin user-approved permissions (`external-permissions.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermissionStore {
    #[serde(default = "default_store_schema")]
    pub schema_version: u32,
    #[serde(default)]
    pub grants: BTreeMap<String, PluginPermissionGrant>,
}

const fn default_store_schema() -> u32 {
    1
}

impl PluginPermissionStore {
    pub fn path_for_config_dir(config_dir: &Path) -> PathBuf {
        config_dir
            .join("plugins")
            .join(EXTERNAL_PERMISSIONS_FILENAME)
    }

    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self {
                schema_version: 1,
                grants: BTreeMap::new(),
            };
        };
        serde_json::from_str(&raw).unwrap_or_else(|_| Self {
            schema_version: 1,
            grants: BTreeMap::new(),
        })
    }

    /// Persists the store crash-safely via [`pawsh_core::fs::atomic_write`].
    pub fn save_to_path(&self, path: &Path) -> Result<(), RuntimeError> {
        let json = serde_json::to_string_pretty(self).map_err(|err| {
            RuntimeError::InvalidArgument(format!("permission store JSON: {err}"))
        })?;
        pawsh_core::fs::atomic_write(path, json.as_bytes()).map_err(|source| RuntimeError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn get(&self, plugin_id: &PluginId) -> Option<&PluginPermissionGrant> {
        self.grants.get(plugin_id.as_str())
    }

    pub fn upsert(&mut self, grant: PluginPermissionGrant) {
        self.grants.insert(grant.plugin_id.clone(), grant);
    }

    pub fn remove(&mut self, plugin_id: &PluginId) -> Option<PluginPermissionGrant> {
        self.grants.remove(plugin_id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_signature_verification_accepts_valid_and_rejects_tampered() {
        let seed = [0x42u8; 32];
        let base_domains = vec!["api.example.com".to_string()];
        let base_paths = vec![PathBuf::from("/tmp/allowed")];
        let base_input = PluginSigningInput {
            plugin_id: "com.example.signed",
            version: "1.0.0",
            api_version: 2,
            min_pawsh_version: Some("1.10.0"),
            entry_rel: "plugin.wasm",
            capabilities: ExternalCapabilities::COMMAND_PALETTE | ExternalCapabilities::NETWORK_IO,
            allowed_domains: &base_domains,
            allowed_paths: &base_paths,
            entry_bytes: b"wasm",
        };
        let digest = compute_plugin_signing_digest(&base_input);
        let (pub_hex, sig_hex) = sign_plugin_digest_with_seed(&seed, &digest).unwrap();

        let mut keyring = TrustedKeyring::new();
        keyring.add_key_hex("pawsh-official", &pub_hex).unwrap();

        let spec = PluginSignatureSpec {
            key_id: Some("pawsh-official".to_string()),
            public_key_hex: Some(pub_hex.clone()),
            signature: sig_hex,
        };
        assert_eq!(
            verify_plugin_signature(&digest, Some(&spec), &keyring),
            SignatureStatus::Verified {
                key_id: "pawsh-official".to_string(),
                public_key_hex: pub_hex,
            }
        );

        // Tampered entry bytes fail verification
        let tampered_entry = compute_plugin_signing_digest(&PluginSigningInput {
            entry_bytes: b"wasm-tampered",
            ..base_input.clone()
        });
        assert!(verify_plugin_signature(&tampered_entry, Some(&spec), &keyring).is_invalid());

        // Tampered manifest capabilities fail verification (privilege escalation prevention!)
        let tampered_caps = compute_plugin_signing_digest(&PluginSigningInput {
            capabilities: base_input.capabilities | ExternalCapabilities::TERMINAL_WRITE,
            ..base_input.clone()
        });
        assert!(verify_plugin_signature(&tampered_caps, Some(&spec), &keyring).is_invalid());

        // Tampered allowed_domains fail verification
        let evil_domains = vec!["api.example.com".to_string(), "evil.com".to_string()];
        let tampered_domains = compute_plugin_signing_digest(&PluginSigningInput {
            allowed_domains: &evil_domains,
            ..base_input.clone()
        });
        assert!(verify_plugin_signature(&tampered_domains, Some(&spec), &keyring).is_invalid());

        // Tampered allowed_paths fail verification
        let evil_paths = vec![PathBuf::from("/tmp/allowed"), PathBuf::from("/etc")];
        let tampered_paths = compute_plugin_signing_digest(&PluginSigningInput {
            allowed_paths: &evil_paths,
            ..base_input.clone()
        });
        assert!(verify_plugin_signature(&tampered_paths, Some(&spec), &keyring).is_invalid());

        // Tampered min_pawsh_version fails verification
        let tampered_min_ver = compute_plugin_signing_digest(&PluginSigningInput {
            min_pawsh_version: Some("0.1.0"),
            ..base_input.clone()
        });
        assert!(verify_plugin_signature(&tampered_min_ver, Some(&spec), &keyring).is_invalid());

        // Unsigned package returns Unsigned
        assert_eq!(
            verify_plugin_signature(&digest, None, &keyring),
            SignatureStatus::Unsigned
        );

        // Untrusted key fails verification
        let empty_keyring = TrustedKeyring::new();
        assert!(verify_plugin_signature(&digest, Some(&spec), &empty_keyring).is_invalid());
    }

    #[test]
    fn domain_allow_list_enforces_exact_and_strict_subdomain_matching() {
        assert!(domain_matches_pattern("api.github.com", "api.github.com"));
        assert!(domain_matches_pattern("API.GITHUB.COM", "api.github.com"));
        assert!(!domain_matches_pattern("evil.github.com", "api.github.com"));

        assert!(domain_matches_pattern("a.example.com", "*.example.com"));
        assert!(domain_matches_pattern("a.b.example.com", "*.example.com"));
        assert!(!domain_matches_pattern("example.com", "*.example.com"));
        assert!(!domain_matches_pattern("evilexample.com", "*.example.com"));
    }

    #[test]
    fn filesystem_jail_rejects_traversal_and_symlink_escapes() {
        let base = std::env::temp_dir().join(format!(
            "pawsh-fs-jail-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let allowed = base.join("allowed");
        let outside = base.join("outside");
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let good_file = allowed.join("hello.txt");
        let secret_file = outside.join("secret.txt");
        std::fs::write(&good_file, "safe").unwrap();
        std::fs::write(&secret_file, "top-secret").unwrap();

        let pid = PluginId::from("com.test.fs");
        let ok = canonicalize_and_verify_jail(
            &pid,
            good_file.to_str().unwrap(),
            std::slice::from_ref(&allowed),
        );
        ok.unwrap();

        // Traversal rejected
        let traversal = canonicalize_and_verify_jail(
            &pid,
            "../outside/secret.txt",
            std::slice::from_ref(&allowed),
        );
        assert!(matches!(
            traversal,
            Err(RuntimeError::FilesystemDenied { .. })
        ));

        // Outside absolute path rejected
        let outside_err = canonicalize_and_verify_jail(
            &pid,
            secret_file.to_str().unwrap(),
            std::slice::from_ref(&allowed),
        );
        assert!(matches!(
            outside_err,
            Err(RuntimeError::FilesystemDenied { .. })
        ));

        // Symlink escape rejected on Unix
        #[cfg(unix)]
        {
            let escape_link = allowed.join("escape.txt");
            std::os::unix::fs::symlink(&secret_file, &escape_link).unwrap();
            let symlink_err = canonicalize_and_verify_jail(
                &pid,
                escape_link.to_str().unwrap(),
                std::slice::from_ref(&allowed),
            );
            assert!(matches!(
                symlink_err,
                Err(RuntimeError::FilesystemDenied { .. })
            ));
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
