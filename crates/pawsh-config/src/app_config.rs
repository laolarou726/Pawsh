use crate::appearance::ProfileAppearancesConfig;
use crate::history::HistorySettings;
use crate::keybindings::KeybindingsConfig;
use crate::logging::LogConfig;
use crate::migrations::{CURRENT_CONFIG_VERSION, default_config_version};
use crate::plugins::PluginsConfig;
use crate::terminal::TerminalSettings;
use crate::ui::UiSettings;
use crate::update::UpdateSettings;
use crate::window::WindowSettings;
use crate::workspace::WorkspaceSettings;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Top-level persisted Pawsh configuration (`config.toml`).
///
/// Core owns `config_version`, `[terminal]`, `[ui]`, `[window]`, `[workspace]`, `[history]`,
/// `[logging]`, `[update]`, `[keybindings]`, `[profile_appearances]`, and `[plugins]`;
/// all non-core feature settings (SSH hosts, active theme, acrylic backdrop, status bar
/// visibility, etc.) live inside `[plugins.settings.*]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[schemars(title = "Pawsh Configuration")]
pub struct AppConfig {
    /// Persisted configuration schema version (`CURRENT_CONFIG_VERSION = 2`).
    ///
    /// Legacy unversioned `1.x` configs are migrated automatically through the versioned
    /// migration pipeline (`v0 -> v1 -> v2`) with an atomic pre-migration backup.
    #[serde(default = "default_config_version")]
    pub config_version: u32,
    pub terminal: TerminalSettings,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub window: WindowSettings,
    #[serde(default)]
    pub workspace: WorkspaceSettings,
    #[serde(default)]
    pub history: HistorySettings,
    #[serde(default)]
    pub logging: LogConfig,
    #[serde(default)]
    pub update: UpdateSettings,
    #[serde(default, skip_serializing_if = "KeybindingsConfig::is_empty")]
    pub keybindings: KeybindingsConfig,
    #[serde(default, skip_serializing_if = "ProfileAppearancesConfig::is_empty")]
    pub profile_appearances: ProfileAppearancesConfig,
    pub plugins: PluginsConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CURRENT_CONFIG_VERSION,
            terminal: TerminalSettings::default(),
            ui: UiSettings::default(),
            window: WindowSettings::default(),
            workspace: WorkspaceSettings::default(),
            history: HistorySettings::default(),
            logging: LogConfig::default(),
            update: UpdateSettings::default(),
            keybindings: KeybindingsConfig::default(),
            profile_appearances: ProfileAppearancesConfig::default(),
            plugins: PluginsConfig::default(),
        }
    }
}

impl AppConfig {
    /// Returns a clamped copy with all numeric bounds and overrides sanitized.
    pub fn clamped(&self) -> Self {
        Self {
            config_version: self.config_version.max(CURRENT_CONFIG_VERSION),
            terminal: self.terminal.clamped(),
            ui: self.ui.clamped(),
            window: self.window.clamped(),
            workspace: self.workspace.clamped(),
            history: self.history.clamped(),
            logging: self.logging.clamped(),
            update: self.update.clamped(),
            keybindings: self.keybindings.sanitized(),
            profile_appearances: self.profile_appearances.clamped(),
            plugins: self.plugins.clone(),
        }
    }
}

/// Transparently migrates legacy v0 top-level `config.toml` keys (`active_theme`, `[acrylic]`,
/// `sidebar_open`, `sidebar_width`, `[[ssh_hosts]]`) into `[plugins.settings."pawsh.*"]`
/// without clobbering any existing v1 plugin tables.
///
/// Returns `true` if any legacy fields were migrated.
pub fn migrate_legacy_v0_table(root: &mut toml::Table) -> bool {
    let mut migrated = false;

    let legacy_theme = root.remove("active_theme");
    let legacy_acrylic = root.remove("acrylic");
    let legacy_sidebar_open = root.remove("sidebar_open");
    let legacy_sidebar_width = root.remove("sidebar_width");
    let legacy_ssh_hosts = root.remove("ssh_hosts");

    if legacy_theme.is_none()
        && legacy_acrylic.is_none()
        && legacy_sidebar_open.is_none()
        && legacy_sidebar_width.is_none()
        && legacy_ssh_hosts.is_none()
    {
        return false;
    }

    let plugins_entry = root
        .entry("plugins".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    let Some(plugins_table) = plugins_entry.as_table_mut() else {
        return false;
    };
    let settings_entry = plugins_table
        .entry("settings".to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    let Some(settings_table) = settings_entry.as_table_mut() else {
        return false;
    };

    // 1. Legacy `active_theme` -> `[plugins.settings."pawsh.themes"]`
    if let Some(theme_val) = legacy_theme {
        let tbl = ensure_plugin_table(settings_table, "pawsh.themes");
        if !tbl.contains_key("active_theme") {
            tbl.insert("active_theme".to_string(), theme_val);
            migrated = true;
        }
    }

    // 2. Legacy `[acrylic]` -> `[plugins.settings."pawsh.window_effects"]` + `show_status_bar` -> `pawsh.status_bar`
    if let Some(toml::Value::Table(mut acrylic_tbl)) = legacy_acrylic {
        if let Some(show_sb) = acrylic_tbl.remove("show_status_bar") {
            let sb_tbl = ensure_plugin_table(settings_table, "pawsh.status_bar");
            if !sb_tbl.contains_key("visible") {
                sb_tbl.insert("visible".to_string(), show_sb);
                migrated = true;
            }
        }
        let fx_tbl = ensure_plugin_table(settings_table, "pawsh.window_effects");
        for (k, v) in acrylic_tbl {
            if !fx_tbl.contains_key(&k) {
                fx_tbl.insert(k, v);
                migrated = true;
            }
        }
    }

    // 3. Legacy `sidebar_open`, `sidebar_width`, `[[ssh_hosts]]` -> `[plugins.settings."pawsh.ssh"]`
    if legacy_sidebar_open.is_some() || legacy_sidebar_width.is_some() || legacy_ssh_hosts.is_some()
    {
        let ssh_tbl = ensure_plugin_table(settings_table, "pawsh.ssh");
        if let Some(v) = legacy_sidebar_open
            && !ssh_tbl.contains_key("sidebar_open")
        {
            ssh_tbl.insert("sidebar_open".to_string(), v);
            migrated = true;
        }
        if let Some(v) = legacy_sidebar_width
            && !ssh_tbl.contains_key("sidebar_width")
        {
            ssh_tbl.insert("sidebar_width".to_string(), v);
            migrated = true;
        }
        if let Some(v) = legacy_ssh_hosts
            && !ssh_tbl.contains_key("hosts")
        {
            ssh_tbl.insert("hosts".to_string(), v);
            migrated = true;
        }
    }

    migrated
}

fn ensure_plugin_table<'a>(
    settings_table: &'a mut toml::Table,
    plugin_id: &str,
) -> &'a mut toml::Table {
    let entry = settings_table
        .entry(plugin_id.to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !entry.is_table() {
        *entry = toml::Value::Table(toml::Table::new());
    }
    entry.as_table_mut().expect("ensured table")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_v0_config_migrates_without_clobbering_v1() {
        let raw = r#"
active_theme = "tokyo-night"
sidebar_open = false
sidebar_width = 300.0

[acrylic]
backdrop_mode = "transparent"
window_opacity = 0.77
show_status_bar = false

[[ssh_hosts]]
id = "prod-1"
name = "Prod"
host = "10.0.0.1"
username = "ubuntu"

[plugins.settings."pawsh.themes"]
active_theme = "dracula"
"#;
        let mut table: toml::Table = toml::from_str(raw).unwrap();
        assert!(migrate_legacy_v0_table(&mut table));

        let cfg: AppConfig = toml::Value::Table(table).try_into().unwrap();
        // Existing v1 active_theme ("dracula") MUST NOT be clobbered by legacy ("tokyo-night")
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("active_theme"))
                .and_then(|v| v.as_str()),
            Some("dracula")
        );
        // Legacy acrylic + show_status_bar + ssh_hosts migrated cleanly
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.window_effects")
                .and_then(|v| v.get("backdrop_mode"))
                .and_then(|v| v.as_str()),
            Some("transparent")
        );
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.status_bar")
                .and_then(|v| v.get("visible"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.ssh")
                .and_then(|v| v.get("sidebar_open"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.ssh")
                .and_then(|v| v.get("hosts"))
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );
    }
}
