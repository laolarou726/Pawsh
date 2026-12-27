//! Scoped Pawsh settings export, safe merge, and path-validated custom `themes/*.toml` packaging.
//!
//! **Invariants**:
//! - `[plugins.settings."pawsh.cloud_sync"]`, `[logging]`, and `[update]` are NEVER exported or
//!   overwritten by sync pulls (preventing secret leakage, machine-local path corruption, and
//!   infinite auto-sync loops).
//! - Unselected scopes preserve local settings untouched during pull.
//! - Custom theme filenames are strictly validated against directory traversal before writing.

use crate::PLUGIN_ID;
use crate::config::SyncScopes;
use crate::crypto::write_private_file_atomic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const PAYLOAD_SCHEMA_VERSION: u32 = 1;

const MAX_CUSTOM_THEME_FILES: usize = 64;
const MAX_CUSTOM_THEME_BYTES: usize = 512 * 1024;

/// Plugins belonging to the `Appearance` sync scope.
const APPEARANCE_PLUGIN_IDS: &[&str] = &[
    "pawsh.themes",
    "pawsh.window_effects",
    "pawsh.motion",
    "pawsh.minimap",
    "pawsh.status_bar",
];

/// Plaintext JSON settings bundle serialized inside the AES-256-GCM envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPayload {
    pub schema_version: u32,
    pub exported_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins_enabled: Option<BTreeMap<String, bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance_plugin_settings: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_plugin_settings: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_themes: Option<BTreeMap<String, String>>,
}

/// Extracts only the selected `scopes` from `current_config` and `<config_root>/themes/*.toml`.
pub fn export_payload(
    current_config: &toml::Table,
    config_root: &Path,
    scopes: SyncScopes,
    exported_at: String,
) -> Result<SyncPayload, String> {
    if !scopes.any_selected() {
        return Err("at least one sync scope must be enabled".to_string());
    }

    let mut payload = SyncPayload {
        schema_version: PAYLOAD_SCHEMA_VERSION,
        exported_at,
        terminal: None,
        ui: None,
        history: None,
        plugins_enabled: None,
        appearance_plugin_settings: None,
        other_plugin_settings: None,
        custom_themes: None,
    };

    if scopes.core_terminal {
        if let Some(term) = current_config.get("terminal") {
            payload.terminal = Some(toml_to_json(term)?);
        }
        if let Some(ui) = current_config.get("ui") {
            payload.ui = Some(toml_to_json(ui)?);
        }
        if let Some(hist) = current_config.get("history") {
            payload.history = Some(toml_to_json(hist)?);
        }
    }

    let plugins_table = current_config
        .get("plugins")
        .and_then(toml::Value::as_table);
    let settings_table = plugins_table
        .and_then(|p| p.get("settings"))
        .and_then(toml::Value::as_table);

    if scopes.appearance {
        let mut appearance_map = BTreeMap::new();
        if let Some(settings) = settings_table {
            for &pid in APPEARANCE_PLUGIN_IDS {
                if let Some(val) = settings.get(pid) {
                    appearance_map.insert(pid.to_string(), toml_to_json(val)?);
                }
            }
        }
        payload.appearance_plugin_settings = Some(appearance_map);
        payload.custom_themes = Some(read_custom_themes(config_root));
    }

    if scopes.plugins {
        let mut enabled_map = BTreeMap::new();
        if let Some(enabled) = plugins_table
            .and_then(|p| p.get("enabled"))
            .and_then(toml::Value::as_table)
        {
            for (k, v) in enabled {
                if k == PLUGIN_ID {
                    continue;
                }
                if let Some(b) = v.as_bool() {
                    enabled_map.insert(k.clone(), b);
                }
            }
        }
        payload.plugins_enabled = Some(enabled_map);

        let mut other_map = BTreeMap::new();
        if let Some(settings) = settings_table {
            for (pid, val) in settings {
                if pid == PLUGIN_ID || APPEARANCE_PLUGIN_IDS.contains(&pid.as_str()) {
                    continue;
                }
                let mut json_val = toml_to_json(val)?;
                // SSH host profiles are owned exclusively by the sanitized `hosts` personal scope
                // so toggling `hosts = false` never leaks or overwrites SSH host lists.
                if pid == "pawsh.ssh"
                    && let Some(obj) = json_val.as_object_mut()
                {
                    obj.remove("hosts");
                }
                other_map.insert(pid.clone(), json_val);
            }
        }
        payload.other_plugin_settings = Some(other_map);
    }

    Ok(payload)
}

/// Merges a decrypted [`SyncPayload`] into `local_config`, updating ONLY scopes enabled both in
/// `scopes` and present in `payload`. Always preserves local `pawsh.cloud_sync`, `[logging]`, and
/// `[update]` settings.
///
/// Returns `(merged_config_table, should_reload_custom_themes)`.
pub fn merge_payload_into_config(
    local_config: &toml::Table,
    payload: &SyncPayload,
    scopes: SyncScopes,
) -> Result<(toml::Table, bool), String> {
    if payload.schema_version != PAYLOAD_SCHEMA_VERSION {
        return Err(format!(
            "unsupported sync payload schema version {}",
            payload.schema_version
        ));
    }

    let mut merged = local_config.clone();

    if scopes.core_terminal {
        if let Some(term) = &payload.terminal {
            merged.insert("terminal".to_string(), json_to_toml(term)?);
        }
        if let Some(ui) = &payload.ui {
            merged.insert("ui".to_string(), json_to_toml(ui)?);
        }
        if let Some(hist) = &payload.history {
            merged.insert("history".to_string(), json_to_toml(hist)?);
        }
    }

    let plugins_entry = merged
        .entry("plugins".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !plugins_entry.is_table() {
        *plugins_entry = toml::Value::Table(toml::Table::new());
    }
    let plugins_tbl = plugins_entry.as_table_mut().expect("ensured plugins table");

    if scopes.plugins
        && let Some(enabled_map) = &payload.plugins_enabled
    {
        let enabled_entry = plugins_tbl
            .entry("enabled".to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !enabled_entry.is_table() {
            *enabled_entry = toml::Value::Table(toml::Table::new());
        }
        let enabled_tbl = enabled_entry.as_table_mut().expect("ensured enabled table");
        // Preserve local cloud_sync enabled state.
        let local_self = enabled_tbl.get(PLUGIN_ID).cloned();
        enabled_tbl.clear();
        for (pid, &flag) in enabled_map {
            if pid == PLUGIN_ID {
                continue;
            }
            enabled_tbl.insert(pid.clone(), toml::Value::Boolean(flag));
        }
        if let Some(val) = local_self {
            enabled_tbl.insert(PLUGIN_ID.to_string(), val);
        }
    }

    let settings_entry = plugins_tbl
        .entry("settings".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !settings_entry.is_table() {
        *settings_entry = toml::Value::Table(toml::Table::new());
    }
    let settings_tbl = settings_entry
        .as_table_mut()
        .expect("ensured settings table");

    // Preserve local cloud_sync settings unconditionally.
    let local_cloud_sync = settings_tbl.get(PLUGIN_ID).cloned();

    let mut reload_custom_themes = false;
    if scopes.appearance
        && let Some(appearance_map) = &payload.appearance_plugin_settings
    {
        for &pid in APPEARANCE_PLUGIN_IDS {
            if let Some(val) = appearance_map.get(pid) {
                settings_tbl.insert(pid.to_string(), json_to_toml(val)?);
            } else {
                settings_tbl.remove(pid);
            }
        }
        reload_custom_themes = payload
            .custom_themes
            .as_ref()
            .is_some_and(|m| !m.is_empty());
    }

    if scopes.plugins
        && let Some(other_map) = &payload.other_plugin_settings
    {
        // Preserve local `pawsh.ssh.hosts` when merging general plugin settings; host profiles
        // are merged explicitly and idempotently by the dedicated `hosts` personal scope.
        let preserved_ssh_hosts = settings_tbl
            .get("pawsh.ssh")
            .and_then(toml::Value::as_table)
            .and_then(|ssh| ssh.get("hosts"))
            .cloned();

        let keys_to_remove: Vec<String> = settings_tbl
            .keys()
            .filter(|k| k.as_str() != PLUGIN_ID && !APPEARANCE_PLUGIN_IDS.contains(&k.as_str()))
            .cloned()
            .collect();
        for key in keys_to_remove {
            settings_tbl.remove(&key);
        }
        for (pid, val) in other_map {
            if pid == PLUGIN_ID || APPEARANCE_PLUGIN_IDS.contains(&pid.as_str()) {
                continue;
            }
            let mut converted = json_to_toml(val)?;
            if pid == "pawsh.ssh"
                && let Some(tbl) = converted.as_table_mut()
            {
                tbl.remove("hosts");
            }
            settings_tbl.insert(pid.clone(), converted);
        }
        if let Some(local_hosts) = preserved_ssh_hosts {
            let ssh_entry = settings_tbl
                .entry("pawsh.ssh".to_string())
                .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if !ssh_entry.is_table() {
                *ssh_entry = toml::Value::Table(toml::Table::new());
            }
            if let Some(ssh_tbl) = ssh_entry.as_table_mut() {
                ssh_tbl.insert("hosts".to_string(), local_hosts);
            }
        }
    }

    if let Some(local_cfg) = local_cloud_sync {
        settings_tbl.insert(PLUGIN_ID.to_string(), local_cfg);
    } else {
        settings_tbl.remove(PLUGIN_ID);
    }

    Ok((merged, reload_custom_themes))
}

/// Validates a custom theme filename strictly against path traversal and invalid characters.
#[must_use]
pub fn is_safe_theme_filename(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 128
        || !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
    {
        return false;
    }
    if name.starts_with('.') || name.contains("..") || name.contains('/') || name.contains('\\') {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn read_custom_themes(config_root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let themes_dir = config_root.join("themes");
    let Ok(entries) = std::fs::read_dir(&themes_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_CUSTOM_THEME_FILES {
            break;
        }
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_safe_theme_filename(file_name) {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && usize::try_from(meta.len()).unwrap_or(usize::MAX) > MAX_CUSTOM_THEME_BYTES
        {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(&path)
            && content.len() <= MAX_CUSTOM_THEME_BYTES
        {
            out.insert(file_name.to_string(), content);
        }
    }
    out
}

/// Safely writes pulled custom `themes/*.toml` files into `<config_root>/themes/`, rejecting any
/// unsafe filename or oversized payload.
pub fn write_custom_themes(
    config_root: &Path,
    custom_themes: &BTreeMap<String, String>,
) -> Result<usize, String> {
    if custom_themes.is_empty() {
        return Ok(0);
    }
    let themes_dir = config_root.join("themes");
    let mut written = 0usize;
    for (name, content) in custom_themes.iter().take(MAX_CUSTOM_THEME_FILES) {
        if !is_safe_theme_filename(name) {
            return Err(format!("rejected unsafe custom theme filename: {name}"));
        }
        if content.len() > MAX_CUSTOM_THEME_BYTES {
            return Err(format!("custom theme file '{name}' exceeds 512 KiB limit"));
        }
        // Validate it parses as TOML before touching disk.
        let _: toml::Table = toml::from_str(content)
            .map_err(|e| format!("invalid TOML in custom theme '{name}': {e}"))?;
        write_private_file_atomic(&themes_dir.join(name), content.as_bytes())
            .map_err(|e| e.to_string())?;
        written += 1;
    }
    Ok(written)
}

fn toml_to_json(val: &toml::Value) -> Result<serde_json::Value, String> {
    serde_json::to_value(val).map_err(|e| format!("failed to serialize TOML to JSON: {e}"))
}

fn json_to_toml(val: &serde_json::Value) -> Result<toml::Value, String> {
    let serialized =
        serde_json::to_string(val).map_err(|e| format!("failed to serialize JSON value: {e}"))?;
    serde_json::from_str::<toml::Value>(&serialized)
        .map_err(|e| format!("failed to convert JSON value to TOML: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_local_config() -> toml::Table {
        toml::from_str(
            r#"
[terminal]
font_family = "JetBrains Mono"
font_size = 14.0

[ui]
locale = "en"

[logging]
level = "debug"

[plugins.enabled]
"pawsh.ssh" = true
"pawsh.cloud_sync" = true

[plugins.settings."pawsh.themes"]
active_theme = "tokyo-night"

[plugins.settings."pawsh.ssh"]
sidebar_open = false

[plugins.settings."pawsh.cloud_sync"]
provider = "web_dav"
webdav_url = "https://local.example/dav"
"#,
        )
        .expect("parse sample toml")
    }

    #[test]
    fn export_and_merge_respect_scopes_and_never_leak_cloud_sync_or_logging() {
        let dir = std::env::temp_dir().join(format!("pawsh-sync-payload-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("themes")).unwrap();
        std::fs::write(
            dir.join("themes").join("my-custom.toml"),
            "id = \"my-custom\"\nname = \"My Custom\"\n",
        )
        .unwrap();

        let local = sample_local_config();
        let exported = export_payload(
            &local,
            &dir,
            SyncScopes::default(),
            "2026-12-21T01:00:00Z".to_string(),
        )
        .expect("export payload");

        let json_str = serde_json::to_string(&exported).unwrap();
        assert!(!json_str.contains("pawsh.cloud_sync"));
        assert!(!json_str.contains("local.example"));
        assert!(!json_str.contains("debug"));
        assert!(
            exported
                .custom_themes
                .as_ref()
                .unwrap()
                .contains_key("my-custom.toml")
        );

        // Merge into a second machine with different local cloud_sync & logging; only pull appearance.
        let target: toml::Table = toml::from_str(
            r#"
[terminal]
font_family = "Cascadia Code"
font_size = 13.0

[logging]
level = "warn"

[plugins.settings."pawsh.themes"]
active_theme = "dracula"

[plugins.settings."pawsh.cloud_sync"]
provider = "s3"
s3_bucket = "machine-b-bucket"
"#,
        )
        .unwrap();

        let (merged, reload_themes) = merge_payload_into_config(
            &target,
            &exported,
            SyncScopes {
                core_terminal: false,
                appearance: true,
                plugins: false,
                ..SyncScopes::default()
            },
        )
        .expect("merge appearance only");

        assert!(reload_themes);
        // Terminal untouched because core_terminal = false.
        assert_eq!(
            merged["terminal"]["font_family"].as_str(),
            Some("Cascadia Code")
        );
        // Appearance updated from exported payload.
        assert_eq!(
            merged["plugins"]["settings"]["pawsh.themes"]["active_theme"].as_str(),
            Some("tokyo-night")
        );
        // Machine-local cloud_sync and logging MUST be preserved verbatim.
        assert_eq!(
            merged["plugins"]["settings"]["pawsh.cloud_sync"]["s3_bucket"].as_str(),
            Some("machine-b-bucket")
        );
        assert_eq!(merged["logging"]["level"].as_str(), Some("warn"));

        // Verify path traversal filenames are rejected by write_custom_themes.
        let mut evil = BTreeMap::new();
        evil.insert("../evil.toml".to_string(), "x = 1\n".to_string());
        write_custom_themes(&dir, &evil).unwrap_err();
        assert!(!is_safe_theme_filename("sub/theme.toml"));
        assert!(!is_safe_theme_filename(".hidden.toml"));
        assert!(is_safe_theme_filename("ocean-dark_2.toml"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
