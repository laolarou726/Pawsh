//! Structured field-level 3-way / 2-way diff and interactive conflict merge engine for
//! `pawsh.cloud_sync`.
//!
//! Compares local vs remote settings, SSH hosts, SSH tunnels, encrypted vault credentials,
//! SSH key pairs, and `SyncContributor` plugin scopes (e.g. `"snippets"`, `"triggers"`) by
//! stable item ID and individual field, automatically merging non-overlapping 3-way edits and
//! surfacing true concurrent conflicts with secret-field redaction and per-field or bulk
//! resolution.

use crate::crypto::sha256_hex;
use crate::i18n::CloudSyncKey;
use crate::vault::{VaultContributorScopeData, VaultCredentialItem, VaultSshKeyPair};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use zeroize::Zeroize;

/// Canonical plaintext snapshot used for field-level diffing, conflict merging, and encrypted
/// revision history snapshots.
///
/// Secrets inside `credentials`, `ssh_keys`, and sensitive `contributors` are wiped on drop and
/// redacted from `Debug`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDocumentSnapshot {
    /// Serialized `config.toml` table as JSON object (excluding `pawsh.cloud_sync`, `logging`, `update`).
    #[serde(default)]
    pub config_json: BTreeMap<String, JsonValue>,
    /// Custom `<config_root>/themes/*.toml` contents keyed by filename.
    #[serde(default)]
    pub custom_themes: BTreeMap<String, String>,
    /// Opt-in synced SSH credentials & key passphrases (zeroized on drop).
    #[serde(default)]
    pub credentials: Vec<VaultCredentialItem>,
    /// Opt-in synced SSH private/public key pairs (zeroized on drop).
    #[serde(default)]
    pub ssh_keys: Vec<VaultSshKeyPair>,
    /// Synced external plugin scopes (`SyncContributorRegistry`, e.g. `"snippets"`, `"triggers"`).
    #[serde(default)]
    pub contributors: BTreeMap<String, VaultContributorScopeData>,
}

impl Zeroize for SyncDocumentSnapshot {
    fn zeroize(&mut self) {
        for c in &mut self.credentials {
            c.zeroize();
        }
        self.credentials.clear();
        for k in &mut self.ssh_keys {
            k.zeroize();
        }
        self.ssh_keys.clear();
        for contrib in self.contributors.values_mut() {
            contrib.zeroize();
        }
        self.contributors.clear();
    }
}

impl Drop for SyncDocumentSnapshot {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for SyncDocumentSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncDocumentSnapshot")
            .field("config_sections", &self.config_json.len())
            .field("custom_themes", &self.custom_themes.len())
            .field("credentials", &self.credentials.len())
            .field("ssh_keys", &self.ssh_keys.len())
            .field("contributors", &self.contributors.len())
            .finish()
    }
}

impl SyncDocumentSnapshot {
    /// Builds a [`SyncDocumentSnapshot`] from a local `toml::Table` plus optional vault scopes.
    pub fn from_toml_table(
        table: &toml::Table,
        custom_themes: BTreeMap<String, String>,
        credentials: Vec<VaultCredentialItem>,
        ssh_keys: Vec<VaultSshKeyPair>,
        contributors: BTreeMap<String, VaultContributorScopeData>,
    ) -> Result<Self, String> {
        let mut config_json = BTreeMap::new();
        for (k, v) in table {
            if k == "logging" || k == "update" {
                continue;
            }
            let mut jv =
                serde_json::to_value(v).map_err(|e| format!("TOML->JSON failed for '{k}': {e}"))?;
            // Strip machine-local `pawsh.cloud_sync` settings from plugins table.
            if k == "plugins"
                && let Some(obj) = jv.as_object_mut()
            {
                if let Some(settings) = obj.get_mut("settings").and_then(JsonValue::as_object_mut) {
                    settings.remove(crate::PLUGIN_ID);
                }
                if let Some(enabled) = obj.get_mut("enabled").and_then(JsonValue::as_object_mut) {
                    enabled.remove(crate::PLUGIN_ID);
                }
            }
            config_json.insert(k.clone(), jv);
        }
        Ok(Self {
            config_json,
            custom_themes,
            credentials,
            ssh_keys,
            contributors,
        })
    }

    /// Converts `config_json` back to a `toml::Table` while preserving local `pawsh.cloud_sync`,
    /// `[logging]`, and `[update]` from `local_baseline`.
    pub fn to_merged_toml_table(
        &self,
        local_baseline: &toml::Table,
    ) -> Result<toml::Table, String> {
        let mut out = local_baseline.clone();
        let local_cloud_sync_settings = out
            .get("plugins")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get("settings"))
            .and_then(toml::Value::as_table)
            .and_then(|s| s.get(crate::PLUGIN_ID))
            .cloned();
        let local_cloud_sync_enabled = out
            .get("plugins")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get("enabled"))
            .and_then(toml::Value::as_table)
            .and_then(|e| e.get(crate::PLUGIN_ID))
            .cloned();

        for (k, v) in &self.config_json {
            if k == "logging" || k == "update" {
                continue;
            }
            let serialized = serde_json::to_string(v)
                .map_err(|e| format!("failed to serialize '{k}' to JSON: {e}"))?;
            let tv: toml::Value = serde_json::from_str(&serialized)
                .map_err(|e| format!("failed to convert '{k}' to TOML: {e}"))?;
            out.insert(k.clone(), tv);
        }

        // Unconditionally restore machine-local cloud_sync settings.
        if local_cloud_sync_settings.is_some() || local_cloud_sync_enabled.is_some() {
            let plugins_entry = out
                .entry("plugins".to_string())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(plugins_tbl) = plugins_entry.as_table_mut() {
                if let Some(cs_cfg) = local_cloud_sync_settings {
                    let settings = plugins_tbl
                        .entry("settings".to_string())
                        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                    if let Some(stbl) = settings.as_table_mut() {
                        stbl.insert(crate::PLUGIN_ID.to_string(), cs_cfg);
                    }
                }
                if let Some(cs_en) = local_cloud_sync_enabled {
                    let enabled = plugins_tbl
                        .entry("enabled".to_string())
                        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                    if let Some(etbl) = enabled.as_table_mut() {
                        etbl.insert(crate::PLUGIN_ID.to_string(), cs_en);
                    }
                }
            }
        }

        Ok(out)
    }

    /// Deterministic SHA-256 hash over canonical JSON representation (for revision history).
    #[must_use]
    pub fn content_hash(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        sha256_hex(&bytes)
    }
}

/// High-level category grouping conflicting fields in the interactive Diff UI.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictCategory {
    Settings,
    SshHost,
    SshTunnel,
    Credential,
    SshKey,
    Snippet,
    Trigger,
    CustomTheme,
    PluginScope(String),
}

impl ConflictCategory {
    #[must_use]
    pub const fn message_key(&self) -> CloudSyncKey {
        match self {
            Self::Settings => CloudSyncKey::ConflictCatSettings,
            Self::SshHost => CloudSyncKey::ConflictCatSshHost,
            Self::SshTunnel => CloudSyncKey::ConflictCatSshTunnel,
            Self::Credential => CloudSyncKey::ConflictCatCredential,
            Self::SshKey => CloudSyncKey::ConflictCatSshKey,
            Self::Snippet => CloudSyncKey::ConflictCatSnippet,
            Self::Trigger => CloudSyncKey::ConflictCatTrigger,
            Self::CustomTheme => CloudSyncKey::ConflictCatTheme,
            Self::PluginScope(_) => CloudSyncKey::ConflictCatPluginScope,
        }
    }

    #[must_use]
    pub fn i18n_key(&self) -> &'static str {
        self.message_key().key()
    }
}

/// Structural kind of field difference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffSideKind {
    Modified,
    OnlyLocal,
    OnlyRemote,
}

/// Selected resolution for an individual field conflict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldChoice {
    #[default]
    Local,
    Remote,
}

/// A single conflicting field between Local and Remote states.
#[derive(Clone, PartialEq, Eq)]
pub struct FieldConflict {
    /// Deterministic unique ID (e.g. `"ssh_host:prod-web:port"`).
    pub id: String,
    pub category: ConflictCategory,
    /// Stable item identifier (e.g. SSH host `id`, snippet `id`, credential `account_key`, section).
    pub item_id: String,
    /// Human-readable item title displayed in the Diff UI.
    pub item_label: String,
    /// Structured field name or dot-path (e.g. `"port"`, `"host"`, `"command"`, `"secret"`).
    pub field_path: String,
    pub diff_kind: DiffSideKind,
    pub base_display: Option<String>,
    pub local_display: Option<String>,
    pub remote_display: Option<String>,
    pub local_json: Option<JsonValue>,
    pub remote_json: Option<JsonValue>,
    /// When `true`, UI redacts both Local and Remote values until the user clicks Reveal.
    pub is_secret: bool,
    /// Ephemeral UI reveal state for secret fields (always starts `false`).
    pub revealed: bool,
    pub choice: FieldChoice,
}

impl Zeroize for FieldConflict {
    fn zeroize(&mut self) {
        if self.is_secret {
            if let Some(ref mut s) = self.base_display {
                s.zeroize();
            }
            if let Some(ref mut s) = self.local_display {
                s.zeroize();
            }
            if let Some(ref mut s) = self.remote_display {
                s.zeroize();
            }
            self.local_json = None;
            self.remote_json = None;
        }
    }
}

impl Drop for FieldConflict {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl fmt::Debug for FieldConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FieldConflict")
            .field("id", &self.id)
            .field("category", &self.category)
            .field("item_id", &self.item_id)
            .field("field_path", &self.field_path)
            .field("is_secret", &self.is_secret)
            .field("choice", &self.choice)
            .finish_non_exhaustive()
    }
}

impl FieldConflict {
    /// Returns the display text for Local or Remote, redacting secret fields when `!revealed`.
    #[must_use]
    pub fn display_local(&self) -> String {
        Self::format_side(self.local_display.as_deref(), self.is_secret, self.revealed)
    }

    #[must_use]
    pub fn display_remote(&self) -> String {
        Self::format_side(
            self.remote_display.as_deref(),
            self.is_secret,
            self.revealed,
        )
    }

    fn format_side(raw: Option<&str>, is_secret: bool, revealed: bool) -> String {
        match raw {
            None => "<removed / absent>".to_string(),
            Some(_) if is_secret && !revealed => "••••••••••••".to_string(),
            Some(text) => text.to_string(),
        }
    }
}

/// Metadata attached to an active interactive conflict resolution session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictMeta {
    pub vault_id: String,
    pub vault_label: String,
    pub remote_device: String,
    pub remote_updated_at: String,
    pub remote_revision: u64,
    pub remote_hash: String,
}

/// Interactive conflict resolution session comparing Local vs Remote (with optional 3-way base).
#[derive(Clone)]
pub struct ConflictSession {
    pub meta: ConflictMeta,
    pub local_snapshot: SyncDocumentSnapshot,
    pub remote_snapshot: SyncDocumentSnapshot,
    pub auto_merged_base: SyncDocumentSnapshot,
    pub auto_merged_count: usize,
    pub conflicts: Vec<FieldConflict>,
    pub filter_category: Option<ConflictCategory>,
}

impl fmt::Debug for ConflictSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConflictSession")
            .field("meta", &self.meta)
            .field("auto_merged_count", &self.auto_merged_count)
            .field("conflicts_count", &self.conflicts.len())
            .finish_non_exhaustive()
    }
}

impl ConflictSession {
    /// Computes a structured field-level 3-way (when `base` is `Some`) or 2-way diff between
    /// `local` and `remote`.
    pub fn compute(
        base: Option<&SyncDocumentSnapshot>,
        local: SyncDocumentSnapshot,
        remote: SyncDocumentSnapshot,
        meta: ConflictMeta,
    ) -> Self {
        let mut auto_merged = local.clone();
        let mut auto_merged_count = 0usize;
        let mut conflicts = Vec::new();

        // 1. Diff top-level config sections (terminal, ui, plugins.enabled, plugin settings)
        diff_config_sections(
            base.map(|b| &b.config_json),
            &local.config_json,
            &remote.config_json,
            &mut auto_merged.config_json,
            &mut auto_merged_count,
            &mut conflicts,
        );

        // 2. Diff custom themes by filename
        diff_string_maps(
            &ConflictCategory::CustomTheme,
            "theme",
            base.map(|b| &b.custom_themes),
            &local.custom_themes,
            &remote.custom_themes,
            &mut auto_merged.custom_themes,
            &mut auto_merged_count,
            &mut conflicts,
        );

        // 3. Diff encrypted SSH credentials by stable canonical `id` (secret redacted!)
        diff_credentials(
            base.map(|b| b.credentials.as_slice()),
            &local.credentials,
            &remote.credentials,
            &mut auto_merged.credentials,
            &mut auto_merged_count,
            &mut conflicts,
        );

        // 4. Diff opt-in SSH key pairs by stable `id` (private key redacted!)
        diff_ssh_keys(
            base.map(|b| b.ssh_keys.as_slice()),
            &local.ssh_keys,
            &remote.ssh_keys,
            &mut auto_merged.ssh_keys,
            &mut auto_merged_count,
            &mut conflicts,
        );

        // 5. Diff external plugin SyncContributor scopes (snippets, triggers, generic)
        diff_contributors(
            base.map(|b| &b.contributors),
            &local.contributors,
            &remote.contributors,
            &mut auto_merged.contributors,
            &mut auto_merged_count,
            &mut conflicts,
        );

        Self {
            meta,
            local_snapshot: local,
            remote_snapshot: remote,
            auto_merged_base: auto_merged,
            auto_merged_count,
            conflicts,
            filter_category: None,
        }
    }

    pub fn set_choice(&mut self, conflict_id: &str, choice: FieldChoice) {
        if let Some(c) = self.conflicts.iter_mut().find(|c| c.id == conflict_id) {
            c.choice = choice;
        }
    }

    pub fn accept_all_local(&mut self) {
        for c in &mut self.conflicts {
            c.choice = FieldChoice::Local;
        }
    }

    pub fn accept_all_remote(&mut self) {
        for c in &mut self.conflicts {
            c.choice = FieldChoice::Remote;
        }
    }

    pub fn toggle_reveal(&mut self, conflict_id: &str) {
        if let Some(c) = self.conflicts.iter_mut().find(|c| c.id == conflict_id)
            && c.is_secret
        {
            c.revealed = !c.revealed;
        }
    }

    pub fn set_filter(&mut self, category: Option<ConflictCategory>) {
        self.filter_category = category;
    }

    pub fn visible_conflicts(&self) -> Vec<&FieldConflict> {
        self.conflicts
            .iter()
            .filter(|c| {
                self.filter_category
                    .as_ref()
                    .is_none_or(|f| f == &c.category)
            })
            .collect()
    }

    pub fn local_selected_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.choice == FieldChoice::Local)
            .count()
    }

    pub fn remote_selected_count(&self) -> usize {
        self.conflicts
            .iter()
            .filter(|c| c.choice == FieldChoice::Remote)
            .count()
    }

    /// Wipes sensitive secret buffers held in this conflict session.
    pub fn wipe_secrets(&mut self) {
        for c in &mut self.conflicts {
            c.zeroize();
        }
        self.local_snapshot.zeroize();
        self.remote_snapshot.zeroize();
        self.auto_merged_base.zeroize();
    }

    /// Applies every auto-merged field and every per-field user selection (`Local` / `Remote`)
    /// to produce the deterministic merged [`SyncDocumentSnapshot`].
    pub fn build_merged_snapshot(&self) -> Result<SyncDocumentSnapshot, String> {
        let mut merged = self.auto_merged_base.clone();

        for conflict in &self.conflicts {
            let chosen_json = match conflict.choice {
                FieldChoice::Local => conflict.local_json.clone(),
                FieldChoice::Remote => conflict.remote_json.clone(),
            };
            match &conflict.category {
                ConflictCategory::Settings => {
                    apply_settings_choice(&mut merged.config_json, conflict, chosen_json);
                }
                ConflictCategory::SshHost => {
                    apply_named_array_choice(
                        &mut merged.config_json,
                        "pawsh.ssh",
                        "hosts",
                        conflict,
                        chosen_json,
                        &self.local_snapshot.config_json,
                        &self.remote_snapshot.config_json,
                    );
                }
                ConflictCategory::SshTunnel => {
                    apply_named_array_choice(
                        &mut merged.config_json,
                        "pawsh.ssh_tunnels",
                        "tunnels",
                        conflict,
                        chosen_json,
                        &self.local_snapshot.config_json,
                        &self.remote_snapshot.config_json,
                    );
                }
                ConflictCategory::CustomTheme => {
                    if let Some(JsonValue::String(s)) = chosen_json {
                        merged.custom_themes.insert(conflict.item_id.clone(), s);
                    } else {
                        merged.custom_themes.remove(&conflict.item_id);
                    }
                }
                ConflictCategory::Credential => {
                    apply_credential_choice(
                        &mut merged.credentials,
                        conflict,
                        &self.local_snapshot.credentials,
                        &self.remote_snapshot.credentials,
                    );
                }
                ConflictCategory::SshKey => {
                    apply_ssh_key_choice(
                        &mut merged.ssh_keys,
                        conflict,
                        &self.local_snapshot.ssh_keys,
                        &self.remote_snapshot.ssh_keys,
                    );
                }
                ConflictCategory::Snippet => {
                    apply_contributor_array_choice(
                        &mut merged.contributors,
                        "snippets",
                        "snippets",
                        conflict,
                        chosen_json,
                        &self.local_snapshot.contributors,
                        &self.remote_snapshot.contributors,
                    )?;
                }
                ConflictCategory::Trigger => {
                    apply_contributor_array_choice(
                        &mut merged.contributors,
                        "triggers",
                        "rules",
                        conflict,
                        chosen_json,
                        &self.local_snapshot.contributors,
                        &self.remote_snapshot.contributors,
                    )?;
                }
                ConflictCategory::PluginScope(scope_id) => match conflict.choice {
                    FieldChoice::Local => {
                        if let Some(v) = self.local_snapshot.contributors.get(scope_id) {
                            merged.contributors.insert(scope_id.clone(), v.clone());
                        } else {
                            merged.contributors.remove(scope_id);
                        }
                    }
                    FieldChoice::Remote => {
                        if let Some(v) = self.remote_snapshot.contributors.get(scope_id) {
                            merged.contributors.insert(scope_id.clone(), v.clone());
                        } else {
                            merged.contributors.remove(scope_id);
                        }
                    }
                },
            }
        }

        Ok(merged)
    }
}

// --- 3-way/2-way decision helper ---

enum ThreeWayDecision<'a, T> {
    Unchanged,
    TakeLocal,
    TakeRemote(&'a T),
    Delete,
    Conflict,
}

fn decide_three_way<'a, T: PartialEq>(
    base: Option<&'a T>,
    local: Option<&'a T>,
    remote: Option<&'a T>,
) -> ThreeWayDecision<'a, T> {
    if local == remote {
        return ThreeWayDecision::Unchanged;
    }
    if let Some(b) = base {
        if local == Some(b) {
            return match remote {
                Some(r) => ThreeWayDecision::TakeRemote(r),
                None => ThreeWayDecision::Delete,
            };
        }
        if remote == Some(b) {
            return if local.is_some() {
                ThreeWayDecision::TakeLocal
            } else {
                ThreeWayDecision::Delete
            };
        }
        // Both changed relative to base -> true concurrent conflict!
        return ThreeWayDecision::Conflict;
    }
    ThreeWayDecision::Conflict
}

fn format_json_compact(val: &JsonValue) -> String {
    match val {
        JsonValue::String(s) => s.clone(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Number(n) => n.to_string(),
        JsonValue::Null => "null".to_string(),
        _ => serde_json::to_string(val).unwrap_or_else(|_| "<object>".to_string()),
    }
}

fn is_sensitive_field_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("secret")
        || lower.contains("password")
        || lower.contains("passphrase")
        || lower.contains("token")
        || lower.contains("private_key")
        || lower.contains("api_key")
}

// --- Section diffing ---

fn diff_config_sections(
    base: Option<&BTreeMap<String, JsonValue>>,
    local: &BTreeMap<String, JsonValue>,
    remote: &BTreeMap<String, JsonValue>,
    merged: &mut BTreeMap<String, JsonValue>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let mut sections = BTreeSet::new();
    sections.extend(local.keys().cloned());
    sections.extend(remote.keys().cloned());

    for section in sections {
        let b_sec = base.and_then(|m| m.get(&section));
        let l_sec = local.get(&section);
        let r_sec = remote.get(&section);

        if section == "plugins" {
            diff_plugins_section(b_sec, l_sec, r_sec, merged, auto_merged_count, conflicts);
            continue;
        }

        if let (Some(JsonValue::Object(l_obj)), Some(JsonValue::Object(r_obj))) = (l_sec, r_sec) {
            let b_obj = b_sec.and_then(JsonValue::as_object);
            let mut m_obj = l_obj.clone();
            diff_json_object_fields(
                &ConflictCategory::Settings,
                &section,
                &format!("[{section}]"),
                b_obj,
                l_obj,
                r_obj,
                &mut m_obj,
                auto_merged_count,
                conflicts,
            );
            merged.insert(section, JsonValue::Object(m_obj));
        } else {
            match decide_three_way(b_sec, l_sec, r_sec) {
                ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {}
                ThreeWayDecision::TakeRemote(v) => {
                    merged.insert(section, v.clone());
                    *auto_merged_count += 1;
                }
                ThreeWayDecision::Delete => {
                    merged.remove(&section);
                    *auto_merged_count += 1;
                }
                ThreeWayDecision::Conflict => {
                    let diff_kind = match (l_sec, r_sec) {
                        (Some(_), None) => DiffSideKind::OnlyLocal,
                        (None, Some(_)) => DiffSideKind::OnlyRemote,
                        _ => DiffSideKind::Modified,
                    };
                    let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                        FieldChoice::Remote
                    } else {
                        FieldChoice::Local
                    };
                    conflicts.push(FieldConflict {
                        id: format!("settings:{section}:*"),
                        category: ConflictCategory::Settings,
                        item_id: section.clone(),
                        item_label: format!("[{section}]"),
                        field_path: "*".to_string(),
                        diff_kind,
                        base_display: b_sec.map(format_json_compact),
                        local_display: l_sec.map(format_json_compact),
                        remote_display: r_sec.map(format_json_compact),
                        local_json: l_sec.cloned(),
                        remote_json: r_sec.cloned(),
                        is_secret: false,
                        revealed: false,
                        choice: default_choice,
                    });
                }
            }
        }
    }
}

fn diff_plugins_section(
    base: Option<&JsonValue>,
    local: Option<&JsonValue>,
    remote: Option<&JsonValue>,
    merged: &mut BTreeMap<String, JsonValue>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let l_plugins = local.and_then(JsonValue::as_object);
    let r_plugins = remote.and_then(JsonValue::as_object);
    let b_plugins = base.and_then(JsonValue::as_object);

    let mut merged_plugins = l_plugins.cloned().unwrap_or_default();

    // Enabled flags
    let b_en = b_plugins
        .and_then(|p| p.get("enabled"))
        .and_then(JsonValue::as_object);
    let l_en = l_plugins
        .and_then(|p| p.get("enabled"))
        .and_then(JsonValue::as_object);
    let r_en = r_plugins
        .and_then(|p| p.get("enabled"))
        .and_then(JsonValue::as_object);
    if l_en.is_some() || r_en.is_some() {
        let empty = serde_json::Map::new();
        let l_map = l_en.unwrap_or(&empty);
        let r_map = r_en.unwrap_or(&empty);
        let mut m_map = l_map.clone();
        diff_json_object_fields(
            &ConflictCategory::Settings,
            "plugins.enabled",
            "Plugins Enabled",
            b_en,
            l_map,
            r_map,
            &mut m_map,
            auto_merged_count,
            conflicts,
        );
        merged_plugins.insert("enabled".to_string(), JsonValue::Object(m_map));
    }

    // Per-plugin settings
    let b_set = b_plugins
        .and_then(|p| p.get("settings"))
        .and_then(JsonValue::as_object);
    let l_set = l_plugins
        .and_then(|p| p.get("settings"))
        .and_then(JsonValue::as_object);
    let r_set = r_plugins
        .and_then(|p| p.get("settings"))
        .and_then(JsonValue::as_object);
    if l_set.is_some() || r_set.is_some() {
        let empty = serde_json::Map::new();
        let l_map = l_set.unwrap_or(&empty);
        let r_map = r_set.unwrap_or(&empty);
        let mut m_set = l_map.clone();

        let mut pids = BTreeSet::new();
        pids.extend(l_map.keys().cloned());
        pids.extend(r_map.keys().cloned());

        for pid in pids {
            if pid == crate::PLUGIN_ID {
                continue;
            }
            let b_p = b_set
                .and_then(|s| s.get(&pid))
                .and_then(JsonValue::as_object);
            let l_p = l_map.get(&pid).and_then(JsonValue::as_object);
            let r_p = r_map.get(&pid).and_then(JsonValue::as_object);
            let mut m_p = l_p.cloned().unwrap_or_default();

            let mut field_keys = BTreeSet::new();
            if let Some(lo) = l_p {
                field_keys.extend(lo.keys().cloned());
            }
            if let Some(ro) = r_p {
                field_keys.extend(ro.keys().cloned());
            }

            for fk in field_keys {
                if pid == "pawsh.ssh" && fk == "hosts" {
                    let b_arr = b_p
                        .and_then(|o| o.get("hosts"))
                        .and_then(JsonValue::as_array);
                    let l_arr = l_p
                        .and_then(|o| o.get("hosts"))
                        .and_then(JsonValue::as_array);
                    let r_arr = r_p
                        .and_then(|o| o.get("hosts"))
                        .and_then(JsonValue::as_array);
                    let merged_arr = diff_id_array(
                        &ConflictCategory::SshHost,
                        "ssh_host",
                        "name",
                        b_arr,
                        l_arr,
                        r_arr,
                        auto_merged_count,
                        conflicts,
                    );
                    m_p.insert("hosts".to_string(), JsonValue::Array(merged_arr));
                    continue;
                }
                if pid == "pawsh.ssh_tunnels" && fk == "tunnels" {
                    let b_arr = b_p
                        .and_then(|o| o.get("tunnels"))
                        .and_then(JsonValue::as_array);
                    let l_arr = l_p
                        .and_then(|o| o.get("tunnels"))
                        .and_then(JsonValue::as_array);
                    let r_arr = r_p
                        .and_then(|o| o.get("tunnels"))
                        .and_then(JsonValue::as_array);
                    let merged_arr = diff_id_array(
                        &ConflictCategory::SshTunnel,
                        "ssh_tunnel",
                        "name",
                        b_arr,
                        l_arr,
                        r_arr,
                        auto_merged_count,
                        conflicts,
                    );
                    m_p.insert("tunnels".to_string(), JsonValue::Array(merged_arr));
                    continue;
                }

                let bv = b_p.and_then(|o| o.get(&fk));
                let lv = l_p.and_then(|o| o.get(&fk));
                let rv = r_p.and_then(|o| o.get(&fk));
                match decide_three_way(bv, lv, rv) {
                    ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {}
                    ThreeWayDecision::TakeRemote(v) => {
                        m_p.insert(fk, v.clone());
                        *auto_merged_count += 1;
                    }
                    ThreeWayDecision::Delete => {
                        m_p.remove(&fk);
                        *auto_merged_count += 1;
                    }
                    ThreeWayDecision::Conflict => {
                        let diff_kind = match (lv, rv) {
                            (Some(_), None) => DiffSideKind::OnlyLocal,
                            (None, Some(_)) => DiffSideKind::OnlyRemote,
                            _ => DiffSideKind::Modified,
                        };
                        let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                            FieldChoice::Remote
                        } else {
                            FieldChoice::Local
                        };
                        let item_id = format!("plugins.settings.{pid}");
                        conflicts.push(FieldConflict {
                            id: format!("settings:{item_id}:{fk}"),
                            category: ConflictCategory::Settings,
                            item_id,
                            item_label: pid.clone(),
                            field_path: fk.clone(),
                            diff_kind,
                            base_display: bv.map(format_json_compact),
                            local_display: lv.map(format_json_compact),
                            remote_display: rv.map(format_json_compact),
                            local_json: lv.cloned(),
                            remote_json: rv.cloned(),
                            is_secret: is_sensitive_field_name(&fk),
                            revealed: false,
                            choice: default_choice,
                        });
                    }
                }
            }
            m_set.insert(pid, JsonValue::Object(m_p));
        }

        merged_plugins.insert("settings".to_string(), JsonValue::Object(m_set));
    }

    merged.insert("plugins".to_string(), JsonValue::Object(merged_plugins));
}

#[allow(
    clippy::too_many_arguments,
    reason = "three-way JSON object diff passes category, item metadata, three snapshots, and output accumulators"
)]
fn diff_json_object_fields(
    category: &ConflictCategory,
    item_id: &str,
    item_label: &str,
    base: Option<&serde_json::Map<String, JsonValue>>,
    local: &serde_json::Map<String, JsonValue>,
    remote: &serde_json::Map<String, JsonValue>,
    merged: &mut serde_json::Map<String, JsonValue>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let mut keys = BTreeSet::new();
    keys.extend(local.keys().cloned());
    keys.extend(remote.keys().cloned());

    for k in keys {
        let bv = base.and_then(|b| b.get(&k));
        let lv = local.get(&k);
        let rv = remote.get(&k);
        match decide_three_way(bv, lv, rv) {
            ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {}
            ThreeWayDecision::TakeRemote(v) => {
                merged.insert(k, v.clone());
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Delete => {
                merged.remove(&k);
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Conflict => {
                let diff_kind = match (lv, rv) {
                    (Some(_), None) => DiffSideKind::OnlyLocal,
                    (None, Some(_)) => DiffSideKind::OnlyRemote,
                    _ => DiffSideKind::Modified,
                };
                let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                    FieldChoice::Remote
                } else {
                    FieldChoice::Local
                };
                conflicts.push(FieldConflict {
                    id: format!("settings:{item_id}:{k}"),
                    category: category.clone(),
                    item_id: item_id.to_string(),
                    item_label: item_label.to_string(),
                    field_path: k.clone(),
                    diff_kind,
                    base_display: bv.map(format_json_compact),
                    local_display: lv.map(format_json_compact),
                    remote_display: rv.map(format_json_compact),
                    local_json: lv.cloned(),
                    remote_json: rv.cloned(),
                    is_secret: is_sensitive_field_name(&k),
                    revealed: false,
                    choice: default_choice,
                });
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "three-way ID-array diff passes category, key metadata, three snapshots, and output accumulators"
)]
fn diff_id_array(
    category: &ConflictCategory,
    prefix: &str,
    label_field: &str,
    base: Option<&Vec<JsonValue>>,
    local: Option<&Vec<JsonValue>>,
    remote: Option<&Vec<JsonValue>>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) -> Vec<JsonValue> {
    let index_by_id = |arr: Option<&Vec<JsonValue>>| -> BTreeMap<String, JsonValue> {
        let mut map = BTreeMap::new();
        if let Some(items) = arr {
            for (i, item) in items.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(JsonValue::as_str)
                    .map_or_else(|| format!("idx-{i}"), ToOwned::to_owned);
                map.insert(id, item.clone());
            }
        }
        map
    };

    let b_map = index_by_id(base);
    let l_map = index_by_id(local);
    let r_map = index_by_id(remote);

    let mut ids = BTreeSet::new();
    ids.extend(l_map.keys().cloned());
    ids.extend(r_map.keys().cloned());

    let mut merged_items = BTreeMap::new();
    for id in ids {
        let b_item = b_map.get(&id);
        let l_item = l_map.get(&id);
        let r_item = r_map.get(&id);

        match (l_item, r_item) {
            (Some(lv), Some(rv)) if lv == rv => {
                merged_items.insert(id, lv.clone());
            }
            (Some(JsonValue::Object(lo)), Some(JsonValue::Object(ro))) => {
                let bo = b_item.and_then(JsonValue::as_object);
                let label = lo
                    .get(label_field)
                    .or_else(|| ro.get(label_field))
                    .and_then(JsonValue::as_str)
                    .unwrap_or(&id)
                    .to_string();
                let mut mo = lo.clone();
                let mut fields = BTreeSet::new();
                fields.extend(lo.keys().cloned());
                fields.extend(ro.keys().cloned());
                for fk in fields {
                    if fk == "id" {
                        continue;
                    }
                    let bv = bo.and_then(|o| o.get(&fk));
                    let lfv = lo.get(&fk);
                    let rfv = ro.get(&fk);
                    match decide_three_way(bv, lfv, rfv) {
                        ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {}
                        ThreeWayDecision::TakeRemote(v) => {
                            mo.insert(fk, v.clone());
                            *auto_merged_count += 1;
                        }
                        ThreeWayDecision::Delete => {
                            mo.remove(&fk);
                            *auto_merged_count += 1;
                        }
                        ThreeWayDecision::Conflict => {
                            let diff_kind = match (lfv, rfv) {
                                (Some(_), None) => DiffSideKind::OnlyLocal,
                                (None, Some(_)) => DiffSideKind::OnlyRemote,
                                _ => DiffSideKind::Modified,
                            };
                            let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                                FieldChoice::Remote
                            } else {
                                FieldChoice::Local
                            };
                            conflicts.push(FieldConflict {
                                id: format!("{prefix}:{id}:{fk}"),
                                category: category.clone(),
                                item_id: id.clone(),
                                item_label: label.clone(),
                                field_path: fk.clone(),
                                diff_kind,
                                base_display: bv.map(format_json_compact),
                                local_display: lfv.map(format_json_compact),
                                remote_display: rfv.map(format_json_compact),
                                local_json: lfv.cloned(),
                                remote_json: rfv.cloned(),
                                is_secret: is_sensitive_field_name(&fk),
                                revealed: false,
                                choice: default_choice,
                            });
                        }
                    }
                }
                merged_items.insert(id, JsonValue::Object(mo));
            }
            (Some(lv), None) => {
                if base.is_some() && b_item == Some(lv) {
                    // Deleted on remote, unchanged on local -> accept remote deletion.
                    *auto_merged_count += 1;
                } else if base.is_some() && b_item.is_none() {
                    // Newly added on local only -> keep local automatically!
                    merged_items.insert(id, lv.clone());
                    *auto_merged_count += 1;
                } else {
                    // 2-way only-local or modified-vs-deleted -> keep local by default & surface conflict.
                    let label = lv
                        .get(label_field)
                        .and_then(JsonValue::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    merged_items.insert(id.clone(), lv.clone());
                    conflicts.push(FieldConflict {
                        id: format!("{prefix}:{id}:*"),
                        category: category.clone(),
                        item_id: id,
                        item_label: label,
                        field_path: "*".to_string(),
                        diff_kind: DiffSideKind::OnlyLocal,
                        base_display: b_item.map(format_json_compact),
                        local_display: Some(format_json_compact(lv)),
                        remote_display: None,
                        local_json: Some(lv.clone()),
                        remote_json: None,
                        is_secret: false,
                        revealed: false,
                        choice: FieldChoice::Local,
                    });
                }
            }
            (None, Some(rv)) => {
                if base.is_some() && b_item == Some(rv) {
                    // Deleted on local, unchanged on remote -> accept local deletion.
                    *auto_merged_count += 1;
                } else if base.is_some() && b_item.is_none() {
                    // Newly added on remote only -> auto-add remote!
                    merged_items.insert(id, rv.clone());
                    *auto_merged_count += 1;
                } else {
                    let label = rv
                        .get(label_field)
                        .and_then(JsonValue::as_str)
                        .unwrap_or(&id)
                        .to_string();
                    merged_items.insert(id.clone(), rv.clone());
                    conflicts.push(FieldConflict {
                        id: format!("{prefix}:{id}:*"),
                        category: category.clone(),
                        item_id: id,
                        item_label: label,
                        field_path: "*".to_string(),
                        diff_kind: DiffSideKind::OnlyRemote,
                        base_display: b_item.map(format_json_compact),
                        local_display: None,
                        remote_display: Some(format_json_compact(rv)),
                        local_json: None,
                        remote_json: Some(rv.clone()),
                        is_secret: false,
                        revealed: false,
                        choice: FieldChoice::Remote,
                    });
                }
            }
            (Some(lv), Some(rv)) => {
                merged_items.insert(id.clone(), lv.clone());
                conflicts.push(FieldConflict {
                    id: format!("{prefix}:{id}:*"),
                    category: category.clone(),
                    item_id: id.clone(),
                    item_label: id,
                    field_path: "*".to_string(),
                    diff_kind: DiffSideKind::Modified,
                    base_display: b_item.map(format_json_compact),
                    local_display: Some(format_json_compact(lv)),
                    remote_display: Some(format_json_compact(rv)),
                    local_json: Some(lv.clone()),
                    remote_json: Some(rv.clone()),
                    is_secret: false,
                    revealed: false,
                    choice: FieldChoice::Local,
                });
            }
            (None, None) => {}
        }
    }

    merged_items.into_values().collect()
}

#[allow(
    clippy::too_many_arguments,
    reason = "three-way string-map diff passes category, prefix, three snapshots, and output accumulators"
)]
fn diff_string_maps(
    category: &ConflictCategory,
    prefix: &str,
    base: Option<&BTreeMap<String, String>>,
    local: &BTreeMap<String, String>,
    remote: &BTreeMap<String, String>,
    merged: &mut BTreeMap<String, String>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let mut keys = BTreeSet::new();
    keys.extend(local.keys().cloned());
    keys.extend(remote.keys().cloned());
    for k in keys {
        let bv = base.and_then(|m| m.get(&k));
        let lv = local.get(&k);
        let rv = remote.get(&k);
        match decide_three_way(bv, lv, rv) {
            ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {}
            ThreeWayDecision::TakeRemote(v) => {
                merged.insert(k, v.clone());
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Delete => {
                merged.remove(&k);
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Conflict => {
                let diff_kind = match (lv, rv) {
                    (Some(_), None) => DiffSideKind::OnlyLocal,
                    (None, Some(_)) => DiffSideKind::OnlyRemote,
                    _ => DiffSideKind::Modified,
                };
                let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                    FieldChoice::Remote
                } else {
                    FieldChoice::Local
                };
                conflicts.push(FieldConflict {
                    id: format!("{prefix}:{k}:content"),
                    category: category.clone(),
                    item_id: k.clone(),
                    item_label: k,
                    field_path: "content".to_string(),
                    diff_kind,
                    base_display: bv.cloned(),
                    local_display: lv.cloned(),
                    remote_display: rv.cloned(),
                    local_json: lv.cloned().map(JsonValue::String),
                    remote_json: rv.cloned().map(JsonValue::String),
                    is_secret: false,
                    revealed: false,
                    choice: default_choice,
                });
            }
        }
    }
}

fn diff_credentials(
    base: Option<&[VaultCredentialItem]>,
    local: &[VaultCredentialItem],
    remote: &[VaultCredentialItem],
    merged: &mut Vec<VaultCredentialItem>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let b_map: BTreeMap<&str, &VaultCredentialItem> = base
        .unwrap_or(&[])
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let l_map: BTreeMap<&str, &VaultCredentialItem> =
        local.iter().map(|c| (c.id.as_str(), c)).collect();
    let r_map: BTreeMap<&str, &VaultCredentialItem> =
        remote.iter().map(|c| (c.id.as_str(), c)).collect();

    let mut ids = BTreeSet::new();
    ids.extend(l_map.keys().copied());
    ids.extend(r_map.keys().copied());

    let mut out = Vec::new();
    for id in ids {
        let bc = b_map.get(id).copied();
        let lc = l_map.get(id).copied();
        let rc = r_map.get(id).copied();

        let b_sec = bc.map(|c| &c.secret);
        let l_sec = lc.map(|c| &c.secret);
        let r_sec = rc.map(|c| &c.secret);

        match decide_three_way(b_sec, l_sec, r_sec) {
            ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {
                if let Some(c) = lc {
                    out.push(c.clone());
                }
            }
            ThreeWayDecision::TakeRemote(_) => {
                if let Some(c) = rc {
                    out.push(c.clone());
                    *auto_merged_count += 1;
                }
            }
            ThreeWayDecision::Delete => {
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Conflict => {
                let diff_kind = match (lc, rc) {
                    (Some(_), None) => DiffSideKind::OnlyLocal,
                    (None, Some(_)) => DiffSideKind::OnlyRemote,
                    _ => DiffSideKind::Modified,
                };
                let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                    FieldChoice::Remote
                } else {
                    FieldChoice::Local
                };
                if let Some(c) = if default_choice == FieldChoice::Remote {
                    rc
                } else {
                    lc
                } {
                    out.push(c.clone());
                }
                let label = lc
                    .or(rc)
                    .map_or_else(|| id.to_string(), |c| c.label.clone());
                conflicts.push(FieldConflict {
                    id: format!("credential:{id}:secret"),
                    category: ConflictCategory::Credential,
                    item_id: id.to_string(),
                    item_label: label,
                    field_path: "secret".to_string(),
                    diff_kind,
                    base_display: b_sec.cloned(),
                    local_display: l_sec.cloned(),
                    remote_display: r_sec.cloned(),
                    local_json: l_sec.cloned().map(JsonValue::String),
                    remote_json: r_sec.cloned().map(JsonValue::String),
                    is_secret: true,
                    revealed: false,
                    choice: default_choice,
                });
            }
        }
    }
    *merged = out;
}

fn diff_ssh_keys(
    base: Option<&[VaultSshKeyPair]>,
    local: &[VaultSshKeyPair],
    remote: &[VaultSshKeyPair],
    merged: &mut Vec<VaultSshKeyPair>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let b_map: BTreeMap<&str, &VaultSshKeyPair> = base
        .unwrap_or(&[])
        .iter()
        .map(|k| (k.id.as_str(), k))
        .collect();
    let l_map: BTreeMap<&str, &VaultSshKeyPair> =
        local.iter().map(|k| (k.id.as_str(), k)).collect();
    let r_map: BTreeMap<&str, &VaultSshKeyPair> =
        remote.iter().map(|k| (k.id.as_str(), k)).collect();

    let mut ids = BTreeSet::new();
    ids.extend(l_map.keys().copied());
    ids.extend(r_map.keys().copied());

    let mut out = Vec::new();
    for id in ids {
        let bk = b_map.get(id).copied();
        let lk = l_map.get(id).copied();
        let rk = r_map.get(id).copied();

        let b_pem = bk.map(|k| &k.private_key_pem);
        let l_pem = lk.map(|k| &k.private_key_pem);
        let r_pem = rk.map(|k| &k.private_key_pem);

        match decide_three_way(b_pem, l_pem, r_pem) {
            ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {
                if let Some(k) = lk {
                    out.push(k.clone());
                }
            }
            ThreeWayDecision::TakeRemote(_) => {
                if let Some(k) = rk {
                    out.push(k.clone());
                    *auto_merged_count += 1;
                }
            }
            ThreeWayDecision::Delete => {
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Conflict => {
                let diff_kind = match (lk, rk) {
                    (Some(_), None) => DiffSideKind::OnlyLocal,
                    (None, Some(_)) => DiffSideKind::OnlyRemote,
                    _ => DiffSideKind::Modified,
                };
                let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                    FieldChoice::Remote
                } else {
                    FieldChoice::Local
                };
                if let Some(k) = if default_choice == FieldChoice::Remote {
                    rk
                } else {
                    lk
                } {
                    out.push(k.clone());
                }
                conflicts.push(FieldConflict {
                    id: format!("ssh_key:{id}:private_key"),
                    category: ConflictCategory::SshKey,
                    item_id: id.to_string(),
                    item_label: format!("~/.ssh/{id}"),
                    field_path: "private_key".to_string(),
                    diff_kind,
                    base_display: bk.map(|k| k.fingerprint_sha256.clone()),
                    local_display: lk.map(|k| {
                        if k.fingerprint_sha256.is_empty() {
                            k.private_key_pem.clone()
                        } else {
                            format!(
                                "{} ({} bytes)",
                                k.fingerprint_sha256,
                                k.private_key_pem.len()
                            )
                        }
                    }),
                    remote_display: rk.map(|k| {
                        if k.fingerprint_sha256.is_empty() {
                            k.private_key_pem.clone()
                        } else {
                            format!(
                                "{} ({} bytes)",
                                k.fingerprint_sha256,
                                k.private_key_pem.len()
                            )
                        }
                    }),
                    local_json: l_pem.cloned().map(JsonValue::String),
                    remote_json: r_pem.cloned().map(JsonValue::String),
                    is_secret: true,
                    revealed: false,
                    choice: default_choice,
                });
            }
        }
    }
    *merged = out;
}

fn diff_contributors(
    base: Option<&BTreeMap<String, VaultContributorScopeData>>,
    local: &BTreeMap<String, VaultContributorScopeData>,
    remote: &BTreeMap<String, VaultContributorScopeData>,
    merged: &mut BTreeMap<String, VaultContributorScopeData>,
    auto_merged_count: &mut usize,
    conflicts: &mut Vec<FieldConflict>,
) {
    let mut scopes = BTreeSet::new();
    scopes.extend(local.keys().cloned());
    scopes.extend(remote.keys().cloned());

    for scope_id in scopes {
        let b_data = base.and_then(|m| m.get(&scope_id));
        let l_data = local.get(&scope_id);
        let r_data = remote.get(&scope_id);

        if l_data.map(|d| &d.payload_utf8) == r_data.map(|d| &d.payload_utf8) {
            if let Some(d) = l_data {
                merged.insert(scope_id, d.clone());
            }
            continue;
        }

        // Structured item-by-ID diff for known Wave-1 SyncContributors ("snippets" & "triggers").
        if (scope_id == "snippets" || scope_id == "triggers")
            && let (Some(ld), Some(rd)) = (l_data, r_data)
            && let (Ok(mut l_json), Ok(r_json)) = (
                serde_json::from_str::<JsonValue>(&ld.payload_utf8),
                serde_json::from_str::<JsonValue>(&rd.payload_utf8),
            )
        {
            let b_json =
                b_data.and_then(|bd| serde_json::from_str::<JsonValue>(&bd.payload_utf8).ok());
            let (cat, arr_key, label_field) = if scope_id == "snippets" {
                (ConflictCategory::Snippet, "snippets", "title")
            } else {
                (ConflictCategory::Trigger, "rules", "name")
            };
            let b_arr = b_json
                .as_ref()
                .and_then(|j| j.get(arr_key))
                .and_then(JsonValue::as_array);
            let l_arr = l_json.get(arr_key).and_then(JsonValue::as_array);
            let r_arr = r_json.get(arr_key).and_then(JsonValue::as_array);

            let merged_arr = diff_id_array(
                &cat,
                &scope_id,
                label_field,
                b_arr,
                l_arr,
                r_arr,
                auto_merged_count,
                conflicts,
            );
            if let Some(obj) = l_json.as_object_mut() {
                obj.insert(arr_key.to_string(), JsonValue::Array(merged_arr));
                // For snippets, union folder lists deterministically.
                if scope_id == "snippets"
                    && let (Some(lf), Some(rf)) = (
                        obj.get("folders").and_then(JsonValue::as_array),
                        r_json.get("folders").and_then(JsonValue::as_array),
                    )
                {
                    let mut folder_set = BTreeSet::new();
                    for f in lf.iter().chain(rf.iter()) {
                        if let Some(s) = f.as_str() {
                            folder_set.insert(s.to_string());
                        }
                    }
                    obj.insert(
                        "folders".to_string(),
                        JsonValue::Array(folder_set.into_iter().map(JsonValue::String).collect()),
                    );
                }
            }
            let mut merged_scope = ld.clone();
            if let Ok(serialized) = serde_json::to_string(&l_json) {
                merged_scope.payload_utf8 = serialized;
            }
            merged.insert(scope_id, merged_scope);
            continue;
        }

        // Generic contributor fallback
        let b_str = b_data.map(|d| &d.payload_utf8);
        let l_str = l_data.map(|d| &d.payload_utf8);
        let r_str = r_data.map(|d| &d.payload_utf8);
        match decide_three_way(b_str, l_str, r_str) {
            ThreeWayDecision::Unchanged | ThreeWayDecision::TakeLocal => {
                if let Some(d) = l_data {
                    merged.insert(scope_id, d.clone());
                }
            }
            ThreeWayDecision::TakeRemote(_) => {
                if let Some(d) = r_data {
                    merged.insert(scope_id, d.clone());
                    *auto_merged_count += 1;
                }
            }
            ThreeWayDecision::Delete => {
                merged.remove(&scope_id);
                *auto_merged_count += 1;
            }
            ThreeWayDecision::Conflict => {
                let diff_kind = match (l_data, r_data) {
                    (Some(_), None) => DiffSideKind::OnlyLocal,
                    (None, Some(_)) => DiffSideKind::OnlyRemote,
                    _ => DiffSideKind::Modified,
                };
                let default_choice = if diff_kind == DiffSideKind::OnlyRemote {
                    FieldChoice::Remote
                } else {
                    FieldChoice::Local
                };
                let sensitive =
                    l_data.is_some_and(|d| d.sensitive) || r_data.is_some_and(|d| d.sensitive);
                let label = l_data
                    .or(r_data)
                    .map_or_else(|| scope_id.clone(), |d| d.label.clone());
                conflicts.push(FieldConflict {
                    id: format!("plugin_scope:{scope_id}:payload"),
                    category: ConflictCategory::PluginScope(scope_id.clone()),
                    item_id: scope_id,
                    item_label: label,
                    field_path: "payload".to_string(),
                    diff_kind,
                    base_display: b_str.cloned(),
                    local_display: l_str.cloned(),
                    remote_display: r_str.cloned(),
                    local_json: l_str.cloned().map(JsonValue::String),
                    remote_json: r_str.cloned().map(JsonValue::String),
                    is_secret: sensitive,
                    revealed: false,
                    choice: default_choice,
                });
            }
        }
    }
}

// --- Resolution application helpers ---

fn apply_settings_choice(
    config_json: &mut BTreeMap<String, JsonValue>,
    conflict: &FieldConflict,
    chosen: Option<JsonValue>,
) {
    if conflict.field_path == "*" {
        match chosen {
            Some(v) => {
                config_json.insert(conflict.item_id.clone(), v);
            }
            None => {
                config_json.remove(&conflict.item_id);
            }
        }
        return;
    }

    if conflict.item_id == "plugins.enabled" {
        let plugins = config_json
            .entry("plugins".to_string())
            .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
        if let Some(p_obj) = plugins.as_object_mut() {
            let enabled = p_obj
                .entry("enabled".to_string())
                .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
            if let Some(e_obj) = enabled.as_object_mut() {
                match chosen {
                    Some(v) => {
                        e_obj.insert(conflict.field_path.clone(), v);
                    }
                    None => {
                        e_obj.remove(&conflict.field_path);
                    }
                }
            }
        }
        return;
    }

    if let Some(pid) = conflict.item_id.strip_prefix("plugins.settings.") {
        let plugins = config_json
            .entry("plugins".to_string())
            .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
        if let Some(p_obj) = plugins.as_object_mut() {
            let settings = p_obj
                .entry("settings".to_string())
                .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
            if let Some(s_obj) = settings.as_object_mut() {
                let p_cfg = s_obj
                    .entry(pid.to_string())
                    .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
                if let Some(po) = p_cfg.as_object_mut() {
                    match chosen {
                        Some(v) => {
                            po.insert(conflict.field_path.clone(), v);
                        }
                        None => {
                            po.remove(&conflict.field_path);
                        }
                    }
                }
            }
        }
        return;
    }

    let sec = config_json
        .entry(conflict.item_id.clone())
        .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
    if let Some(obj) = sec.as_object_mut() {
        match chosen {
            Some(v) => {
                obj.insert(conflict.field_path.clone(), v);
            }
            None => {
                obj.remove(&conflict.field_path);
            }
        }
    }
}

fn apply_named_array_choice(
    config_json: &mut BTreeMap<String, JsonValue>,
    plugin_id: &str,
    array_key: &str,
    conflict: &FieldConflict,
    chosen: Option<JsonValue>,
    local_cfg: &BTreeMap<String, JsonValue>,
    remote_cfg: &BTreeMap<String, JsonValue>,
) {
    let plugins = config_json
        .entry("plugins".to_string())
        .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
    let Some(p_obj) = plugins.as_object_mut() else {
        return;
    };
    let settings = p_obj
        .entry("settings".to_string())
        .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
    let Some(s_obj) = settings.as_object_mut() else {
        return;
    };
    let plugin_tbl = s_obj
        .entry(plugin_id.to_string())
        .or_insert_with(|| JsonValue::Object(serde_json::Map::new()));
    let Some(pt_obj) = plugin_tbl.as_object_mut() else {
        return;
    };
    let arr_val = pt_obj
        .entry(array_key.to_string())
        .or_insert_with(|| JsonValue::Array(Vec::new()));
    let Some(arr) = arr_val.as_array_mut() else {
        return;
    };

    apply_array_item_field_choice(arr, conflict, chosen, || {
        let src = match conflict.choice {
            FieldChoice::Local => local_cfg,
            FieldChoice::Remote => remote_cfg,
        };
        src.get("plugins")
            .and_then(|p| p.get("settings"))
            .and_then(|s| s.get(plugin_id))
            .and_then(|pt| pt.get(array_key))
            .and_then(JsonValue::as_array)
            .and_then(|a| {
                a.iter()
                    .find(|it| it.get("id").and_then(JsonValue::as_str) == Some(&conflict.item_id))
                    .cloned()
            })
    });
}

fn apply_contributor_array_choice(
    contributors: &mut BTreeMap<String, VaultContributorScopeData>,
    scope_id: &str,
    array_key: &str,
    conflict: &FieldConflict,
    chosen: Option<JsonValue>,
    local_contribs: &BTreeMap<String, VaultContributorScopeData>,
    remote_contribs: &BTreeMap<String, VaultContributorScopeData>,
) -> Result<(), String> {
    let Some(scope) = contributors.get_mut(scope_id) else {
        return Ok(());
    };
    let mut root: JsonValue = serde_json::from_str(&scope.payload_utf8)
        .map_err(|e| format!("invalid JSON in contributor '{scope_id}': {e}"))?;
    if let Some(arr) = root.get_mut(array_key).and_then(JsonValue::as_array_mut) {
        apply_array_item_field_choice(arr, conflict, chosen, || {
            let src = match conflict.choice {
                FieldChoice::Local => local_contribs,
                FieldChoice::Remote => remote_contribs,
            };
            let raw = src.get(scope_id)?;
            let parsed: JsonValue = serde_json::from_str(&raw.payload_utf8).ok()?;
            parsed
                .get(array_key)?
                .as_array()?
                .iter()
                .find(|it| it.get("id").and_then(JsonValue::as_str) == Some(&conflict.item_id))
                .cloned()
        });
    }
    scope.payload_utf8 = serde_json::to_string(&root)
        .map_err(|e| format!("failed to re-serialize contributor '{scope_id}': {e}"))?;
    Ok(())
}

fn apply_array_item_field_choice(
    arr: &mut Vec<JsonValue>,
    conflict: &FieldConflict,
    chosen: Option<JsonValue>,
    fallback_whole_item: impl FnOnce() -> Option<JsonValue>,
) {
    let pos = arr
        .iter()
        .position(|it| it.get("id").and_then(JsonValue::as_str) == Some(&conflict.item_id));

    if conflict.field_path == "*" {
        match chosen {
            Some(val) => {
                if let Some(idx) = pos {
                    arr[idx] = val;
                } else {
                    arr.push(val);
                }
            }
            None => {
                if let Some(idx) = pos {
                    arr.remove(idx);
                }
            }
        }
        return;
    }

    if let Some(idx) = pos {
        if let Some(obj) = arr[idx].as_object_mut() {
            match chosen {
                Some(v) => {
                    obj.insert(conflict.field_path.clone(), v);
                }
                None => {
                    obj.remove(&conflict.field_path);
                }
            }
        }
    } else if let Some(mut item) = fallback_whole_item() {
        if let Some(obj) = item.as_object_mut() {
            match chosen {
                Some(v) => {
                    obj.insert(conflict.field_path.clone(), v);
                }
                None => {
                    obj.remove(&conflict.field_path);
                }
            }
        }
        arr.push(item);
    }
}

fn apply_credential_choice(
    merged: &mut Vec<VaultCredentialItem>,
    conflict: &FieldConflict,
    local: &[VaultCredentialItem],
    remote: &[VaultCredentialItem],
) {
    let chosen_item = match conflict.choice {
        FieldChoice::Local => local.iter().find(|c| c.id == conflict.item_id),
        FieldChoice::Remote => remote.iter().find(|c| c.id == conflict.item_id),
    };
    merged.retain(|c| c.id != conflict.item_id);
    if let Some(item) = chosen_item {
        merged.push(item.clone());
    }
}

fn apply_ssh_key_choice(
    merged: &mut Vec<VaultSshKeyPair>,
    conflict: &FieldConflict,
    local: &[VaultSshKeyPair],
    remote: &[VaultSshKeyPair],
) {
    let chosen_item = match conflict.choice {
        FieldChoice::Local => local.iter().find(|k| k.id == conflict.item_id),
        FieldChoice::Remote => remote.iter().find(|k| k.id == conflict.item_id),
    };
    merged.retain(|k| k.id != conflict.item_id);
    if let Some(item) = chosen_item {
        merged.push(item.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::VaultCredentialKind;

    fn sample_snap(
        font_size: f64,
        host_port: u16,
        host_user: &str,
        cred_secret: &str,
        snippet_cmd: &str,
    ) -> SyncDocumentSnapshot {
        let toml_tbl: toml::Table = toml::from_str(&format!(
            r#"
[terminal]
font_size = {font_size:.1}

[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-api"
name = "Prod API"
host = "10.0.1.10"
port = {host_port}
username = "{host_user}"
"#
        ))
        .unwrap();

        let mut contributors = BTreeMap::new();
        contributors.insert(
            "snippets".to_string(),
            VaultContributorScopeData {
                scope_id: "snippets".to_string(),
                owner_plugin_id: "pawsh.snippets".to_string(),
                label: "Snippets".to_string(),
                sensitive: false,
                schema_version: 1,
                payload_utf8: serde_json::json!({
                    "schema_version": 1,
                    "folders": ["Ops"],
                    "snippets": [{
                        "id": "snip-1",
                        "title": "Deploy API",
                        "command": snippet_cmd,
                        "tags": ["ops"]
                    }]
                })
                .to_string(),
            },
        );

        SyncDocumentSnapshot::from_toml_table(
            &toml_tbl,
            BTreeMap::new(),
            vec![VaultCredentialItem {
                id: "password:deploy@10.0.1.10:22".to_string(),
                kind: VaultCredentialKind::Password,
                label: "deploy@10.0.1.10:22".to_string(),
                host: Some("10.0.1.10".to_string()),
                port: Some(22),
                username: Some("deploy".to_string()),
                key_path: None,
                secret: cred_secret.to_string(),
                updated_at: "2026-12-21T09:00:00Z".to_string(),
            }],
            Vec::new(),
            contributors,
        )
        .unwrap()
    }

    #[test]
    fn three_way_diff_auto_merges_disjoint_fields_and_resolves_per_field_conflicts_with_secret_redaction()
     {
        let base = sample_snap(14.0, 22, "ops", "base-pw", "deploy --v1");
        // Local changed font_size (non-overlapping), port (CONFLICT!), cred secret (CONFLICT!)
        let local = sample_snap(16.0, 2222, "ops", "local-pw-secret", "deploy --v1");
        // Remote changed username (non-overlapping), port (CONFLICT!), cred secret (CONFLICT!), snippet cmd (non-overlapping)
        let remote = sample_snap(14.0, 2200, "sre", "remote-pw-secret", "deploy --v2");

        let mut session = ConflictSession::compute(
            Some(&base),
            local,
            remote,
            ConflictMeta {
                vault_id: "personal".to_string(),
                vault_label: "Personal Vault".to_string(),
                remote_device: "workstation-b".to_string(),
                remote_updated_at: "2026-12-21T10:00:00Z".to_string(),
                remote_revision: 5,
                remote_hash: "abc123".to_string(),
            },
        );

        // Non-overlapping fields (`username` from remote, `snippet.command` from remote, `font_size` from local)
        // MUST auto-merge cleanly! Only `port` and `credential.secret` are true concurrent conflicts!
        assert_eq!(session.conflicts.len(), 2);
        assert!(session.auto_merged_count >= 2);

        let port_conflict = session
            .conflicts
            .iter()
            .find(|c| c.id == "ssh_host:prod-api:port")
            .expect("port conflict");
        assert!(!port_conflict.is_secret);
        assert_eq!(port_conflict.display_local(), "2222");
        assert_eq!(port_conflict.display_remote(), "2200");

        let cred_conflict = session
            .conflicts
            .iter()
            .find(|c| c.category == ConflictCategory::Credential)
            .expect("credential conflict");
        assert!(cred_conflict.is_secret);
        // Redacted by default!
        assert_eq!(cred_conflict.display_local(), "••••••••••••");
        assert_eq!(cred_conflict.display_remote(), "••••••••••••");

        // Toggle reveal shows plaintext for that specific secret field
        let cred_id = cred_conflict.id.clone();
        session.toggle_reveal(&cred_id);
        let cred_revealed = session.conflicts.iter().find(|c| c.id == cred_id).unwrap();
        assert_eq!(cred_revealed.display_local(), "local-pw-secret");
        assert_eq!(cred_revealed.display_remote(), "remote-pw-secret");

        // Partial resolution: choose Remote for port (2200) and Local for credential secret!
        session.set_choice("ssh_host:prod-api:port", FieldChoice::Remote);
        session.set_choice(&cred_id, FieldChoice::Local);

        let merged = session.build_merged_snapshot().expect("build merged");
        let merged_toml = merged.to_merged_toml_table(&toml::Table::new()).unwrap();
        // Auto-merged local font_size
        assert_eq!(merged_toml["terminal"]["font_size"].as_float(), Some(16.0));
        // Auto-merged remote username + chosen remote port
        let host0 = &merged_toml["plugins"]["settings"]["pawsh.ssh"]["hosts"][0];
        assert_eq!(host0["username"].as_str(), Some("sre"));
        assert_eq!(host0["port"].as_integer(), Some(2200));
        // Chosen local credential secret
        assert_eq!(merged.credentials[0].secret, "local-pw-secret");
        // Auto-merged remote snippet command
        assert!(
            merged.contributors["snippets"]
                .payload_utf8
                .contains("deploy --v2")
        );

        // Bulk Accept All Remote updates all choices cleanly
        session.accept_all_remote();
        assert_eq!(session.remote_selected_count(), 2);
        let all_remote = session.build_merged_snapshot().unwrap();
        assert_eq!(all_remote.credentials[0].secret, "remote-pw-secret");

        // Bulk Accept All Local updates all choices cleanly
        session.accept_all_local();
        assert_eq!(session.local_selected_count(), 2);
        let all_local = session.build_merged_snapshot().unwrap();
        assert_eq!(all_local.credentials[0].secret, "local-pw-secret");
    }

    #[test]
    fn two_way_diff_handles_ssh_tunnels_triggers_category_filter_and_wipe_secrets() {
        let local_tbl: toml::Table = toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh_tunnels".tunnels]]
id = "tun-pg"
name = "Postgres Tunnel"
local_port = 5432
"#,
        )
        .unwrap();
        let remote_tbl: toml::Table = toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh_tunnels".tunnels]]
id = "tun-pg"
name = "Postgres Tunnel"
local_port = 15432
"#,
        )
        .unwrap();

        let mut l_contribs = BTreeMap::new();
        l_contribs.insert(
            "triggers".to_string(),
            VaultContributorScopeData {
                scope_id: "triggers".to_string(),
                owner_plugin_id: "pawsh.triggers".to_string(),
                label: "Triggers".to_string(),
                sensitive: true,
                schema_version: 1,
                payload_utf8: serde_json::json!({
                    "schema_version": 1,
                    "enabled": true,
                    "rules": [{"id": "r1", "name": "Prod Alert", "pattern": "ERROR"}]
                })
                .to_string(),
            },
        );
        let mut r_contribs = BTreeMap::new();
        r_contribs.insert(
            "triggers".to_string(),
            VaultContributorScopeData {
                scope_id: "triggers".to_string(),
                owner_plugin_id: "pawsh.triggers".to_string(),
                label: "Triggers".to_string(),
                sensitive: true,
                schema_version: 1,
                payload_utf8: serde_json::json!({
                    "schema_version": 1,
                    "enabled": true,
                    "rules": [{"id": "r1", "name": "Prod Alert", "pattern": "CRITICAL|ERROR"}]
                })
                .to_string(),
            },
        );

        let local = SyncDocumentSnapshot::from_toml_table(
            &local_tbl,
            BTreeMap::new(),
            Vec::new(),
            Vec::new(),
            l_contribs,
        )
        .unwrap();
        let remote = SyncDocumentSnapshot::from_toml_table(
            &remote_tbl,
            BTreeMap::new(),
            Vec::new(),
            Vec::new(),
            r_contribs,
        )
        .unwrap();

        let mut session = ConflictSession::compute(
            None,
            local,
            remote,
            ConflictMeta {
                vault_id: "personal".to_string(),
                vault_label: "Personal Vault".to_string(),
                remote_device: "linux-box".to_string(),
                remote_updated_at: "2026-12-21T10:00:00Z".to_string(),
                remote_revision: 2,
                remote_hash: "h2".to_string(),
            },
        );

        assert_eq!(session.conflicts.len(), 2);
        session.set_filter(Some(ConflictCategory::SshTunnel));
        assert_eq!(session.visible_conflicts().len(), 1);
        assert_eq!(session.visible_conflicts()[0].field_path, "local_port");

        session.set_filter(Some(ConflictCategory::Trigger));
        assert_eq!(session.visible_conflicts().len(), 1);
        assert_eq!(session.visible_conflicts()[0].field_path, "pattern");

        session.set_filter(None);
        session.set_choice("ssh_tunnel:tun-pg:local_port", FieldChoice::Remote);
        session.set_choice("triggers:r1:pattern", FieldChoice::Remote);
        let merged = session.build_merged_snapshot().unwrap();
        let merged_tbl = merged.to_merged_toml_table(&toml::Table::new()).unwrap();
        assert_eq!(
            merged_tbl["plugins"]["settings"]["pawsh.ssh_tunnels"]["tunnels"][0]["local_port"]
                .as_integer(),
            Some(15432)
        );
        assert!(
            merged.contributors["triggers"]
                .payload_utf8
                .contains("CRITICAL|ERROR")
        );

        session.wipe_secrets();
        assert_eq!(session.local_snapshot.credentials.len(), 0);
    }
}
