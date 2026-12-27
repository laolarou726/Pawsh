//! Non-failing unknown-key detection for `config.toml` backed directly by Pawsh's derived
//! JSON Schema (`P6.4`).
//!
//! Forward compatibility is strictly preserved: Pawsh NEVER uses `#[serde(deny_unknown_fields)]`,
//! so unknown or future keys never prevent `config.toml` from loading. Instead, this module
//! recursively walks the parsed [`toml::Table`] against [`crate::schema::generate_config_schema_value`]
//! (automatically staying in sync with every `AppConfig` field while allowing dynamic maps such
//! as `[plugins.settings.<id>]`, `[plugins.enabled]`, `[keybindings]`, `[ui.plugin_panel_docks]`,
//! and `[profile_appearances.<id>]` without false positives).

use crate::schema::generate_config_schema_value;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Maximum number of unknown key paths retained in [`UnknownKeysReport::keys`] so pathological
/// files never bloat logs, IPC payloads, or UI warning banners.
pub const MAX_REPORTED_UNKNOWN_KEYS: usize = 32;

const MAX_SCHEMA_REF_DEPTH: usize = 24;

/// Non-fatal unknown keys discovered while inspecting `config.toml` against Pawsh's JSON Schema.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownKeysReport {
    /// Sorted, deduplicated dot-paths (capped at [`MAX_REPORTED_UNKNOWN_KEYS`]).
    pub keys: Vec<String>,
    /// Total number of distinct unknown keys detected before applying the cap.
    pub total_count: usize,
}

impl UnknownKeysReport {
    /// Returns `true` when zero unknown keys were detected.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total_count == 0
    }

    /// Number of unknown keys stored in [`Self::keys`] (bounded by [`MAX_REPORTED_UNKNOWN_KEYS`]).
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Returns how many additional unknown keys were omitted beyond [`MAX_REPORTED_UNKNOWN_KEYS`].
    #[inline]
    #[must_use]
    pub fn truncated_count(&self) -> usize {
        self.total_count.saturating_sub(self.keys.len())
    }

    /// Formats a deterministic compact key preview listing at most `max_items` keys.
    #[must_use]
    pub fn preview_keys(&self, max_items: usize) -> (String, usize) {
        let shown = max_items.min(self.keys.len());
        let joined = self.keys[..shown].join(", ");
        let remaining = self.total_count.saturating_sub(shown);
        (joined, remaining)
    }
}

/// Structured diagnostics captured whenever [`crate::ConfigStore`] loads, migrates, or hot-reloads
/// `config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigLoadReport {
    /// Non-fatal unknown keys detected in `config.toml` (empty when clean).
    pub unknown_keys: UnknownKeysReport,
    /// Original schema version if an automatic migration ran during load.
    pub migrated_from_version: Option<u32>,
    /// Target schema version if an automatic migration ran during load.
    pub migrated_to_version: Option<u32>,
    /// Path to the atomic pre-migration backup created before persisting a migrated config.
    pub pre_migration_backup: Option<PathBuf>,
    /// Set to `Some(file_version)` when `config.toml` was saved by a newer version of Pawsh.
    pub future_config_version: Option<u32>,
    /// Effective `config_version` loaded into memory.
    pub loaded_config_version: u32,
}

impl ConfigLoadReport {
    /// Returns `true` when any unknown keys were detected.
    #[inline]
    #[must_use]
    pub fn has_unknown_keys(&self) -> bool {
        !self.unknown_keys.is_empty()
    }

    /// Returns `true` when the file declared a newer `config_version` than supported.
    #[inline]
    #[must_use]
    pub const fn is_future_version(&self) -> bool {
        self.future_config_version.is_some()
    }

    /// Returns `true` when an automatic versioned migration upgraded this config.
    #[inline]
    #[must_use]
    pub const fn was_migrated(&self) -> bool {
        self.migrated_from_version.is_some() && self.migrated_to_version.is_some()
    }

    /// Returns `true` when the workbench should surface a non-fatal configuration warning banner.
    #[inline]
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.has_unknown_keys() || self.is_future_version()
    }

    /// Returns a deterministic fingerprint for dismiss-tracking in the UI warning banner so
    /// dismissing one set of warnings stays dismissed until the actual unknown keys or future
    /// version change on reload.
    #[must_use]
    pub fn warning_signature(&self) -> Option<String> {
        if !self.has_warnings() {
            return None;
        }
        let mut sig = String::new();
        if let Some(fv) = self.future_config_version {
            let _ = write!(sig, "future:{fv};");
        }
        let _ = write!(sig, "total:{};", self.unknown_keys.total_count);
        for key in &self.unknown_keys.keys {
            sig.push_str(key);
            sig.push('|');
        }
        Some(sig)
    }
}

fn cached_root_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(generate_config_schema_value)
}

/// Walks a parsed `config.toml` [`toml::Table`] against Pawsh's derived JSON Schema and returns
/// all unknown key dot-paths (capped at [`MAX_REPORTED_UNKNOWN_KEYS`]).
#[must_use]
pub fn detect_unknown_keys(table: &toml::Table) -> UnknownKeysReport {
    let root_schema = cached_root_schema();
    let mut found = BTreeSet::new();
    walk_table(table, root_schema, root_schema, "", 0, &mut found);

    let total_count = found.len();
    let keys = found.into_iter().take(MAX_REPORTED_UNKNOWN_KEYS).collect();
    UnknownKeysReport { keys, total_count }
}

/// Parses `raw` as a TOML table and detects all unknown keys against Pawsh's derived JSON Schema.
pub fn detect_unknown_keys_in_toml_str(raw: &str) -> Result<UnknownKeysReport, toml::de::Error> {
    let table: toml::Table = toml::from_str(raw)?;
    Ok(detect_unknown_keys(&table))
}

fn resolve_schema<'a>(schema: &'a Value, root: &'a Value, depth: usize) -> &'a Value {
    if depth >= MAX_SCHEMA_REF_DEPTH {
        return schema;
    }
    if let Some(ref_str) = schema.get("$ref").and_then(Value::as_str)
        && let Some(pointer) = ref_str.strip_prefix('#')
        && let Some(target) = root.pointer(pointer)
    {
        return resolve_schema(target, root, depth + 1);
    }
    schema
}

fn walk_value(
    value: &toml::Value,
    schema: &Value,
    root: &Value,
    prefix: &str,
    depth: usize,
    out: &mut BTreeSet<String>,
) {
    if depth >= MAX_SCHEMA_REF_DEPTH {
        return;
    }
    let resolved = resolve_schema(schema, root, depth);
    match value {
        toml::Value::Table(tbl) => walk_table(tbl, resolved, root, prefix, depth + 1, out),
        toml::Value::Array(items) => {
            if let Some(item_schema) = resolved.get("items") {
                for (idx, item) in items.iter().enumerate() {
                    let item_path = format!("{prefix}[{idx}]");
                    walk_value(item, item_schema, root, &item_path, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

fn walk_table(
    table: &toml::Table,
    schema: &Value,
    root: &Value,
    prefix: &str,
    depth: usize,
    out: &mut BTreeSet<String>,
) {
    if depth >= MAX_SCHEMA_REF_DEPTH {
        return;
    }
    let resolved = resolve_schema(schema, root, depth);
    let Some(obj) = resolved.as_object() else {
        // Boolean schema `true` allows any keys; `false` shouldn't occur on valid root/maps.
        return;
    };

    // Handle `anyOf` / `oneOf` union schemas (e.g. `Option<Struct>`, externally tagged enums like `AudioBellMode`).
    for union_key in ["oneOf", "anyOf"] {
        if let Some(Value::Array(branches)) = obj.get(union_key) {
            let object_branches: Vec<&Value> = branches
                .iter()
                .map(|b| resolve_schema(b, root, depth + 1))
                .filter(|b| schema_accepts_object(b))
                .collect();
            if object_branches.is_empty() {
                return;
            }
            if object_branches.len() == 1 {
                walk_table(table, object_branches[0], root, prefix, depth + 1, out);
                return;
            }
            // Pick the object branch that yields the fewest unknown keys (matches discriminated
            // union variants cleanly without false positives).
            let mut best_unknowns: Option<BTreeSet<String>> = None;
            for branch in object_branches {
                let mut candidate = BTreeSet::new();
                walk_table(table, branch, root, prefix, depth + 1, &mut candidate);
                let is_better = best_unknowns
                    .as_ref()
                    .is_none_or(|prev| candidate.len() < prev.len());
                if is_better {
                    best_unknowns = Some(candidate);
                    if best_unknowns.as_ref().is_some_and(BTreeSet::is_empty) {
                        break;
                    }
                }
            }
            if let Some(best) = best_unknowns {
                out.extend(best);
            }
            return;
        }
    }

    // Handle `allOf` wrapper schemas emitted by schemars when adding descriptions around `$ref`.
    if let Some(Value::Array(all_of)) = obj.get("allOf")
        && !obj.contains_key("properties")
        && !obj.contains_key("additionalProperties")
    {
        for sub in all_of {
            walk_table(table, sub, root, prefix, depth + 1, out);
        }
        return;
    }

    let properties = obj.get("properties").and_then(Value::as_object);
    let additional = obj.get("additionalProperties");

    for (key, val) in table {
        let full_path = join_key_path(prefix, key);

        if let Some(prop_schema) = properties.and_then(|props| props.get(key)) {
            walk_value(val, prop_schema, root, &full_path, depth + 1, out);
            continue;
        }

        match additional {
            Some(Value::Bool(true)) => {
                // Explicitly open object (e.g. `[plugins.settings.<id>]`): allow arbitrary keys.
            }
            Some(Value::Bool(false)) => {
                out.insert(full_path);
            }
            Some(val_schema @ Value::Object(_)) => {
                // Dynamic map whose values adhere to `val_schema` (e.g. `profile_appearances`,
                // `plugins.settings`, `keybindings`, `ui.plugin_panel_docks`).
                walk_value(val, val_schema, root, &full_path, depth + 1, out);
            }
            _ => {
                // If `properties` is present without explicit `additionalProperties`, treat as
                // closed; if neither `properties` nor `additionalProperties` is declared, treat
                // as an open untyped table.
                if properties.is_some() {
                    out.insert(full_path);
                }
            }
        }
    }
}

fn schema_accepts_object(schema: &Value) -> bool {
    if schema.as_bool() == Some(true) {
        return true;
    }
    let Some(obj) = schema.as_object() else {
        return false;
    };
    if obj.contains_key("properties") || obj.contains_key("additionalProperties") {
        return true;
    }
    match obj.get("type") {
        Some(Value::String(t)) => t == "object",
        Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some("object")),
        _ => false,
    }
}

fn join_key_path(prefix: &str, segment: &str) -> String {
    let formatted = if segment
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        segment.to_string()
    } else {
        format!("\"{}\"", segment.replace('\\', "\\\\").replace('"', "\\\""))
    };
    if prefix.is_empty() {
        formatted
    } else {
        format!("{prefix}.{formatted}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_config::AppConfig;

    #[test]
    fn valid_full_default_config_reports_zero_unknown_keys() {
        let mut cfg = AppConfig::default();
        cfg.keybindings.bind("core.new_tab", "ctrl-shift-t");
        cfg.ui
            .set_plugin_panel_dock("pawsh.ssh", crate::ui::SidePanelDock::Right);
        cfg.plugins.set_enabled("pawsh.ssh", true);
        cfg.plugins.set_enabled("com.thirdparty.custom", false);
        cfg.plugins.set_raw(
            "pawsh.themes",
            toml::Value::Table(toml::Table::from_iter([(
                "active_theme".to_string(),
                toml::Value::String("tokyo-night".to_string()),
            )])),
        );
        cfg.plugins.set_raw(
            "com.thirdparty.custom",
            toml::Value::Table(toml::Table::from_iter([(
                "any_custom_plugin_key".to_string(),
                toml::Value::Boolean(true),
            )])),
        );
        cfg.profile_appearances.set(
            "zsh",
            Some(pawsh_core::AppearanceOverrides {
                theme: Some("dracula".to_string()),
                font_size: Some(15.0),
                ..pawsh_core::AppearanceOverrides::default()
            }),
        );

        let serialized = crate::schema::ensure_schema_directive(
            &toml::to_string_pretty(&cfg).expect("serialize config"),
            None,
        );
        let report =
            detect_unknown_keys_in_toml_str(&serialized).expect("inspect serialized config");
        assert!(
            report.is_empty(),
            "expected zero unknown keys on valid config, got {:?}",
            report.keys
        );
    }

    #[test]
    fn detects_top_level_and_nested_typos_without_failing_deserialization() {
        let raw = r#"
#:schema https://raw.githubusercontent.com/laolarou726/Pawsh/main/assets/schema/config.schema.json
config_version = 2
bogus_top_level = 123

[terminal]
font_size = 14.0
typo_font_size = 16.0
audio_bell = { custom = "/tmp/bell.wav" }

[terminal.paste_safety]
confirm_multiline = true
unknown_paste_flag = false

[ui]
bogus_flag = true

[ui.plugin_panel_docks]
"pawsh.ssh" = "right"
"com.example.ext" = "left"

[keybindings]
"core.new_tab" = "ctrl-t"
"custom.plugin.cmd" = ["ctrl-1", "ctrl-2"]

[profile_appearances."zsh"]
theme = "nord"
font_siz = 15.0

[plugins.enabled]
"pawsh.themes" = true
"com.example.ext" = true

[plugins.settings."pawsh.themes"]
active_theme = "nord"
plugin_specific_extra = "allowed"

[plugins.settings."com.example.ext"]
anything_goes = { nested = 42 }
"#;
        // Deserialization MUST succeed cleanly (forward compatibility — no deny_unknown_fields!).
        let parsed: AppConfig = toml::from_str(raw).expect("must load despite unknown keys");
        assert!((parsed.terminal.font_size - 14.0).abs() < f32::EPSILON);

        let report = detect_unknown_keys_in_toml_str(raw).expect("detect unknown keys");
        assert_eq!(
            report.keys,
            vec![
                "bogus_top_level".to_string(),
                "profile_appearances.zsh.font_siz".to_string(),
                "terminal.paste_safety.unknown_paste_flag".to_string(),
                "terminal.typo_font_size".to_string(),
                "ui.bogus_flag".to_string(),
            ]
        );
        assert_eq!(report.total_count, 5);
        assert_eq!(report.truncated_count(), 0);
    }

    #[test]
    fn caps_reported_unknown_keys_and_tracks_total_count() {
        let mut raw = String::from("config_version = 2\n[terminal]\n");
        for i in 0..50 {
            let _ = writeln!(raw, "unknown_key_{i:02} = true");
        }
        let report = detect_unknown_keys_in_toml_str(&raw).expect("detect capped keys");
        assert_eq!(report.len(), MAX_REPORTED_UNKNOWN_KEYS);
        assert_eq!(report.total_count, 50);
        assert_eq!(report.truncated_count(), 50 - MAX_REPORTED_UNKNOWN_KEYS);
    }
}
