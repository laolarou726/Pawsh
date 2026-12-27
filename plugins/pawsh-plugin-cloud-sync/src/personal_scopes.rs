//! Cloud Sync 2.0 Personal Encrypted Scopes (`hosts`, `keybindings`, `launch_configs`,
//! `runbooks`, and `history`) — export, sanitization, validation, and deterministic idempotent
//! merge handlers.
//!
//! # Security Invariants
//! - **Zero plaintext secrets** ever leave the device in any personal scope:
//!   - `hosts`: non-secret SSH host profile metadata ONLY (preserving P4.6 nested slash-separated
//!     folder paths and non-secret TOTP/SSH-config metadata; stripping passwords, passphrases,
//!     private keys, TOTP secrets, and sensitive `set_env` entries + running P1.5 `SecretRedactor`
//!     on free-text fields).
//!   - `keybindings`: custom user overrides from `[keybindings]` with strict validation + atomic
//!     persistence + live resync.
//!   - `launch_configs`: named user `LaunchConfig`s from `<config_root>/launch_configs.toml` ONLY,
//!     strictly excluding repo-local `.pawsh/workspace.toml` and `workspace_trust.json`, and
//!     enforcing mandatory P1.5 secret redaction on all `env` vars and `startup_commands`.
//!   - `runbooks`: wired cleanly through `RunbooksSyncProvider` / `SyncContributor` with zero
//!     plugin-to-plugin crate dependency.
//!   - `history`: bounded size + mandatory P1.5 secret redaction on both export and import +
//!     idempotent deduplicating merge into `HistoryService`.
//! - **Explicit error surfacing**: corrupted or out-of-bounds payloads ALWAYS return `Err(...)`
//!   (NEVER silent `let _ =` or `unwrap_or_default`).

use crate::config::SyncScopes;
use jiff::Timestamp;
use pawsh_config::{
    KeybindingsConfig, LaunchConfig, LaunchConfigStore, LaunchConfigsFile, LaunchPaneSpec,
    LaunchSplitNode, LaunchTabSpec, MAX_LAUNCH_CONFIGS,
};
use pawsh_core::redaction::SecretRedactor;
use pawsh_core::{
    HistoryPrivacyPolicy, HistoryService, HistorySyncSnapshot, MAX_SYNC_HISTORY_RECORDS,
};
use pawsh_plugin_api::{HostAction, RunbooksSyncProvider, SyncContributorRegistry};
use pawsh_ssh::types::SshProfile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const SCOPE_HOSTS: &str = "hosts";
pub const SCOPE_KEYBINDINGS: &str = "keybindings";
pub const SCOPE_LAUNCH_CONFIGS: &str = "launch_configs";
pub const SCOPE_RUNBOOKS: &str = "runbooks";
pub const SCOPE_HISTORY: &str = "history";

pub const PERSONAL_HOSTS_SCHEMA_VERSION: u32 = 1;
pub const PERSONAL_KEYBINDINGS_SCHEMA_VERSION: u32 = 1;
pub const PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION: u32 = 1;
pub const PERSONAL_RUNBOOKS_SCHEMA_VERSION: u32 = 1;

/// Maximum SSH host entries permitted in a single synced `hosts` payload.
pub const MAX_SYNC_HOSTS: usize = 2_000;
/// Maximum keybinding override entries permitted in a single synced `keybindings` payload.
pub const MAX_SYNC_KEYBINDINGS: usize = 1_024;
/// Maximum runbooks permitted in a single synced `runbooks` payload.
pub const MAX_SYNC_RUNBOOKS: usize = 1_000;
/// Hard byte cap for runbooks JSON payload (4 MiB).
pub const MAX_RUNBOOKS_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
/// Hard byte cap for encrypted history JSON payload before compression (8 MiB).
pub const MAX_HISTORY_SCOPE_JSON_BYTES: usize = 8 * 1024 * 1024;

/// Raw field names that MUST NEVER be exported inside the non-secret `hosts` scope even if
/// manually injected into `config.toml`.
const FORBIDDEN_HOST_SECRET_FIELDS: &[&str] = &[
    "password",
    "passphrase",
    "private_key",
    "private_key_pem",
    "proxy_password",
    "totp_secret",
    "secret",
    "secret_base32",
    "otpauth_uri",
    "api_key",
    "access_token",
    "bearer_token",
    "token",
];

/// Case-insensitive environment variable key fragments treated as sensitive secrets.
const SENSITIVE_ENV_KEY_FRAGMENTS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
    "ACCESS_KEY",
    "AUTH",
    "CREDENTIAL",
    "BEARER",
    "COOKIE",
    "SESSION_KEY",
    "TOTP",
    "MFA",
    "KEY_PASS",
    "CLIENT_SECRET",
    "DB_PASS",
    "SSH_PASS",
    "SIGNING_KEY",
    "WEBHOOK",
    "DSN",
    "CERT_KEY",
];

/// Canonical identifier for each of the 5 Cloud Sync 2.0 encrypted personal scopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonalScopeId {
    Hosts,
    Keybindings,
    LaunchConfigs,
    Runbooks,
    History,
}

impl PersonalScopeId {
    pub const ALL: [Self; 5] = [
        Self::Hosts,
        Self::Keybindings,
        Self::LaunchConfigs,
        Self::Runbooks,
        Self::History,
    ];

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hosts => SCOPE_HOSTS,
            Self::Keybindings => SCOPE_KEYBINDINGS,
            Self::LaunchConfigs => SCOPE_LAUNCH_CONFIGS,
            Self::Runbooks => SCOPE_RUNBOOKS,
            Self::History => SCOPE_HISTORY,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_enabled(self, scopes: SyncScopes) -> bool {
        match self {
            Self::Hosts => scopes.hosts,
            Self::Keybindings => scopes.keybindings,
            Self::LaunchConfigs => scopes.launch_configs,
            Self::Runbooks => scopes.runbooks,
            Self::History => scopes.history,
        }
    }
}

/// Explicit per-scope sync status surfaced in Preferences -> Cloud Sync (never silent failures).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ScopeSyncStatus {
    #[default]
    Idle,
    Synced {
        item_count: usize,
        updated_at: String,
    },
    Skipped {
        reason: String,
    },
    Error {
        message: String,
    },
}

/// Per-scope status map tracked across pushes and pulls.
pub type PersonalScopeStatusMap = BTreeMap<PersonalScopeId, ScopeSyncStatus>;

/// Returns `true` when an environment variable name is considered secret-bearing.
#[must_use]
pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    SENSITIVE_ENV_KEY_FRAGMENTS
        .iter()
        .any(|frag| upper.contains(frag))
}

/// End-to-end encrypted non-secret SSH host list scope (`SCOPE_HOSTS`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostsScopePayload {
    pub schema_version: u32,
    pub exported_at: String,
    pub hosts: Vec<SshProfile>,
}

impl HostsScopePayload {
    /// Strictly validates schema version, bounds, and non-empty identifiers.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != PERSONAL_HOSTS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported hosts scope schema version {} (expected {PERSONAL_HOSTS_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.hosts.len() > MAX_SYNC_HOSTS {
            return Err(format!(
                "hosts scope contains {} entries, exceeding limit of {MAX_SYNC_HOSTS}",
                self.hosts.len()
            ));
        }
        for (idx, host) in self.hosts.iter().enumerate() {
            if host.id.as_str().trim().is_empty() {
                return Err(format!("hosts scope entry at index {idx} has an empty id"));
            }
            if host.host.trim().is_empty() {
                return Err(format!(
                    "hosts scope entry '{}' has an empty host address",
                    host.id.as_str()
                ));
            }
            if host.port == 0 {
                return Err(format!(
                    "hosts scope entry '{}' has invalid port 0",
                    host.id.as_str()
                ));
            }
        }
        Ok(())
    }
}

/// Sanitizes an [`SshProfile`] so ZERO plaintext secrets can ever leave or enter via `hosts` sync,
/// while preserving P4.6 nested slash-separated folder paths (`group`), non-secret `TotpConfig`
/// metadata, and OpenSSH directives.
#[must_use]
pub fn sanitize_ssh_profile_for_sync(mut profile: SshProfile) -> SshProfile {
    let redactor = SecretRedactor::builtin_only();

    // Normalize nested slash-separated folder path (P4.6) without losing hierarchy.
    profile.group = profile.group.and_then(|raw| {
        let normalized: Vec<&str> = raw
            .split('/')
            .map(str::trim)
            .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
            .collect();
        (!normalized.is_empty()).then(|| normalized.join("/"))
    });

    // Redact any accidentally embedded secrets in free-text fields.
    if let Some(notes) = profile.notes.take() {
        let clean = redactor.redact(&notes);
        profile.notes = (!clean.trim().is_empty()).then_some(clean);
    }
    if let Some(cmd) = profile.startup_command.take() {
        let clean = redactor.redact(&cmd);
        profile.startup_command = (!clean.trim().is_empty()).then_some(clean);
    }
    if let Some(cmd) = profile.remote_command.take() {
        let clean = redactor.redact(&cmd);
        profile.remote_command = (!clean.trim().is_empty()).then_some(clean);
    }
    if let Some(proxy_cmd) = profile.proxy_command.take() {
        let clean = redactor.redact(&proxy_cmd);
        profile.proxy_command = (!clean.trim().is_empty()).then_some(clean);
    }

    // Filter sensitive SetEnv pairs and redact secret values.
    profile
        .set_env
        .retain(|(k, v)| !is_sensitive_env_key(k) && !redactor.redact_detailed(v).has_redactions());

    profile
}

/// Strips forbidden secret keys from a raw host TOML/JSON value before deserializing `SshProfile`.
fn strip_forbidden_host_secret_keys(val: &toml::Value) -> Result<SshProfile, String> {
    let mut json_val =
        serde_json::to_value(val).map_err(|e| format!("failed to serialize host entry: {e}"))?;
    let Some(obj) = json_val.as_object_mut() else {
        return Err("corrupted SSH host entry: expected table/object".to_string());
    };
    for &forbidden in FORBIDDEN_HOST_SECRET_FIELDS {
        obj.remove(forbidden);
    }
    if let Some(totp_obj) = obj
        .get_mut("totp")
        .and_then(serde_json::Value::as_object_mut)
    {
        for &forbidden in FORBIDDEN_HOST_SECRET_FIELDS {
            totp_obj.remove(forbidden);
        }
    }
    if let Some(proxy_obj) = obj
        .get_mut("proxy")
        .and_then(serde_json::Value::as_object_mut)
    {
        for &forbidden in FORBIDDEN_HOST_SECRET_FIELDS {
            proxy_obj.remove(forbidden);
        }
    }
    let profile: SshProfile = serde_json::from_value(json_val)
        .map_err(|e| format!("corrupted SSH host profile in config: {e}"))?;
    Ok(sanitize_ssh_profile_for_sync(profile))
}

/// Exports non-secret SSH host metadata from `[plugins.settings."pawsh.ssh".hosts]`.
pub fn export_hosts_scope(
    current_config: &toml::Table,
    exported_at: String,
) -> Result<HostsScopePayload, String> {
    let mut hosts = Vec::new();
    let hosts_val = current_config
        .get("plugins")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("settings"))
        .and_then(toml::Value::as_table)
        .and_then(|s| s.get("pawsh.ssh"))
        .and_then(toml::Value::as_table)
        .and_then(|ssh| ssh.get("hosts"));

    if let Some(raw_hosts) = hosts_val {
        let Some(arr) = raw_hosts.as_array() else {
            return Err("corrupted pawsh.ssh.hosts configuration: expected array".to_string());
        };
        if arr.len() > MAX_SYNC_HOSTS {
            return Err(format!(
                "local SSH host list has {} entries, exceeding sync limit of {MAX_SYNC_HOSTS}",
                arr.len()
            ));
        }
        let mut by_id: BTreeMap<String, SshProfile> = BTreeMap::new();
        for entry in arr {
            let profile = strip_forbidden_host_secret_keys(entry)?;
            by_id.insert(profile.id.as_str().to_string(), profile);
        }
        hosts = by_id.into_values().collect();
    }

    let payload = HostsScopePayload {
        schema_version: PERSONAL_HOSTS_SCHEMA_VERSION,
        exported_at,
        hosts,
    };
    payload.validate()?;
    Ok(payload)
}

/// Deterministically and idempotently merges a validated [`HostsScopePayload`] into `local_config`,
/// preserving local-only hosts and never overwriting credentials or other SSH settings.
pub fn merge_hosts_into_config(
    local_config: &mut toml::Table,
    payload: &HostsScopePayload,
) -> Result<usize, String> {
    payload.validate()?;

    let mut by_id: BTreeMap<String, SshProfile> = BTreeMap::new();

    if let Some(existing_raw) = local_config
        .get("plugins")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("settings"))
        .and_then(toml::Value::as_table)
        .and_then(|s| s.get("pawsh.ssh"))
        .and_then(toml::Value::as_table)
        .and_then(|ssh| ssh.get("hosts"))
    {
        let Some(arr) = existing_raw.as_array() else {
            return Err(
                "corrupted local pawsh.ssh.hosts configuration: expected array".to_string(),
            );
        };
        for entry in arr {
            let profile = strip_forbidden_host_secret_keys(entry)?;
            by_id.insert(profile.id.as_str().to_string(), profile);
        }
    }

    for incoming in &payload.hosts {
        let clean = sanitize_ssh_profile_for_sync(incoming.clone());
        by_id.insert(clean.id.as_str().to_string(), clean);
    }

    if by_id.len() > MAX_SYNC_HOSTS {
        return Err(format!(
            "merged SSH host list ({}) exceeds maximum sync capacity ({MAX_SYNC_HOSTS})",
            by_id.len()
        ));
    }

    let mut merged_profiles: Vec<SshProfile> = by_id.into_values().collect();
    merged_profiles.sort_by(|a, b| {
        a.group
            .as_deref()
            .unwrap_or("")
            .cmp(b.group.as_deref().unwrap_or(""))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });

    let mut toml_hosts = Vec::with_capacity(merged_profiles.len());
    for profile in &merged_profiles {
        let tv = toml::Value::try_from(profile)
            .map_err(|e| format!("failed to convert merged SSH host to TOML: {e}"))?;
        toml_hosts.push(tv);
    }

    let ssh_tbl = ensure_plugin_settings_table(local_config, "pawsh.ssh")?;
    ssh_tbl.insert("hosts".to_string(), toml::Value::Array(toml_hosts));
    Ok(merged_profiles.len())
}

/// End-to-end encrypted custom user keybindings scope (`SCOPE_KEYBINDINGS`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeybindingsScopePayload {
    pub schema_version: u32,
    pub exported_at: String,
    pub keybindings: KeybindingsConfig,
}

impl KeybindingsScopePayload {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != PERSONAL_KEYBINDINGS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported keybindings scope schema version {} (expected {PERSONAL_KEYBINDINGS_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.keybindings.len() > MAX_SYNC_KEYBINDINGS {
            return Err(format!(
                "keybindings scope contains {} overrides, exceeding limit of {MAX_SYNC_KEYBINDINGS}",
                self.keybindings.len()
            ));
        }
        for (action_id, ov) in &self.keybindings.bindings {
            let trimmed = action_id.trim();
            if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
                return Err(format!(
                    "corrupted keybindings scope: invalid action id '{action_id}'"
                ));
            }
            for chord in ov.chords() {
                if chord.len() > 128 || chord.chars().any(char::is_control) {
                    return Err(format!(
                        "corrupted keybindings scope: invalid chord for '{action_id}'"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Exports user `[keybindings]` overrides from `current_config`.
pub fn export_keybindings_scope(
    current_config: &toml::Table,
    exported_at: String,
) -> Result<KeybindingsScopePayload, String> {
    let kb = match current_config.get("keybindings") {
        None => KeybindingsConfig::default(),
        Some(raw) => raw
            .clone()
            .try_into::<KeybindingsConfig>()
            .map_err(|e| format!("corrupted [keybindings] configuration: {e}"))?
            .sanitized(),
    };
    let payload = KeybindingsScopePayload {
        schema_version: PERSONAL_KEYBINDINGS_SCHEMA_VERSION,
        exported_at,
        keybindings: kb,
    };
    payload.validate()?;
    Ok(payload)
}

/// Deterministically and idempotently merges a validated [`KeybindingsScopePayload`] into
/// `local_config`'s `[keybindings]` table (preserving local-only overrides).
pub fn merge_keybindings_into_config(
    local_config: &mut toml::Table,
    payload: &KeybindingsScopePayload,
) -> Result<usize, String> {
    payload.validate()?;

    let mut merged = match local_config.get("keybindings") {
        None => KeybindingsConfig::default(),
        Some(raw) => raw
            .clone()
            .try_into::<KeybindingsConfig>()
            .map_err(|e| format!("corrupted local [keybindings] configuration: {e}"))?
            .sanitized(),
    };

    for (action_id, ov) in &payload.keybindings.bindings {
        merged.set(action_id.clone(), ov.sanitized());
    }
    if merged.len() > MAX_SYNC_KEYBINDINGS {
        return Err(format!(
            "merged keybindings ({}) exceed maximum sync limit ({MAX_SYNC_KEYBINDINGS})",
            merged.len()
        ));
    }

    if merged.is_empty() {
        local_config.remove("keybindings");
    } else {
        let toml_val = toml::Value::try_from(&merged)
            .map_err(|e| format!("failed to serialize merged keybindings: {e}"))?;
        local_config.insert("keybindings".to_string(), toml_val);
    }
    Ok(merged.len())
}

/// End-to-end encrypted named user launch configurations scope (`SCOPE_LAUNCH_CONFIGS`).
///
/// Strictly contains ONLY user-saved configs from `<config_root>/launch_configs.toml` — NEVER
/// repo-local `.pawsh/workspace.toml` or `<config_root>/workspace_trust.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaunchConfigsScopePayload {
    pub schema_version: u32,
    pub exported_at: String,
    pub configs: Vec<LaunchConfig>,
}

impl LaunchConfigsScopePayload {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported launch_configs scope schema version {} (expected {PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.configs.len() > MAX_LAUNCH_CONFIGS {
            return Err(format!(
                "launch_configs scope contains {} configs, exceeding limit of {MAX_LAUNCH_CONFIGS}",
                self.configs.len()
            ));
        }
        for cfg in &self.configs {
            cfg.validate()
                .map_err(|e| format!("corrupted launch config '{}': {e}", cfg.name))?;
        }
        Ok(())
    }
}

/// Redacts/strips secrets from a [`LaunchPaneSpec`] using P1.5 [`SecretRedactor`] and sensitive
/// environment variable key heuristics.
#[must_use]
fn redact_launch_pane_for_sync(pane: &LaunchPaneSpec, redactor: &SecretRedactor) -> LaunchPaneSpec {
    let clean = pane.sanitized();
    let mut safe_env = BTreeMap::new();
    for (k, v) in clean.env {
        if k.starts_with("PAWSH_") || is_sensitive_env_key(&k) {
            continue;
        }
        let detail = redactor.redact_detailed(&v);
        if detail.has_redactions() {
            // Strip any env var whose value embeds a detected secret token/key/credential.
            continue;
        }
        safe_env.insert(k, v);
    }

    let safe_commands: Vec<String> = clean
        .startup_commands
        .into_iter()
        .map(|cmd| redactor.redact(&cmd))
        .collect();

    LaunchPaneSpec {
        cwd: clean.cwd,
        profile: clean.profile,
        env: safe_env,
        startup_commands: safe_commands,
        ssh_target: clean.ssh_target,
    }
}

fn redact_launch_split_for_sync(
    node: &LaunchSplitNode,
    redactor: &SecretRedactor,
) -> LaunchSplitNode {
    match node {
        LaunchSplitNode::Pane(pane) => {
            LaunchSplitNode::Pane(redact_launch_pane_for_sync(pane, redactor))
        }
        LaunchSplitNode::Split {
            direction,
            ratio,
            first,
            second,
        } => LaunchSplitNode::split(
            *direction,
            *ratio,
            redact_launch_split_for_sync(first, redactor),
            redact_launch_split_for_sync(second, redactor),
        ),
    }
}

/// Returns a sanitized, secret-redacted copy of a [`LaunchConfig`] safe for encrypted cloud sync.
#[must_use]
pub fn sanitize_launch_config_for_sync(config: &LaunchConfig) -> LaunchConfig {
    let redactor = SecretRedactor::builtin_only();
    let base = config.sanitized();
    LaunchConfig {
        name: base.name,
        description: redactor.redact(&base.description),
        tabs: base
            .tabs
            .iter()
            .map(|tab| LaunchTabSpec {
                title: tab.title.as_deref().map(|t| redactor.redact(t)),
                layout: redact_launch_split_for_sync(&tab.layout, &redactor),
            })
            .collect(),
    }
}

/// Exports named user launch configurations from `<config_root>/launch_configs.toml` ONLY.
///
/// Strictly ignores repo-local `.pawsh/workspace.toml` and `<config_root>/workspace_trust.json`.
pub fn export_launch_configs_scope(
    config_root: &Path,
    exported_at: String,
) -> Result<LaunchConfigsScopePayload, String> {
    let store = LaunchConfigStore::in_config_dir(config_root);
    let file = store
        .load()
        .map_err(|e| format!("failed to load launch_configs.toml for sync: {e}"))?;

    let mut configs: Vec<LaunchConfig> = file
        .configs
        .iter()
        .map(sanitize_launch_config_for_sync)
        .collect();
    configs.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });

    let payload = LaunchConfigsScopePayload {
        schema_version: PERSONAL_LAUNCH_CONFIGS_SCHEMA_VERSION,
        exported_at,
        configs,
    };
    payload.validate()?;
    Ok(payload)
}

/// Deterministically and idempotently merges incoming user launch configurations into
/// `<config_root>/launch_configs.toml` via atomic write.
pub fn merge_launch_configs_on_disk(
    config_root: &Path,
    payload: &LaunchConfigsScopePayload,
) -> Result<usize, String> {
    payload.validate()?;

    let store = LaunchConfigStore::in_config_dir(config_root);
    let mut local_file: LaunchConfigsFile = store
        .load()
        .map_err(|e| format!("failed to load local launch_configs.toml for merge: {e}"))?;

    for incoming in &payload.configs {
        let clean = sanitize_launch_config_for_sync(incoming);
        local_file
            .upsert(&clean)
            .map_err(|e| format!("failed to merge launch config '{}': {e}", clean.name))?;
    }

    local_file.configs.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });

    store
        .save(&local_file)
        .map_err(|e| format!("failed to atomically write merged launch_configs.toml: {e}"))?;
    Ok(local_file.configs.len())
}

/// End-to-end encrypted runbooks scope (`SCOPE_RUNBOOKS`) bridged strictly via decoupled
/// [`RunbooksSyncProvider`] / [`SyncContributorRegistry`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunbooksScopePayload {
    pub schema_version: u32,
    pub exported_at: String,
    /// Validated UTF-8 JSON bundle exported by `pawsh.runbooks`.
    pub bundle_json: String,
}

impl RunbooksScopePayload {
    /// Validates envelope bounds and structural integrity of the embedded runbooks JSON bundle.
    pub fn validate(&self) -> Result<usize, String> {
        if self.schema_version != PERSONAL_RUNBOOKS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported runbooks scope schema version {} (expected {PERSONAL_RUNBOOKS_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.bundle_json.len() > MAX_RUNBOOKS_PAYLOAD_BYTES {
            return Err(format!(
                "runbooks payload ({} bytes) exceeds 4 MiB safety limit",
                self.bundle_json.len()
            ));
        }
        let parsed: serde_json::Value = serde_json::from_str(&self.bundle_json)
            .map_err(|e| format!("corrupted runbooks payload JSON: {e}"))?;
        let Some(obj) = parsed.as_object() else {
            return Err("corrupted runbooks payload: expected JSON object".to_string());
        };
        let Some(schema_ver) = obj
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
        else {
            return Err("corrupted runbooks payload: missing schema_version".to_string());
        };
        if schema_ver == 0 {
            return Err("corrupted runbooks payload: invalid schema_version 0".to_string());
        }
        let Some(arr) = obj.get("runbooks").and_then(serde_json::Value::as_array) else {
            return Err("corrupted runbooks payload: missing runbooks array".to_string());
        };
        if arr.len() > MAX_SYNC_RUNBOOKS {
            return Err(format!(
                "runbooks payload contains {} items, exceeding limit of {MAX_SYNC_RUNBOOKS}",
                arr.len()
            ));
        }
        for (idx, item) in arr.iter().enumerate() {
            let Some(item_obj) = item.as_object() else {
                return Err(format!(
                    "corrupted runbooks payload: item at index {idx} is not an object"
                ));
            };
            let valid_id = item_obj
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let valid_title = item_obj
                .get("title")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !valid_id || !valid_title {
                return Err(format!(
                    "corrupted runbooks payload: item at index {idx} missing non-empty id or title"
                ));
            }
        }
        Ok(arr.len())
    }
}

/// Exports the runbooks library using decoupled [`RunbooksSyncProvider`] (preferred) or
/// [`SyncContributorRegistry`] scope `"runbooks"`.
///
/// Returns `Ok(None)` when `pawsh.runbooks` is not active/registered (so disabling the optional
/// runbooks plugin never breaks Cloud Sync), and `Err(...)` when export fails or is malformed.
pub fn export_runbooks_scope(
    provider: Option<&dyn RunbooksSyncProvider>,
    contributors: Option<&SyncContributorRegistry>,
    exported_at: String,
) -> Result<Option<(RunbooksScopePayload, usize)>, String> {
    let raw_bytes = if let Some(p) = provider {
        p.export_runbooks_json()
            .map_err(|e| format!("runbooks sync export failed: {e}"))?
    } else if let Some(contrib) = contributors.and_then(|reg| reg.get(SCOPE_RUNBOOKS)) {
        contrib
            .export_sync_payload()
            .map_err(|e| format!("runbooks contributor export failed: {e}"))?
    } else {
        return Ok(None);
    };

    let bundle_json = String::from_utf8(raw_bytes)
        .map_err(|_| "runbooks provider exported non-UTF-8 payload".to_string())?;
    let payload = RunbooksScopePayload {
        schema_version: PERSONAL_RUNBOOKS_SCHEMA_VERSION,
        exported_at,
        bundle_json,
    };
    let count = payload.validate()?;
    Ok(Some((payload, count)))
}

/// Validates and idempotently merges an incoming [`RunbooksScopePayload`] through the decoupled
/// [`RunbooksSyncProvider`] or `"runbooks"` [`SyncContributor`].
pub fn import_runbooks_scope(
    payload: &RunbooksScopePayload,
    provider: Option<&dyn RunbooksSyncProvider>,
    contributors: Option<&SyncContributorRegistry>,
) -> Result<(usize, Vec<HostAction>), String> {
    let item_count = payload.validate()?;
    if let Some(p) = provider {
        let applied = p
            .merge_runbooks_json(payload.bundle_json.as_bytes())
            .map_err(|e| format!("runbooks sync merge failed: {e}"))?;
        Ok((applied.max(item_count), vec![HostAction::NotifyPluginUi]))
    } else if let Some(contrib) = contributors.and_then(|reg| reg.get(SCOPE_RUNBOOKS)) {
        let actions = contrib
            .import_sync_payload(payload.bundle_json.as_bytes())
            .map_err(|e| format!("runbooks contributor merge failed: {e}"))?;
        Ok((item_count, actions))
    } else {
        Err("pawsh.runbooks service is unavailable to import synced runbooks".to_string())
    }
}

/// Sanitizes and enforces both record count (`MAX_SYNC_HISTORY_RECORDS`) and serialized byte size
/// (`MAX_HISTORY_SCOPE_JSON_BYTES`) caps on an exported [`HistorySyncSnapshot`].
pub fn prepare_history_snapshot_for_export(
    mut snapshot: HistorySyncSnapshot,
) -> Result<HistorySyncSnapshot, String> {
    snapshot
        .validate()
        .map_err(|e| format!("invalid exported history snapshot: {e}"))?;

    for rec in &mut snapshot.records {
        rec.command = HistoryPrivacyPolicy::redact_command_mandatory(&rec.command);
    }

    // Keep newest records first if trimming is required to satisfy the hard 8 MiB byte budget.
    snapshot.records.sort_by(|a, b| {
        b.timestamp_ms
            .cmp(&a.timestamp_ms)
            .then_with(|| b.id.cmp(&a.id))
    });
    if snapshot.records.len() > MAX_SYNC_HISTORY_RECORDS {
        snapshot.records.truncate(MAX_SYNC_HISTORY_RECORDS);
    }

    // Enforce bounded JSON size deterministically by dropping oldest tail records if oversized.
    while !snapshot.records.is_empty() {
        let serialized_len = serde_json::to_vec(&snapshot)
            .map_err(|e| format!("failed to size history snapshot: {e}"))?
            .len();
        if serialized_len <= MAX_HISTORY_SCOPE_JSON_BYTES {
            break;
        }
        let next_len = (snapshot.records.len() * 3) / 4;
        snapshot.records.truncate(next_len);
    }

    let final_len = serde_json::to_vec(&snapshot)
        .map_err(|e| format!("failed to serialize bounded history snapshot: {e}"))?
        .len();
    if final_len > MAX_HISTORY_SCOPE_JSON_BYTES {
        return Err(format!(
            "history sync payload ({final_len} bytes) exceeds {MAX_HISTORY_SCOPE_JSON_BYTES} byte limit"
        ));
    }

    snapshot
        .validate()
        .map_err(|e| format!("sanitized history snapshot invalid: {e}"))?;
    Ok(snapshot)
}

/// Validates, enforces size bounds, and runs defense-in-depth P1.5 secret redaction on an incoming
/// decrypted [`HistorySyncSnapshot`] BEFORE merging into local `HistoryService`.
pub fn validate_and_redact_incoming_history(
    mut snapshot: HistorySyncSnapshot,
    raw_bytes_len: usize,
) -> Result<HistorySyncSnapshot, String> {
    if raw_bytes_len > MAX_HISTORY_SCOPE_JSON_BYTES {
        return Err(format!(
            "corrupted history payload: size ({raw_bytes_len} bytes) exceeds 8 MiB limit"
        ));
    }
    snapshot
        .validate()
        .map_err(|e| format!("corrupted history payload: {e}"))?;
    for rec in &mut snapshot.records {
        rec.command = HistoryPrivacyPolicy::redact_command_mandatory(&rec.command);
    }
    snapshot
        .validate()
        .map_err(|e| format!("corrupted history payload after redaction: {e}"))?;
    Ok(snapshot)
}

/// Collected personal scope payloads ready for vault sealing.
#[derive(Clone, Debug, Default)]
pub struct ExportedPersonalScopes {
    pub hosts: Option<HostsScopePayload>,
    pub keybindings: Option<KeybindingsScopePayload>,
    pub launch_configs: Option<LaunchConfigsScopePayload>,
    pub runbooks: Option<RunbooksScopePayload>,
    pub history: Option<HistorySyncSnapshot>,
    pub statuses: PersonalScopeStatusMap,
}

fn fail_scope(
    statuses: &mut PersonalScopeStatusMap,
    id: PersonalScopeId,
    err: String,
) -> (String, PersonalScopeStatusMap) {
    statuses.insert(
        id,
        ScopeSyncStatus::Error {
            message: err.clone(),
        },
    );
    (err, std::mem::take(statuses))
}

/// Exports all enabled Cloud Sync 2.0 personal scopes with explicit per-scope status and error
/// reporting (zero silent defaults). On failure, returns `(error_message, partial_statuses)`.
pub async fn export_personal_scopes(
    scopes: SyncScopes,
    current_config: &toml::Table,
    config_root: &Path,
    runbooks_provider: Option<&dyn RunbooksSyncProvider>,
    contributors: Option<&SyncContributorRegistry>,
    history_service: Option<&HistoryService>,
    exported_at: &str,
) -> Result<ExportedPersonalScopes, (String, PersonalScopeStatusMap)> {
    let mut out = ExportedPersonalScopes::default();

    if scopes.hosts {
        let hosts = match export_hosts_scope(current_config, exported_at.to_string()) {
            Ok(v) => v,
            Err(err) => return Err(fail_scope(&mut out.statuses, PersonalScopeId::Hosts, err)),
        };
        out.statuses.insert(
            PersonalScopeId::Hosts,
            ScopeSyncStatus::Synced {
                item_count: hosts.hosts.len(),
                updated_at: exported_at.to_string(),
            },
        );
        out.hosts = Some(hosts);
    }

    if scopes.keybindings {
        let kb = match export_keybindings_scope(current_config, exported_at.to_string()) {
            Ok(v) => v,
            Err(err) => {
                return Err(fail_scope(
                    &mut out.statuses,
                    PersonalScopeId::Keybindings,
                    err,
                ));
            }
        };
        out.statuses.insert(
            PersonalScopeId::Keybindings,
            ScopeSyncStatus::Synced {
                item_count: kb.keybindings.len(),
                updated_at: exported_at.to_string(),
            },
        );
        out.keybindings = Some(kb);
    }

    if scopes.launch_configs {
        let lc = match export_launch_configs_scope(config_root, exported_at.to_string()) {
            Ok(v) => v,
            Err(err) => {
                return Err(fail_scope(
                    &mut out.statuses,
                    PersonalScopeId::LaunchConfigs,
                    err,
                ));
            }
        };
        out.statuses.insert(
            PersonalScopeId::LaunchConfigs,
            ScopeSyncStatus::Synced {
                item_count: lc.configs.len(),
                updated_at: exported_at.to_string(),
            },
        );
        out.launch_configs = Some(lc);
    }

    if scopes.runbooks {
        match export_runbooks_scope(runbooks_provider, contributors, exported_at.to_string()) {
            Ok(Some((rb, count))) => {
                out.statuses.insert(
                    PersonalScopeId::Runbooks,
                    ScopeSyncStatus::Synced {
                        item_count: count,
                        updated_at: exported_at.to_string(),
                    },
                );
                out.runbooks = Some(rb);
            }
            Ok(None) => {
                let only_runbooks = !scopes.core_terminal
                    && !scopes.appearance
                    && !scopes.plugins
                    && !scopes.hosts
                    && !scopes.keybindings
                    && !scopes.launch_configs
                    && !scopes.history
                    && !scopes.encrypted_vault;
                if only_runbooks {
                    return Err(fail_scope(
                        &mut out.statuses,
                        PersonalScopeId::Runbooks,
                        "runbooks sync service is unavailable (enable pawsh.runbooks first)"
                            .to_string(),
                    ));
                }
                out.statuses.insert(
                    PersonalScopeId::Runbooks,
                    ScopeSyncStatus::Skipped {
                        reason: "pawsh.runbooks is not active".to_string(),
                    },
                );
            }
            Err(err) => {
                return Err(fail_scope(
                    &mut out.statuses,
                    PersonalScopeId::Runbooks,
                    err,
                ));
            }
        }
    }

    if scopes.history {
        let Some(svc) = history_service else {
            return Err(fail_scope(
                &mut out.statuses,
                PersonalScopeId::History,
                "command history service is unavailable for encrypted history sync".to_string(),
            ));
        };
        let raw_snap = match svc
            .export_sync_snapshot(
                MAX_SYNC_HISTORY_RECORDS,
                pawsh_core::u64_to_i64_sat(pawsh_core::unix_epoch_ms()),
            )
            .await
        {
            Ok(v) => v,
            Err(err) => {
                return Err(fail_scope(
                    &mut out.statuses,
                    PersonalScopeId::History,
                    format!("failed to export command history for sync: {err}"),
                ));
            }
        };
        let bounded = match prepare_history_snapshot_for_export(raw_snap) {
            Ok(v) => v,
            Err(err) => return Err(fail_scope(&mut out.statuses, PersonalScopeId::History, err)),
        };
        out.statuses.insert(
            PersonalScopeId::History,
            ScopeSyncStatus::Synced {
                item_count: bounded.records.len(),
                updated_at: exported_at.to_string(),
            },
        );
        out.history = Some(bounded);
    }

    Ok(out)
}

/// Decrypted personal scopes extracted from a remote [`crate::vault::DecryptedVaultBundle`].
#[derive(Clone, Debug, Default)]
pub struct IncomingPersonalScopes {
    pub hosts: Option<HostsScopePayload>,
    pub keybindings: Option<KeybindingsScopePayload>,
    pub launch_configs: Option<LaunchConfigsScopePayload>,
    pub runbooks: Option<RunbooksScopePayload>,
    pub history: Option<HistorySyncSnapshot>,
}

/// Applies all enabled decrypted personal scopes deterministically and idempotently, returning
/// per-scope statuses and any emitted [`crate::state::PendingSyncAction`]s.
pub async fn apply_personal_scopes(
    scopes: SyncScopes,
    incoming: IncomingPersonalScopes,
    merged_config: &mut toml::Table,
    config_root: &Path,
    runbooks_provider: Option<&dyn RunbooksSyncProvider>,
    contributors: Option<&SyncContributorRegistry>,
    history_service: Option<&HistoryService>,
) -> Result<
    (PersonalScopeStatusMap, Vec<crate::state::PendingSyncAction>),
    (String, PersonalScopeStatusMap),
> {
    let now = Timestamp::now().to_string();
    let mut statuses = PersonalScopeStatusMap::new();
    let mut actions = Vec::new();

    if scopes.hosts
        && let Some(hosts) = incoming.hosts
    {
        let count = match merge_hosts_into_config(merged_config, &hosts) {
            Ok(c) => c,
            Err(err) => return Err(fail_scope(&mut statuses, PersonalScopeId::Hosts, err)),
        };
        statuses.insert(
            PersonalScopeId::Hosts,
            ScopeSyncStatus::Synced {
                item_count: count,
                updated_at: now.clone(),
            },
        );
    }

    if scopes.keybindings
        && let Some(kb) = incoming.keybindings
    {
        let count = match merge_keybindings_into_config(merged_config, &kb) {
            Ok(c) => c,
            Err(err) => return Err(fail_scope(&mut statuses, PersonalScopeId::Keybindings, err)),
        };
        statuses.insert(
            PersonalScopeId::Keybindings,
            ScopeSyncStatus::Synced {
                item_count: count,
                updated_at: now.clone(),
            },
        );
    }

    if scopes.launch_configs
        && let Some(lc) = incoming.launch_configs
    {
        let count = match merge_launch_configs_on_disk(config_root, &lc) {
            Ok(c) => c,
            Err(err) => {
                return Err(fail_scope(
                    &mut statuses,
                    PersonalScopeId::LaunchConfigs,
                    err,
                ));
            }
        };
        statuses.insert(
            PersonalScopeId::LaunchConfigs,
            ScopeSyncStatus::Synced {
                item_count: count,
                updated_at: now.clone(),
            },
        );
    }

    if scopes.runbooks
        && let Some(rb) = incoming.runbooks
    {
        let (count, rb_actions) = match import_runbooks_scope(&rb, runbooks_provider, contributors)
        {
            Ok(v) => v,
            Err(err) => return Err(fail_scope(&mut statuses, PersonalScopeId::Runbooks, err)),
        };
        actions.extend(
            rb_actions
                .into_iter()
                .filter_map(crate::state::PendingSyncAction::from_contributor_action),
        );
        statuses.insert(
            PersonalScopeId::Runbooks,
            ScopeSyncStatus::Synced {
                item_count: count,
                updated_at: now.clone(),
            },
        );
    }

    if scopes.history
        && let Some(history_snap) = incoming.history
    {
        let Some(svc) = history_service else {
            return Err(fail_scope(
                &mut statuses,
                PersonalScopeId::History,
                "command history service is unavailable to merge synced history".to_string(),
            ));
        };
        let stats = match svc.merge_sync_snapshot(history_snap).await {
            Ok(s) => s,
            Err(err) => {
                return Err(fail_scope(
                    &mut statuses,
                    PersonalScopeId::History,
                    format!("failed to merge synced command history: {err}"),
                ));
            }
        };
        statuses.insert(
            PersonalScopeId::History,
            ScopeSyncStatus::Synced {
                item_count: stats.incoming,
                updated_at: now,
            },
        );
    }

    Ok((statuses, actions))
}

fn ensure_plugin_settings_table<'a>(
    root: &'a mut toml::Table,
    plugin_id: &str,
) -> Result<&'a mut toml::Table, String> {
    let plugins_entry = root
        .entry("plugins".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !plugins_entry.is_table() {
        return Err("corrupted [plugins] configuration table".to_string());
    }
    let plugins_tbl = plugins_entry
        .as_table_mut()
        .ok_or_else(|| "corrupted [plugins] configuration table".to_string())?;
    let settings_entry = plugins_tbl
        .entry("settings".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !settings_entry.is_table() {
        return Err("corrupted [plugins.settings] configuration table".to_string());
    }
    let settings_tbl = settings_entry
        .as_table_mut()
        .ok_or_else(|| "corrupted [plugins.settings] configuration table".to_string())?;
    let plugin_entry = settings_tbl
        .entry(plugin_id.to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !plugin_entry.is_table() {
        return Err(format!(
            "corrupted [plugins.settings.\"{plugin_id}\"] table"
        ));
    }
    plugin_entry
        .as_table_mut()
        .ok_or_else(|| format!("corrupted [plugins.settings.\"{plugin_id}\"] table"))
}
