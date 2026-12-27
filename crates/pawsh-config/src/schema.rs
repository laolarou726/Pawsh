//! JSON Schema Draft 2020-12 generation for Pawsh `config.toml` and Taplo / Even Better TOML
//! `#:schema` header helpers (`P6.4`).
//!
//! All schema definitions are derived directly from [`crate::AppConfig`] and its nested structs
//! via pure-Rust `schemars` 1.x so the checked-in `assets/schema/config.schema.json` and the
//! runtime unknown-key detector stay 100% synchronized with the live Rust configuration types.

use crate::app_config::AppConfig;
use schemars::generate::SchemaSettings;
use schemars::transform::{Transform, transform_subschemas};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Canonical raw GitHub URL referenced by `#:schema` hints at the top of `config.toml`.
pub const CONFIG_SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/laolarou726/Pawsh/main/assets/schema/config.schema.json";

/// Prefix identifying a Taplo / Even Better TOML schema directive comment line.
pub const CONFIG_SCHEMA_DIRECTIVE_PREFIX: &str = "#:schema ";

/// Canonical schema directive line written at the top of generated/saved `config.toml` files.
pub const CONFIG_SCHEMA_DIRECTIVE: &str = "#:schema https://raw.githubusercontent.com/laolarou726/Pawsh/main/assets/schema/config.schema.json";

/// Extracts an existing single-line `#:schema ...` directive from the leading lines of a TOML
/// document (ignoring leading UTF-8 BOM or blank lines), if present and safe.
#[must_use]
pub fn extract_schema_directive(toml_text: &str) -> Option<&str> {
    let trimmed = toml_text.trim_start_matches('\u{feff}');
    for line in trimmed.lines() {
        let line_trimmed = line.trim();
        if line_trimmed.is_empty() {
            continue;
        }
        if line_trimmed.starts_with(CONFIG_SCHEMA_DIRECTIVE_PREFIX)
            && !line_trimmed.chars().any(char::is_control)
        {
            return Some(line_trimmed);
        }
        return None;
    }
    None
}

/// Ensures `toml_text` begins with a `#:schema ...` hint line (preserving `preserved_directive`
/// when provided by an existing user file, otherwise using [`CONFIG_SCHEMA_DIRECTIVE`]).
///
/// Idempotent: if `toml_text` already starts with a `#:schema ` directive, returns it cleanly
/// without duplicating the header.
#[must_use]
pub fn ensure_schema_directive(toml_text: &str, preserved_directive: Option<&str>) -> String {
    if extract_schema_directive(toml_text).is_some() {
        return toml_text.to_string();
    }
    let directive = preserved_directive
        .map(str::trim)
        .filter(|d| {
            d.starts_with(CONFIG_SCHEMA_DIRECTIVE_PREFIX) && !d.chars().any(char::is_control)
        })
        .unwrap_or(CONFIG_SCHEMA_DIRECTIVE);
    let body = toml_text
        .trim_start_matches('\u{feff}')
        .trim_start_matches('\n');
    if body.is_empty() {
        format!("{directive}\n")
    } else {
        format!("{directive}\n\n{body}")
    }
}

/// JSON Schema proxy matching [`pawsh_core::Locale`] serde representation (`"en"`, `"zh-CN"`,
/// or any valid BCP-47 language tag such as `"ja"`, `"de"`, `"fr"`, `"zh-TW"`).
#[doc(hidden)]
pub struct LocaleSchema;

impl JsonSchema for LocaleSchema {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Locale")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed(concat!(module_path!(), "::Locale"))
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "UI locale BCP-47 language tag (built-in: \"en\", \"zh-CN\", or any installed BCP-47 locale folder such as \"ja\", \"de\", \"fr\", \"zh-TW\").",
            "anyOf": [
                {
                    "const": "en",
                    "description": "English UI locale.",
                    "type": "string"
                },
                {
                    "const": "zh-CN",
                    "description": "Simplified Chinese UI locale.",
                    "type": "string"
                },
                {
                    "description": "Any valid BCP-47 language tag (e.g. \"ja\", \"fr\", \"zh-TW\").",
                    "pattern": "^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$",
                    "type": "string"
                }
            ]
        })
    }
}

/// JSON Schema proxy matching [`pawsh_core::LogLevel`] serde representation.
#[doc(hidden)]
#[derive(JsonSchema, Serialize, Deserialize)]
#[schemars(rename = "LogLevel")]
#[serde(rename_all = "snake_case")]
pub enum LogLevelSchema {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// JSON Schema proxy matching [`pawsh_core::CursorShape`] serde representation.
#[doc(hidden)]
#[derive(JsonSchema, Serialize, Deserialize)]
#[schemars(rename = "CursorShape")]
#[serde(rename_all = "snake_case")]
pub enum CursorShapeSchema {
    Block,
    Beam,
    Underline,
    HollowBlock,
    Hidden,
}

/// JSON Schema proxy matching [`pawsh_core::CursorBlinkStyle`] serde representation.
#[doc(hidden)]
#[derive(JsonSchema, Serialize, Deserialize)]
#[schemars(rename = "CursorBlinkStyle")]
#[serde(rename_all = "snake_case")]
pub enum CursorBlinkStyleSchema {
    Solid,
    StepBlink,
    SmoothFade,
    Pulse,
}

/// JSON Schema proxy matching [`pawsh_core::AmbiguousWidth`] serde representation.
#[doc(hidden)]
#[derive(JsonSchema, Serialize, Deserialize)]
#[schemars(rename = "AmbiguousWidth")]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousWidthSchema {
    Narrow,
    Wide,
}

/// JSON Schema proxy matching [`pawsh_core::BackgroundImageFit`] serde representation.
#[doc(hidden)]
#[derive(JsonSchema, Serialize, Deserialize)]
#[schemars(rename = "BackgroundImageFit")]
#[serde(rename_all = "snake_case")]
pub enum BackgroundImageFitSchema {
    Cover,
    Contain,
    Fill,
    Tile,
    Center,
}

/// JSON Schema proxy matching [`pawsh_core::AppearanceOverrides`] fields.
#[doc(hidden)]
#[derive(Default, Serialize, JsonSchema)]
#[schemars(rename = "AppearanceOverrides", default)]
pub struct AppearanceOverridesSchema {
    /// Optional theme ID or display name override (e.g. `"tokyo-night"`, `"dracula"`).
    pub theme: Option<String>,
    /// Optional primary terminal font family override (prepended ahead of global fallbacks).
    pub font_family: Option<String>,
    /// Optional terminal font size override in points (`9.0..=32.0`).
    pub font_size: Option<f32>,
    /// Optional terminal line height multiplier override (`1.00..=1.80`).
    pub line_height: Option<f32>,
    /// Optional cursor shape override (`block`, `beam`, `underline`, `hollow_block`, `hidden`).
    pub cursor_shape: Option<CursorShapeSchema>,
    /// Optional cursor blink toggle override.
    pub cursor_blink: Option<bool>,
    /// Optional terminal canvas opacity override (`0.0..=1.0`, forced to `1.0` under High Contrast).
    pub opacity: Option<f32>,
    /// Optional pane background image file path (supports leading `~` expansion).
    pub background_image: Option<String>,
    /// Optional pane background image opacity (`0.0..=1.0`; defaults to `0.35` when image is set).
    pub background_image_opacity: Option<f32>,
    /// Optional pane background image scaling mode (`cover`, `contain`, `fill`, `tile`, `center`).
    pub background_image_fit: Option<BackgroundImageFitSchema>,
}

/// Built-in plugin namespaces documented in the JSON Schema for editor completion.
const KNOWN_PLUGIN_SETTINGS_NAMESPACES: &[(&str, &str)] = &[
    (
        "pawsh.ai",
        "AI assistant provider, model, privacy redaction, and context settings.",
    ),
    (
        "pawsh.broadcast",
        "Multi-pane input broadcast mode and target pane settings.",
    ),
    (
        "pawsh.cloud_sync",
        "Encrypted cloud settings sync backend, interval, and conflict policy.",
    ),
    (
        "pawsh.command_blocks",
        "OSC 133 command block visual cards, actions, and duration thresholds.",
    ),
    (
        "pawsh.command_palette",
        "Fuzzy command palette behavior and recent command weighting.",
    ),
    (
        "pawsh.containers",
        "Docker / Podman / Kubernetes container attach settings.",
    ),
    (
        "pawsh.env_isolation",
        "Visual environment isolation rules (PROD / STAGING / DEV borders and guards).",
    ),
    (
        "pawsh.highlighter",
        "Regex terminal output highlighting rules and severity styles.",
    ),
    ("pawsh.history", "Command history drawer panel preferences."),
    (
        "pawsh.intellisense",
        "Inline shell autocomplete popup and trigger settings.",
    ),
    (
        "pawsh.minimap",
        "Terminal scrollback overview minimap width and rendering options.",
    ),
    (
        "pawsh.mosh",
        "Mosh roaming SSH transport binary path and UDP port settings.",
    ),
    (
        "pawsh.motion",
        "UI motion, reduced-motion, and transition duration preferences.",
    ),
    (
        "pawsh.mux",
        "Multiplexer (`tmux` / `zellij`) integration settings.",
    ),
    (
        "pawsh.notifications",
        "Desktop notification bell/OSC 9/777 thresholds and focus rules.",
    ),
    (
        "pawsh.quick_launch",
        "Quick launch bar pinned commands and favorite profiles.",
    ),
    (
        "pawsh.rdp",
        "Remote Desktop (RDP) session quality, scaling, and clipboard settings.",
    ),
    (
        "pawsh.recorder",
        "Asciicast v2 terminal session recording and secret redaction settings.",
    ),
    (
        "pawsh.runbooks",
        "Interactive Markdown runbook library and execution policy.",
    ),
    (
        "pawsh.scp",
        "SCP file transfer defaults and concurrency limits.",
    ),
    (
        "pawsh.search",
        "Terminal scrollback search case-sensitivity, regex, and wrap behavior.",
    ),
    (
        "pawsh.serial",
        "Serial port baud rate, parity, and flow control defaults.",
    ),
    (
        "pawsh.sftp",
        "SFTP browser panel layout, hidden-file visibility, and transfer queue settings.",
    ),
    (
        "pawsh.shortcuts_hud",
        "On-screen keyboard shortcut cheat-sheet overlay settings.",
    ),
    (
        "pawsh.snippets",
        "Reusable command snippet templates and variable prompts.",
    ),
    (
        "pawsh.split_panes",
        "Split-pane dividers, inactive pane dimming, and navigation settings.",
    ),
    (
        "pawsh.ssh",
        "SSH host inventory, jump hosts, keepalive, and sidebar state.",
    ),
    (
        "pawsh.ssh_tunnels",
        "SSH local/remote/SOCKS5 port forwarding tunnel definitions.",
    ),
    (
        "pawsh.status_bar",
        "Bottom status bar visibility and widget layout.",
    ),
    (
        "pawsh.tabs",
        "Tab bar groups, coloring, pinning, and overflow behavior.",
    ),
    (
        "pawsh.telemetry",
        "Remote host CPU, memory, disk, and network telemetry polling interval.",
    ),
    (
        "pawsh.telnet",
        "Telnet legacy transport connection defaults.",
    ),
    (
        "pawsh.themes",
        "Active theme ID, light/dark sync mode, and custom theme preferences.",
    ),
    (
        "pawsh.triggers",
        "Automated regex output triggers and action bindings.",
    ),
    (
        "pawsh.vnc",
        "VNC remote desktop session encoding and scaling preferences.",
    ),
    (
        "pawsh.window_effects",
        "Window opacity, acrylic/mica backdrop blur, and surface material settings.",
    ),
];

/// JSON Schema wrapper for `[plugins.settings]` providing autocomplete metadata for all built-in
/// `pawsh.*` plugins while permitting arbitrary plugin IDs and plugin-owned settings keys.
#[doc(hidden)]
pub struct PluginSettingsMapSchema;

impl JsonSchema for PluginSettingsMapSchema {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("PluginSettingsMap")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed(concat!(module_path!(), "::PluginSettingsMap"))
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        let mut props = Map::new();
        for &(plugin_id, desc) in KNOWN_PLUGIN_SETTINGS_NAMESPACES {
            let mut ns = Map::new();
            ns.insert("type".to_string(), Value::String("object".to_string()));
            ns.insert("description".to_string(), Value::String(desc.to_string()));
            ns.insert("additionalProperties".to_string(), Value::Bool(true));
            props.insert(plugin_id.to_string(), Value::Object(ns));
        }

        let mut root = Map::new();
        root.insert("type".to_string(), Value::String("object".to_string()));
        root.insert(
            "description".to_string(),
            Value::String(
                "Per-plugin namespaced configuration tables keyed by plugin ID (e.g. \"pawsh.themes\", \"pawsh.ssh\", or third-party plugin IDs). Each plugin validates its own keys."
                    .to_string(),
            ),
        );
        root.insert("properties".to_string(), Value::Object(props));
        root.insert(
            "additionalProperties".to_string(),
            json_schema!({
                "type": "object",
                "description": "Arbitrary third-party or external plugin configuration table.",
                "additionalProperties": true
            })
            .to_value(),
        );
        Schema::from(root)
    }
}

/// Transform that marks closed struct object schemas (`"properties"` present and no explicit
/// `"additionalProperties"`) with `"additionalProperties": false` in the emitted JSON Schema,
/// WITHOUT adding `#[serde(deny_unknown_fields)]` to Rust types (so forward-compatible loading
/// is preserved while editors and Pawsh's unknown-key walker detect typos cleanly).
#[derive(Clone, Debug)]
struct CloseFixedObjectSchemasTransform;

impl Transform for CloseFixedObjectSchemasTransform {
    fn transform(&mut self, schema: &mut Schema) {
        if let Some(obj) = schema.as_object_mut() {
            let has_properties = obj.get("properties").is_some_and(Value::is_object);
            let has_additional = obj.contains_key("additionalProperties");
            if has_properties && !has_additional {
                obj.insert("additionalProperties".to_string(), Value::Bool(false));
            }
            // All Pawsh config tables support partial user config.toml overrides (every field
            // defaults gracefully via serde/Deserialize). Remove `required` on closed struct
            // objects that are not tagged enum variant wrappers so Taplo / editors allow partial
            // tables like `[terminal]\nfont_size = 14.0`.
            if has_properties
                && !has_additional
                && let Some(Value::Array(req)) = obj.get("required")
                && req.len() > 1
            {
                obj.remove("required");
            }
            // Strip OS-dependent font defaults and normalize f32 rounding noise (e.g. 1.28f32)
            // so `assets/schema/config.schema.json` is 100% deterministic across macOS, Linux,
            // and Windows.
            if let Some(Value::Object(default_obj)) = obj.get_mut("default") {
                default_obj.remove("font_family");
                default_obj.remove("font_fallbacks");
                if let Some(lh) = default_obj.get_mut("line_height")
                    && let Some(v) = lh.as_f64()
                {
                    let rounded = (v * 100.0).round() / 100.0;
                    if let Some(num) = serde_json::Number::from_f64(rounded) {
                        *lh = Value::Number(num);
                    }
                }
            }
            if let Some(Value::Object(props)) = obj.get_mut("properties") {
                for os_key in ["font_family", "font_fallbacks"] {
                    if let Some(Value::Object(prop_obj)) = props.get_mut(os_key) {
                        prop_obj.remove("default");
                    }
                }
                if let Some(Value::Object(lh_obj)) = props.get_mut("line_height")
                    && let Some(v) = lh_obj.get("default").and_then(Value::as_f64)
                {
                    let rounded = (v * 100.0).round() / 100.0;
                    if let Some(num) = serde_json::Number::from_f64(rounded) {
                        lh_obj.insert("default".to_string(), Value::Number(num));
                    }
                }
            }
        }
        transform_subschemas(self, schema);
    }
}

/// Generates the complete JSON Schema (Draft 2020-12) for [`AppConfig`] (`config.toml`).
#[must_use]
pub fn generate_config_schema() -> Schema {
    let settings = SchemaSettings::draft2020_12().with_transform(CloseFixedObjectSchemasTransform);
    let mut schema = settings
        .into_generator()
        .into_root_schema_for::<AppConfig>();
    if let Some(obj) = schema.as_object_mut() {
        obj.insert(
            "$id".to_string(),
            Value::String(CONFIG_SCHEMA_URL.to_string()),
        );
    }
    schema
}

/// Recursively sorts every JSON object's keys in lexicographical (`BTreeMap`) order so schema
/// serialization is 100% byte-identical whether or not Cargo workspace feature unification
/// enables `serde_json/preserve_order` (`IndexMap`).
fn canonicalize_json_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_json_value(v));
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(canonicalize_json_value).collect())
        }
        primitive => primitive,
    }
}

/// Generates the JSON Schema as a deterministically key-ordered [`serde_json::Value`] tree
/// (used by the unknown-key walker and JSON formatter).
#[must_use]
pub fn generate_config_schema_value() -> Value {
    let schema = generate_config_schema();
    let raw = serde_json::to_value(&schema).unwrap_or_else(|_| Value::Object(Map::new()));
    canonicalize_json_value(raw)
}

/// Generates the canonical pretty-printed JSON Schema string for `assets/schema/config.schema.json`.
#[must_use]
pub fn generate_config_schema_json() -> String {
    let canonical = generate_config_schema_value();
    let mut rendered =
        serde_json::to_string_pretty(&canonical).unwrap_or_else(|_| "{}".to_string());
    rendered.push('\n');
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{AppearanceOverrides, BackgroundImageFit, CursorShape};
    use std::path::Path;

    #[test]
    fn checked_in_config_schema_matches_generated_json_byte_for_byte() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let schema_path = manifest_dir.join("../../assets/schema/config.schema.json");
        let on_disk = std::fs::read_to_string(&schema_path).unwrap_or_else(|err| {
            panic!(
                "missing checked-in schema at {}: {err}. Run `cargo run -p pawsh-config --bin generate-config-schema`",
                schema_path.display()
            )
        });
        let generated = generate_config_schema_json();
        assert_eq!(
            on_disk, generated,
            "assets/schema/config.schema.json is stale! Regenerate with `cargo run -p pawsh-config --bin generate-config-schema`"
        );
    }

    #[test]
    fn generated_schema_is_valid_draft_2020_12_and_covers_all_app_config_sections() {
        let json = generate_config_schema_json();
        let val: Value = serde_json::from_str(&json).expect("valid schema JSON");
        assert_eq!(
            val.get("$schema").and_then(Value::as_str),
            Some("https://json-schema.org/draft/2020-12/schema")
        );
        assert_eq!(
            val.get("$id").and_then(Value::as_str),
            Some(CONFIG_SCHEMA_URL)
        );
        assert_eq!(
            val.get("title").and_then(Value::as_str),
            Some("Pawsh Configuration")
        );
        assert_eq!(
            val.get("additionalProperties").and_then(Value::as_bool),
            Some(false)
        );
        // Root must allow partial configs (no mandatory fields).
        assert!(val.get("required").is_none());

        let props = val
            .get("properties")
            .and_then(Value::as_object)
            .expect("root properties");
        for section in [
            "config_version",
            "terminal",
            "ui",
            "window",
            "workspace",
            "history",
            "logging",
            "update",
            "keybindings",
            "profile_appearances",
            "plugins",
        ] {
            assert!(
                props.contains_key(section),
                "missing top-level schema property `{section}`"
            );
        }

        // TerminalSettings must allow partial tables (no `required` list) and close unknown fields.
        let defs = val
            .get("$defs")
            .and_then(Value::as_object)
            .expect("$defs present");
        let term_def = defs
            .get("TerminalSettings")
            .and_then(Value::as_object)
            .expect("TerminalSettings def");
        assert!(term_def.get("required").is_none());
        assert_eq!(
            term_def
                .get("additionalProperties")
                .and_then(Value::as_bool),
            Some(false)
        );

        // PluginSettingsMap must remain open for both built-in and third-party plugins.
        let plugin_map_def = defs
            .get("PluginSettingsMap")
            .and_then(Value::as_object)
            .expect("PluginSettingsMap def");
        assert!(
            plugin_map_def
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|p| p.contains_key("pawsh.themes") && p.contains_key("pawsh.ssh"))
        );
        assert!(
            plugin_map_def
                .get("additionalProperties")
                .is_some_and(Value::is_object)
        );
    }

    #[test]
    fn appearance_overrides_schema_stays_in_sync_with_core_type() {
        let full = AppearanceOverrides {
            theme: Some("tokyo-night".to_string()),
            font_family: Some("Fira Code".to_string()),
            font_size: Some(14.0),
            line_height: Some(1.3),
            cursor_shape: Some(CursorShape::Beam),
            cursor_blink: Some(true),
            opacity: Some(0.9),
            background_image: Some("~/bg.png".to_string()),
            background_image_opacity: Some(0.4),
            background_image_fit: Some(BackgroundImageFit::Cover),
        };
        let serialized = serde_json::to_value(&full).expect("serialize AppearanceOverrides");
        let serialized_keys: std::collections::BTreeSet<&str> = serialized
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();

        let root = generate_config_schema_value();
        let schema_keys: std::collections::BTreeSet<&str> = root
            .pointer("/$defs/AppearanceOverrides/properties")
            .and_then(Value::as_object)
            .expect("AppearanceOverrides schema properties")
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            serialized_keys, schema_keys,
            "AppearanceOverridesSchema must match pawsh_core::AppearanceOverrides fields exactly"
        );
    }

    #[test]
    fn schema_directive_helpers_prepend_preserve_and_roundtrip_cleanly() {
        let body = "config_version = 2\n\n[terminal]\nfont_size = 14.0\n";
        let with_default = ensure_schema_directive(body, None);
        assert!(with_default.starts_with(CONFIG_SCHEMA_DIRECTIVE));
        assert_eq!(
            extract_schema_directive(&with_default),
            Some(CONFIG_SCHEMA_DIRECTIVE)
        );

        // Idempotent when already present.
        assert_eq!(ensure_schema_directive(&with_default, None), with_default);

        // Preserves custom local schema directive (e.g. developer workflow).
        let custom = "#:schema ./assets/schema/config.schema.json";
        let with_custom = ensure_schema_directive(body, Some(custom));
        assert!(with_custom.starts_with(custom));
        assert_eq!(extract_schema_directive(&with_custom), Some(custom));

        // Round-trips through `toml::from_str::<AppConfig>` with zero parse issues.
        let parsed: AppConfig = toml::from_str(&with_default).expect("parse config with #:schema");
        assert_eq!(
            parsed.config_version,
            crate::migrations::CURRENT_CONFIG_VERSION
        );
        assert!((parsed.terminal.font_size - 14.0).abs() < f32::EPSILON);
    }
}
