//! Ordered, versioned configuration migration pipeline (`v0/unversioned -> v1 -> v2`) with
//! atomic pre-migration backups and forward-version preservation (`P6.4`).
//!
//! Migrations execute on the raw parsed [`toml::Table`] **before** final typed deserialization
//! into [`crate::AppConfig`], allowing legacy or renamed keys to be upgraded cleanly while
//! refusing to downgrade or clobber configurations saved by newer versions of Pawsh.

use crate::app_config::migrate_legacy_v0_table;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Current configuration schema version persisted in `config.toml` (`Pawsh 2.0`).
pub const CURRENT_CONFIG_VERSION: u32 = 2;

/// Top-level TOML key storing the configuration schema version.
pub const CONFIG_VERSION_FIELD: &str = "config_version";

/// Filename prefix for automatic atomic pre-migration backups in the config directory.
pub const PRE_MIGRATION_BACKUP_PREFIX: &str = "config.toml.pre-migration-";

/// Maximum number of pre-migration backups retained inside the config directory.
pub const MAX_PRE_MIGRATION_BACKUPS: usize = 5;

/// Default `config_version` used when constructing [`crate::AppConfig`] or deserializing
/// a config snippet directly without running the table migration pipeline.
#[inline]
#[must_use]
pub const fn default_config_version() -> u32 {
    CURRENT_CONFIG_VERSION
}

/// Result returned by an individual [`MigrationStep`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationStepResult {
    /// Whether any table field (beyond bumping `config_version`) was normalized or moved.
    pub changed: bool,
    /// Human-readable audit notes describing changes performed by this step.
    pub notes: Vec<String>,
}

/// Descriptor for a single ordered migration step `from_version -> to_version`.
#[derive(Clone, Copy, Debug)]
pub struct MigrationStep {
    pub from_version: u32,
    pub to_version: u32,
    pub name: &'static str,
    pub apply: fn(&mut toml::Table) -> MigrationStepResult,
}

/// Outcome of running [`migrate_config_table`] on a raw parsed TOML root table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrationOutcome {
    /// Config is already at [`CURRENT_CONFIG_VERSION`] — idempotent no-op.
    UpToDate { version: u32 },
    /// Config was migrated cleanly from `from_version` to `to_version`.
    Migrated {
        from_version: u32,
        to_version: u32,
        steps_applied: Vec<&'static str>,
        notes: Vec<String>,
    },
    /// Config carries a newer `config_version > CURRENT_CONFIG_VERSION` (saved by a newer Pawsh).
    /// Loaded best-effort WITHOUT mutating, downgrading, or clobbering disk.
    FutureVersion {
        file_version: u32,
        supported_version: u32,
    },
    /// `config_version` was present with an invalid type or negative integer; left untouched so
    /// typed deserialization surfaces an exact line/column error into recovery mode.
    InvalidVersionField,
}

impl MigrationOutcome {
    /// Returns `true` when one or more migration steps upgraded the table.
    #[inline]
    #[must_use]
    pub const fn was_migrated(&self) -> bool {
        matches!(self, Self::Migrated { .. })
    }

    /// Returns `Some(file_version)` when the file was saved by a newer Pawsh release.
    #[inline]
    #[must_use]
    pub const fn future_version(&self) -> Option<u32> {
        match self {
            Self::FutureVersion { file_version, .. } => Some(*file_version),
            _ => None,
        }
    }
}

/// Ordered registry of all versioned `config.toml` migrations (`v0 -> v1 -> v2`).
#[must_use]
pub const fn registered_migrations() -> &'static [MigrationStep] {
    &[
        MigrationStep {
            from_version: 0,
            to_version: 1,
            name: "v0_to_v1_normalize_legacy_1x",
            apply: migrate_v0_to_v1,
        },
        MigrationStep {
            from_version: 1,
            to_version: 2,
            name: "v1_to_v2_upgrade_2_0",
            apply: migrate_v1_to_v2,
        },
    ]
}

/// Inspects `config_version` on a raw TOML root table:
/// - Absent => `Ok(0)` (legacy unversioned `1.x` config)
/// - Non-negative integer fitting in `u32` => `Ok(v)`
/// - Invalid type / negative value => `Err(())` (preserved for typed deserialization error)
fn inspect_table_version(root: &toml::Table) -> Result<u32, ()> {
    let Some(raw) = root.get(CONFIG_VERSION_FIELD) else {
        return Ok(0);
    };
    let Some(n) = raw.as_integer() else {
        return Err(());
    };
    u32::try_from(n).map_err(|_| ())
}

/// Executes all applicable migrations in order on `root` before final typed deserialization.
///
/// Guarantees:
/// - `v0` (missing `config_version`) upgrades `v0 -> v1 -> v2`.
/// - `v1` upgrades `v1 -> v2`.
/// - `v2` (`CURRENT_CONFIG_VERSION`) is an exact idempotent no-op.
/// - `v > CURRENT_CONFIG_VERSION` is preserved untouched (never downgraded or rewritten).
/// - Invalid `config_version` values are preserved untouched so recovery mode reports exact TOML
///   line/column diagnostics.
pub fn migrate_config_table(root: &mut toml::Table) -> MigrationOutcome {
    let Ok(start_version) = inspect_table_version(root) else {
        return MigrationOutcome::InvalidVersionField;
    };

    if start_version == CURRENT_CONFIG_VERSION {
        return MigrationOutcome::UpToDate {
            version: start_version,
        };
    }

    if start_version > CURRENT_CONFIG_VERSION {
        return MigrationOutcome::FutureVersion {
            file_version: start_version,
            supported_version: CURRENT_CONFIG_VERSION,
        };
    }

    let mut current = start_version;
    let mut steps_applied = Vec::new();
    let mut notes = Vec::new();

    for step in registered_migrations() {
        if step.from_version == current && step.to_version <= CURRENT_CONFIG_VERSION {
            let res = (step.apply)(root);
            root.insert(
                CONFIG_VERSION_FIELD.to_string(),
                toml::Value::Integer(i64::from(step.to_version)),
            );
            current = step.to_version;
            steps_applied.push(step.name);
            notes.extend(res.notes);
        }
    }

    MigrationOutcome::Migrated {
        from_version: start_version,
        to_version: current,
        steps_applied,
        notes,
    }
}

/// Step 1 (`v0 -> v1`): normalizes legacy unversioned `1.x` configs without losing user settings.
///
/// - Migrates legacy top-level keys (`active_theme`, `[acrylic]`, `sidebar_open`, `sidebar_width`,
///   `[[ssh_hosts]]`) into `[plugins.settings."pawsh.*"]` without clobbering existing plugin tables.
/// - Migrates deprecated key aliases cleanly if the canonical key is absent:
///   - `[ui].language` -> `[ui].locale`
///   - `[ui].density` -> `[ui].ui_density`
///   - `[terminal].cursor_shape` -> `[terminal].cursor_style`
///   - `[terminal].bell_audio` -> `[terminal].audio_bell`
///   - `[logging].directory` -> `[logging].log_dir`
fn migrate_v0_to_v1(root: &mut toml::Table) -> MigrationStepResult {
    let mut result = MigrationStepResult::default();

    if migrate_legacy_v0_table(root) {
        result.changed = true;
        result
            .notes
            .push("migrated legacy top-level keys into [plugins.settings.*]".to_string());
    }

    if let Some(ui) = root.get_mut("ui").and_then(toml::Value::as_table_mut) {
        if rename_key_without_clobber(ui, "language", "locale") {
            result.changed = true;
            result
                .notes
                .push("migrated ui.language -> ui.locale".to_string());
        }
        if rename_key_without_clobber(ui, "density", "ui_density") {
            result.changed = true;
            result
                .notes
                .push("migrated ui.density -> ui.ui_density".to_string());
        }
    }

    if let Some(term) = root.get_mut("terminal").and_then(toml::Value::as_table_mut) {
        if rename_key_without_clobber(term, "cursor_shape", "cursor_style") {
            result.changed = true;
            result
                .notes
                .push("migrated terminal.cursor_shape -> terminal.cursor_style".to_string());
        }
        if rename_key_without_clobber(term, "bell_audio", "audio_bell") {
            result.changed = true;
            result
                .notes
                .push("migrated terminal.bell_audio -> terminal.audio_bell".to_string());
        }
    }

    if let Some(logging) = root.get_mut("logging").and_then(toml::Value::as_table_mut)
        && rename_key_without_clobber(logging, "directory", "log_dir")
    {
        result.changed = true;
        result
            .notes
            .push("migrated logging.directory -> logging.log_dir".to_string());
    }

    result
}

/// Step 2 (`v1 -> v2`): upgrades `1.x` configs to Pawsh `2.0` (`config_version = 2`).
///
/// - Normalizes `[ui.plugin_panel_docks]` (migrates legacy `[ui.panel_docks]`, trims keys,
///   drops empty keys, lowercases `"Left"`/`"Right"` values).
/// - Normalizes `[terminal].option_as_alt` (converts legacy booleans `true -> "both"`,
///   `false -> "none"`, and case-insensitive strings like `"Left"`/`"All"`/`"Off"`).
/// - Normalizes legacy plugin namespace locations (`[plugins."pawsh.*"]` direct subtables moved
///   into `[plugins.settings."pawsh.*"]`, and legacy plugin ID aliases `"pawsh.theme"` ->
///   `"pawsh.themes"`, `"pawsh.acrylic"` -> `"pawsh.window_effects"`, `"pawsh.statusbar"` ->
///   `"pawsh.status_bar"` without clobbering canonical entries).
fn migrate_v1_to_v2(root: &mut toml::Table) -> MigrationStepResult {
    let mut result = MigrationStepResult::default();

    // 1. Normalize `[ui.plugin_panel_docks]` and migrate legacy `[ui.panel_docks]`.
    if let Some(ui) = root.get_mut("ui").and_then(toml::Value::as_table_mut) {
        if rename_key_without_clobber(ui, "panel_docks", "plugin_panel_docks") {
            result.changed = true;
            result
                .notes
                .push("migrated ui.panel_docks -> ui.plugin_panel_docks".to_string());
        }
        if let Some(docks) = ui
            .get_mut("plugin_panel_docks")
            .and_then(toml::Value::as_table_mut)
            && normalize_plugin_panel_docks_table(docks)
        {
            result.changed = true;
            result
                .notes
                .push("normalized ui.plugin_panel_docks keys and values".to_string());
        }
    }

    // 2. Normalize `[terminal].option_as_alt` (legacy bool or non-canonical casing).
    if let Some(term) = root.get_mut("terminal").and_then(toml::Value::as_table_mut)
        && let Some(val) = term.get_mut("option_as_alt")
    {
        let normalized = match val {
            toml::Value::Boolean(true) => Some("both"),
            toml::Value::Boolean(false) => Some("none"),
            toml::Value::String(raw) => match raw.trim().to_ascii_lowercase().as_str() {
                "none" | "off" | "false" if raw != "none" => Some("none"),
                "left" if raw != "left" => Some("left"),
                "right" if raw != "right" => Some("right"),
                "both" | "all" | "true" if raw != "both" => Some("both"),
                _ => None,
            },
            _ => None,
        };
        if let Some(canon) = normalized {
            *val = toml::Value::String(canon.to_string());
            result.changed = true;
            result
                .notes
                .push(format!("normalized terminal.option_as_alt to \"{canon}\""));
        }
    }

    // 3. Normalize legacy plugin tables & plugin ID aliases under `[plugins]`.
    if let Some(plugins) = root.get_mut("plugins").and_then(toml::Value::as_table_mut) {
        let direct_plugin_keys: Vec<String> = plugins
            .iter()
            .filter(|(k, v)| k.as_str() != "enabled" && k.as_str() != "settings" && v.is_table())
            .map(|(k, _)| k.clone())
            .collect();

        if !direct_plugin_keys.is_empty() {
            let mut moved = Vec::new();
            for key in direct_plugin_keys {
                if let Some(val) = plugins.remove(&key) {
                    moved.push((key, val));
                }
            }
            let settings = ensure_subtable(plugins, "settings");
            for (plugin_id, val) in moved {
                let canonical_id = canonicalize_legacy_plugin_id(&plugin_id);
                if !settings.contains_key(canonical_id) {
                    settings.insert(canonical_id.to_string(), val);
                    result.changed = true;
                    result.notes.push(format!(
                        "moved [plugins.\"{plugin_id}\"] into [plugins.settings.\"{canonical_id}\"]"
                    ));
                }
            }
        }

        if let Some(enabled) = plugins
            .get_mut("enabled")
            .and_then(toml::Value::as_table_mut)
            && canonicalize_plugin_id_aliases(enabled)
        {
            result.changed = true;
            result
                .notes
                .push("normalized legacy plugin ID aliases in [plugins.enabled]".to_string());
        }

        if let Some(settings) = plugins
            .get_mut("settings")
            .and_then(toml::Value::as_table_mut)
            && canonicalize_plugin_id_aliases(settings)
        {
            result.changed = true;
            result
                .notes
                .push("normalized legacy plugin ID aliases in [plugins.settings]".to_string());
        }
    }

    result
}

fn rename_key_without_clobber(
    table: &mut toml::Table,
    legacy_key: &str,
    canonical_key: &str,
) -> bool {
    let Some(val) = table.remove(legacy_key) else {
        return false;
    };
    if !table.contains_key(canonical_key) {
        table.insert(canonical_key.to_string(), val);
    }
    true
}

fn ensure_subtable<'a>(parent: &'a mut toml::Table, key: &str) -> &'a mut toml::Table {
    let entry = parent
        .entry(key.to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if !entry.is_table() {
        *entry = toml::Value::Table(toml::Table::new());
    }
    match entry {
        toml::Value::Table(tbl) => tbl,
        _ => unreachable!("entry was just normalized to toml::Value::Table"),
    }
}

fn normalize_plugin_panel_docks_table(docks: &mut toml::Table) -> bool {
    let mut normalized = toml::Table::new();
    let mut changed = false;

    for (raw_k, raw_v) in docks.iter() {
        let trimmed_k = raw_k.trim();
        if trimmed_k.is_empty() {
            changed = true;
            continue;
        }
        let canon_k = canonicalize_legacy_plugin_id(trimmed_k);
        if canon_k != raw_k {
            changed = true;
        }
        let next_v = match raw_v {
            toml::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "left" => {
                    if s != "left" {
                        changed = true;
                    }
                    toml::Value::String("left".to_string())
                }
                "right" => {
                    if s != "right" {
                        changed = true;
                    }
                    toml::Value::String("right".to_string())
                }
                _ => raw_v.clone(),
            },
            _ => raw_v.clone(),
        };
        if normalized.contains_key(canon_k) {
            changed = true;
        } else {
            normalized.insert(canon_k.to_string(), next_v);
        }
    }

    if changed {
        *docks = normalized;
    }
    changed
}

fn canonicalize_legacy_plugin_id(id: &str) -> &str {
    match id {
        "pawsh.theme" => "pawsh.themes",
        "pawsh.acrylic" => "pawsh.window_effects",
        "pawsh.statusbar" => "pawsh.status_bar",
        other => other,
    }
}

fn canonicalize_plugin_id_aliases(table: &mut toml::Table) -> bool {
    let aliases = [
        ("pawsh.theme", "pawsh.themes"),
        ("pawsh.acrylic", "pawsh.window_effects"),
        ("pawsh.statusbar", "pawsh.status_bar"),
    ];
    let mut changed = false;
    for (legacy, canonical) in aliases {
        if rename_key_without_clobber(table, legacy, canonical) {
            changed = true;
        }
    }
    changed
}

/// Returns all `config.toml.pre-migration-*` backup files inside `config_dir`, sorted oldest-first.
pub fn list_pre_migration_backups(config_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(config_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };

    let mut backups: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if !file_name.starts_with(PRE_MIGRATION_BACKUP_PREFIX) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            backups.push((file_name, entry.path()));
        }
    }

    backups.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(backups.into_iter().map(|(_, path)| path).collect())
}

/// Prunes the oldest `config.toml.pre-migration-*` backups so at most `max_keep` remain.
pub fn prune_pre_migration_backups(config_dir: &Path, max_keep: usize) -> io::Result<usize> {
    let backups = list_pre_migration_backups(config_dir)?;
    if backups.len() <= max_keep {
        return Ok(0);
    }

    let remove_count = backups.len() - max_keep;
    let mut removed = 0usize;
    for stale in backups.into_iter().take(remove_count) {
        match fs::remove_file(&stale) {
            Ok(()) => {
                removed += 1;
                tracing::debug!(
                    path = %stale.display(),
                    "pruned old pre-migration config.toml backup"
                );
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(
                    path = %stale.display(),
                    %err,
                    "failed to prune old pre-migration config.toml backup"
                );
            }
        }
    }
    Ok(removed)
}

/// Atomically saves raw `config.toml` bytes to
/// `config.toml.pre-migration-v<from>-to-v<to>-<UTC>` before persisting a migrated config.
pub fn backup_pre_migration_bytes(
    config_dir: &Path,
    raw_bytes: &[u8],
    from_version: u32,
    to_version: u32,
    now: SystemTime,
) -> io::Result<PathBuf> {
    let ts = pawsh_core::time::format_utc_timestamp_compact(now);
    let base_name = format!("{PRE_MIGRATION_BACKUP_PREFIX}v{from_version}-to-v{to_version}-{ts}");
    let backup_path = next_available_path(config_dir, &base_name);
    pawsh_core::fs::atomic_write(&backup_path, raw_bytes)?;

    if let Err(err) = prune_pre_migration_backups(config_dir, MAX_PRE_MIGRATION_BACKUPS) {
        tracing::warn!(
            dir = %config_dir.display(),
            %err,
            "failed to prune pre-migration config backups"
        );
    }

    tracing::info!(
        backup = %backup_path.display(),
        from_version,
        to_version,
        bytes = raw_bytes.len(),
        "saved atomic pre-migration backup of config.toml"
    );
    Ok(backup_path)
}

fn next_available_path(config_dir: &Path, base_name: &str) -> PathBuf {
    let candidate = config_dir.join(base_name);
    if !candidate.exists() {
        return candidate;
    }
    for seq in 1u32..=9_999 {
        let next = config_dir.join(format!("{base_name}-{seq:04}"));
        if !next.exists() {
            return next;
        }
    }
    let ms = pawsh_core::time::unix_epoch_ms();
    config_dir.join(format!("{base_name}-{ms}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_config::AppConfig;
    use crate::store::ConfigStore;
    use crate::terminal::{AudioBellMode, CursorStyle, OptionAsAlt};
    use crate::ui::{SidePanelDock, UiDensity};
    use pawsh_core::Locale;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::TempDir;

    #[test]
    fn migration_v0_to_v1_to_v2_upgrades_legacy_keys_and_aliases_cleanly() {
        let raw = r#"
active_theme = "tokyo-night"
sidebar_open = false

[acrylic]
backdrop_mode = "acrylic"
show_status_bar = false

[terminal]
font_size = 15.0
cursor_shape = "beam"
bell_audio = "system"
option_as_alt = true

[ui]
language = "zh-CN"
density = "compact"

[ui.panel_docks]
" pawsh.theme " = "Right"
"   " = "left"

[logging]
directory = "/var/log/pawsh"

[plugins."pawsh.statusbar"]
show_clock = true
"#;
        let mut table: toml::Table = toml::from_str(raw).expect("parse v0 toml");
        let outcome = migrate_config_table(&mut table);
        assert!(matches!(
            outcome,
            MigrationOutcome::Migrated {
                from_version: 0,
                to_version: 2,
                ref steps_applied,
                ..
            } if steps_applied == &vec!["v0_to_v1_normalize_legacy_1x", "v1_to_v2_upgrade_2_0"]
        ));

        let cfg: AppConfig = toml::Value::Table(table)
            .try_into()
            .expect("deserialize migrated v2 AppConfig");
        assert_eq!(cfg.config_version, CURRENT_CONFIG_VERSION);
        assert_eq!(cfg.terminal.cursor_style, CursorStyle::Beam);
        assert_eq!(cfg.terminal.audio_bell, AudioBellMode::System);
        assert_eq!(cfg.terminal.option_as_alt, OptionAsAlt::Both);
        assert_eq!(cfg.ui.locale, Some(Locale::ZhCn));
        assert_eq!(cfg.ui.ui_density, UiDensity::Compact);
        assert_eq!(
            cfg.ui.plugin_panel_docks.get("pawsh.themes"),
            Some(&SidePanelDock::Right)
        );
        assert_eq!(cfg.ui.plugin_panel_docks.len(), 1);
        assert_eq!(
            cfg.logging.log_dir.as_deref(),
            Some(Path::new("/var/log/pawsh"))
        );
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("active_theme"))
                .and_then(toml::Value::as_str),
            Some("tokyo-night")
        );
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.status_bar")
                .and_then(|v| v.get("visible"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );
    }

    #[test]
    fn migration_v1_to_v2_normalizes_plugin_docks_option_as_alt_and_legacy_plugin_keys() {
        let raw = r#"
config_version = 1

[terminal]
option_as_alt = "Left"

[ui.plugin_panel_docks]
"pawsh.ssh" = "RIGHT"
"pawsh.acrylic" = "Left"

[plugins.enabled]
"pawsh.theme" = true

[plugins."pawsh.custom"]
flag = 42
"#;
        let mut table: toml::Table = toml::from_str(raw).expect("parse v1 toml");
        let outcome = migrate_config_table(&mut table);
        assert!(matches!(
            outcome,
            MigrationOutcome::Migrated {
                from_version: 1,
                to_version: 2,
                ref steps_applied,
                ..
            } if steps_applied == &vec!["v1_to_v2_upgrade_2_0"]
        ));

        let cfg: AppConfig = toml::Value::Table(table)
            .try_into()
            .expect("deserialize migrated v2 config");
        assert_eq!(cfg.config_version, 2);
        assert_eq!(cfg.terminal.option_as_alt, OptionAsAlt::Left);
        assert_eq!(
            cfg.ui.plugin_panel_docks.get("pawsh.ssh"),
            Some(&SidePanelDock::Right)
        );
        assert_eq!(
            cfg.ui.plugin_panel_docks.get("pawsh.window_effects"),
            Some(&SidePanelDock::Left)
        );
        assert!(cfg.plugins.is_enabled("pawsh.themes", false));
        assert_eq!(
            cfg.plugins
                .raw_settings("pawsh.custom")
                .and_then(|v| v.get("flag"))
                .and_then(toml::Value::as_integer),
            Some(42)
        );
    }

    #[test]
    fn migration_at_current_v2_is_strictly_idempotent_noop() {
        let raw = r#"
config_version = 2

[terminal]
font_size = 14.5
option_as_alt = "left"
"#;
        let mut table: toml::Table = toml::from_str(raw).expect("parse v2 toml");
        let snapshot = table.clone();
        let outcome = migrate_config_table(&mut table);
        assert_eq!(
            outcome,
            MigrationOutcome::UpToDate {
                version: CURRENT_CONFIG_VERSION
            }
        );
        assert_eq!(table, snapshot);
    }

    #[test]
    fn future_config_version_loads_best_effort_without_clobbering_or_downgrading() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        let future_toml = r"
config_version = 99

[terminal]
font_size = 16.0
future_quantum_renderer = true
";
        fs::write(store.config_path(), future_toml).expect("write future config");

        let (cfg, report) = store
            .load_config_with_report()
            .expect("future config must load best-effort");
        assert_eq!(cfg.config_version, 99);
        assert!((cfg.terminal.font_size - 16.0).abs() < f32::EPSILON);
        assert_eq!(report.future_config_version, Some(99));
        assert!(!report.was_migrated());
        assert!(report.pre_migration_backup.is_none());

        // File on disk MUST NOT be downgraded or overwritten!
        let on_disk = fs::read_to_string(store.config_path()).expect("read config");
        assert_eq!(on_disk, future_toml);
        assert_eq!(
            list_pre_migration_backups(dir.path()).expect("list backups"),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn load_config_creates_atomic_pre_migration_backup_and_writes_schema_header() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        let v1_raw = "config_version = 1\n\n[terminal]\nfont_size = 15.5\noption_as_alt = false\n";
        fs::write(store.config_path(), v1_raw).expect("write v1 config");

        let (cfg, report) = store.load_config_with_report().expect("migrate v1 -> v2");
        assert_eq!(cfg.config_version, CURRENT_CONFIG_VERSION);
        assert_eq!(report.migrated_from_version, Some(1));
        assert_eq!(report.migrated_to_version, Some(2));
        let backup = report
            .pre_migration_backup
            .as_ref()
            .expect("pre-migration backup created");
        assert!(backup.exists());
        assert!(
            backup
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("config.toml.pre-migration-v1-to-v2-"))
        );
        assert_eq!(fs::read_to_string(backup).expect("read backup"), v1_raw);

        let migrated_on_disk = fs::read_to_string(store.config_path()).expect("read migrated");
        assert!(migrated_on_disk.starts_with(crate::schema::CONFIG_SCHEMA_DIRECTIVE));
        assert!(migrated_on_disk.contains("config_version = 2"));

        // Second load is an idempotent no-op and does NOT create another backup.
        let (_, second_report) = store.load_config_with_report().expect("reload v2");
        assert!(!second_report.was_migrated());
        assert!(second_report.pre_migration_backup.is_none());
        assert_eq!(
            list_pre_migration_backups(dir.path())
                .expect("list backups")
                .len(),
            1
        );
    }

    #[test]
    fn failed_migration_deserialization_enters_recovery_without_overwriting_disk() {
        let dir = TempDir::new().expect("tempdir");
        let store = ConfigStore::at_dir(dir.path());
        // Legacy v0 config that also has a broken type error (`font_size = "oops"`).
        let broken_v0 = "active_theme = \"nord\"\n[terminal]\nfont_size = \"oops\"\n";
        fs::write(store.config_path(), broken_v0).expect("write broken v0");

        let err = store.load_config().expect_err("must fail into recovery");
        assert!(matches!(err, crate::ConfigError::TomlDeserialize(_)));
        assert!(store.is_in_recovery());

        // Original config.toml must remain completely intact on disk (never clobbered!).
        assert_eq!(
            fs::read_to_string(store.config_path()).expect("read original"),
            broken_v0
        );
        assert_eq!(
            list_pre_migration_backups(dir.path()).expect("list pre-migration backups"),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn backup_pre_migration_bytes_prunes_oldest_beyond_retention_cap() {
        let dir = TempDir::new().expect("tempdir");
        let base = UNIX_EPOCH + Duration::from_hours(490_896);
        for i in 0..7u64 {
            let path = backup_pre_migration_bytes(
                dir.path(),
                format!("attempt = {i}\n").as_bytes(),
                1,
                2,
                base + Duration::from_secs(i),
            )
            .expect("create backup");
            assert!(path.exists());
        }
        let retained = list_pre_migration_backups(dir.path()).expect("list");
        assert_eq!(retained.len(), MAX_PRE_MIGRATION_BACKUPS);
    }
}
