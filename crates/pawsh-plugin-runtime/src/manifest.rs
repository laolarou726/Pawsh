//! Manifest parsing, capability decoding, and strict validation for external Pawsh plugins
//! loaded from `<config_dir>/plugins/external/<plugin_dir>/plugin.toml`.

use crate::api::RuntimeError;
use pawsh_core::PluginId;
use pawsh_plugin_api::{PluginCapabilities, PluginCategory};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Default per-invocation instruction fuel limit for sandboxed WASM and Lua plugins.
pub const DEFAULT_MAX_FUEL: u64 = 500_000;
/// Hard ceiling on instruction fuel regardless of what a third-party manifest requests.
pub const HARD_MAX_FUEL: u64 = 10_000_000;
/// Default WASM linear memory cap (`16` pages = `1 MiB`).
pub const DEFAULT_MAX_MEMORY_PAGES: u32 = 16;
/// Hard ceiling on WASM linear memory (`64` pages = `4 MiB`).
pub const HARD_MAX_MEMORY_PAGES: u32 = 64;
/// Default maximum nested function call depth.
pub const DEFAULT_MAX_CALL_DEPTH: usize = 64;
/// Hard ceiling on nested function call depth.
pub const HARD_MAX_CALL_DEPTH: usize = 128;
/// Default maximum WASM value stack depth.
pub const DEFAULT_MAX_STACK_DEPTH: usize = 4096;
/// Default maximum entries per Lua table.
pub const DEFAULT_MAX_TABLE_ENTRIES: usize = 8192;
/// Default maximum string allocation in bytes inside the sandbox.
pub const DEFAULT_MAX_STRING_BYTES: usize = 256 * 1024;
/// Maximum allowed entrypoint file size on disk (`4 MiB`).
pub const MAX_ENTRYPOINT_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Supported pure-Rust sandboxed runtime engines for external plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalRuntimeKind {
    Wasm,
    Lua,
}

impl ExternalRuntimeKind {
    pub const fn expected_extension(self) -> &'static str {
        match self {
            Self::Wasm => "wasm",
            Self::Lua => "lua",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Wasm => "wasm",
            Self::Lua => "lua",
        }
    }
}

/// Resource bounds enforced by both the WASM and Lua sandbox VMs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
    clippy::struct_field_names,
    reason = "every resource ceiling field is explicitly prefixed with max_"
)]
pub struct SandboxLimits {
    pub max_fuel: u64,
    pub max_memory_pages: u32,
    pub max_call_depth: usize,
    pub max_stack_depth: usize,
    pub max_table_entries: usize,
    pub max_string_bytes: usize,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            max_fuel: DEFAULT_MAX_FUEL,
            max_memory_pages: DEFAULT_MAX_MEMORY_PAGES,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
            max_stack_depth: DEFAULT_MAX_STACK_DEPTH,
            max_table_entries: DEFAULT_MAX_TABLE_ENTRIES,
            max_string_bytes: DEFAULT_MAX_STRING_BYTES,
        }
    }
}

impl SandboxLimits {
    /// Clamps requested limits into safe non-zero hard ceilings.
    pub fn clamped(self) -> Self {
        Self {
            max_fuel: self.max_fuel.clamp(1_000, HARD_MAX_FUEL),
            max_memory_pages: self.max_memory_pages.clamp(1, HARD_MAX_MEMORY_PAGES),
            max_call_depth: self.max_call_depth.clamp(4, HARD_MAX_CALL_DEPTH),
            max_stack_depth: self.max_stack_depth.clamp(64, 16_384),
            max_table_entries: self.max_table_entries.clamp(64, 65_536),
            max_string_bytes: self.max_string_bytes.clamp(1024, 1024 * 1024),
        }
    }
}

/// Raw `plugin.toml` schema for external third-party Pawsh plugins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPluginManifest {
    /// Stable reverse-DNS or namespaced plugin ID (e.g. `"com.example.git_status"`).
    pub id: String,
    /// Human-readable plugin display name.
    pub name: String,
    /// Semantic version string (e.g. `"1.0.0"`).
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_author")]
    pub author: String,
    #[serde(default = "default_category")]
    pub category: PluginCategory,
    /// Optional explicit runtime (`"wasm"` or `"lua"`). Inferred from `entry` extension if omitted.
    #[serde(default)]
    pub runtime: Option<ExternalRuntimeKind>,
    /// Relative path to `.wasm` or `.lua` entrypoint inside the plugin directory.
    pub entry: String,
    /// Declared capability names (e.g. `["COMMANDS", "STATUS_BAR", "ROW_HIGHLIGHTER"]`).
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default = "default_enabled")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub max_fuel: Option<u64>,
    #[serde(default)]
    pub max_memory_pages: Option<u32>,
    #[serde(default)]
    pub max_call_depth: Option<usize>,
}

fn default_author() -> String {
    "Community".to_string()
}

const fn default_category() -> PluginCategory {
    PluginCategory::Utility
}

const fn default_enabled() -> bool {
    true
}

/// Validated, normalized external plugin manifest ready for sandboxed instantiation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedExternalManifest {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub category: PluginCategory,
    pub runtime: ExternalRuntimeKind,
    pub entry_relative: PathBuf,
    pub capabilities: PluginCapabilities,
    pub enabled_by_default: bool,
    pub limits: SandboxLimits,
}

impl ExternalPluginManifest {
    /// Parses a `plugin.toml` string into a raw [`ExternalPluginManifest`].
    pub fn parse_toml(raw: &str) -> Result<Self, RuntimeError> {
        toml::from_str(raw).map_err(|err| RuntimeError::ManifestParse(err.to_string()))
    }

    /// Reads and parses `plugin.toml` from `manifest_path`.
    pub fn load_from_path(manifest_path: &Path) -> Result<Self, RuntimeError> {
        let raw = std::fs::read_to_string(manifest_path).map_err(|source| RuntimeError::Io {
            path: manifest_path.to_path_buf(),
            source,
        })?;
        Self::parse_toml(&raw)
    }

    /// Validates every manifest field, resolves runtime kind and capability bitmask, and rejects
    /// path traversal or malformed identifiers.
    pub fn validate(&self) -> Result<ValidatedExternalManifest, RuntimeError> {
        let id = self.id.trim();
        validate_plugin_id(id)?;

        let name = self.name.trim();
        if name.is_empty() || name.len() > 128 {
            return Err(RuntimeError::ManifestValidation(
                "manifest `name` must be 1..=128 characters".to_string(),
            ));
        }

        let version = self.version.trim();
        validate_version(version)?;

        let entry_raw = self.entry.trim();
        let entry_relative = validate_relative_entry_path(entry_raw)?;
        let ext = entry_relative
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let inferred_runtime = match ext.as_deref() {
            Some("wasm") => ExternalRuntimeKind::Wasm,
            Some("lua") => ExternalRuntimeKind::Lua,
            _ => {
                return Err(RuntimeError::ManifestValidation(format!(
                    "manifest `entry` ('{entry_raw}') must end with '.wasm' or '.lua'"
                )));
            }
        };

        let runtime = if let Some(explicit) = self.runtime {
            if explicit != inferred_runtime {
                return Err(RuntimeError::ManifestValidation(format!(
                    "manifest `runtime` ('{}') does not match `entry` extension ('.{}')",
                    explicit.label(),
                    inferred_runtime.expected_extension()
                )));
            }
            explicit
        } else {
            inferred_runtime
        };

        let mut capabilities = PluginCapabilities::empty();
        for cap_name in &self.capabilities {
            let parsed = parse_capability_name(cap_name).ok_or_else(|| {
                RuntimeError::ManifestValidation(format!(
                    "unknown capability '{cap_name}' in manifest for '{id}'"
                ))
            })?;
            capabilities |= parsed;
        }

        let mut limits = SandboxLimits::default();
        if let Some(fuel) = self.max_fuel {
            if fuel == 0 {
                return Err(RuntimeError::ManifestValidation(
                    "manifest `max_fuel` must be > 0".to_string(),
                ));
            }
            limits.max_fuel = fuel;
        }
        if let Some(pages) = self.max_memory_pages {
            if pages == 0 {
                return Err(RuntimeError::ManifestValidation(
                    "manifest `max_memory_pages` must be > 0".to_string(),
                ));
            }
            limits.max_memory_pages = pages;
        }
        if let Some(depth) = self.max_call_depth {
            if depth == 0 {
                return Err(RuntimeError::ManifestValidation(
                    "manifest `max_call_depth` must be > 0".to_string(),
                ));
            }
            limits.max_call_depth = depth;
        }

        let author = self.author.trim();
        let author = if author.is_empty() {
            default_author()
        } else {
            author.to_string()
        };

        Ok(ValidatedExternalManifest {
            id: PluginId::from(id),
            name: name.to_string(),
            version: version.to_string(),
            description: self.description.trim().to_string(),
            author,
            category: self.category,
            runtime,
            entry_relative,
            capabilities,
            enabled_by_default: self.enabled_by_default,
            limits: limits.clamped(),
        })
    }
}

fn validate_plugin_id(id: &str) -> Result<(), RuntimeError> {
    if id.is_empty() || id.len() > 128 {
        return Err(RuntimeError::ManifestValidation(
            "manifest `id` must be 1..=128 characters".to_string(),
        ));
    }
    if id.starts_with('.') || id.ends_with('.') || id.contains("..") {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `id` ('{id}') has invalid dot placement"
        )));
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `id` ('{id}') may only contain ASCII alphanumeric, '.', '-', or '_'"
        )));
    }
    if id.starts_with("pawsh.core") {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `id` ('{id}') cannot use reserved prefix 'pawsh.core'"
        )));
    }
    Ok(())
}

fn validate_version(version: &str) -> Result<(), RuntimeError> {
    if version.is_empty() || version.len() > 64 {
        return Err(RuntimeError::ManifestValidation(
            "manifest `version` must be 1..=64 characters".to_string(),
        ));
    }
    let core = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `version` ('{version}') must follow semver MAJOR.MINOR.PATCH"
        )));
    }
    Ok(())
}

fn validate_relative_entry_path(raw: &str) -> Result<PathBuf, RuntimeError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(RuntimeError::ManifestValidation(
            "manifest `entry` path must not be empty".to_string(),
        ));
    }
    // Reject Windows drive letters or leading slashes on all platforms for portability.
    let bytes = raw.as_bytes();
    if raw.starts_with('/')
        || raw.starts_with('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `entry` ('{raw}') must be a relative path inside the plugin directory"
        )));
    }
    let normalized = raw.replace('\\', "/");
    let path = PathBuf::from(&normalized);
    if path.is_absolute() {
        return Err(RuntimeError::ManifestValidation(format!(
            "manifest `entry` ('{raw}') must be relative"
        )));
    }
    for comp in path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(RuntimeError::ManifestValidation(format!(
                    "manifest `entry` ('{raw}') contains forbidden path traversal component"
                )));
            }
        }
    }
    Ok(path)
}

/// Parses a human-friendly or exact capability string from `plugin.toml` into
/// [`PluginCapabilities`].
pub fn parse_capability_name(raw: &str) -> Option<PluginCapabilities> {
    let key: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, '_' | '-' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "transport" => Some(PluginCapabilities::TRANSPORT),
        "quickconnect" => Some(PluginCapabilities::QUICK_CONNECT),
        "commands" | "command" => Some(PluginCapabilities::COMMANDS),
        "keybindings" | "keybinding" => Some(PluginCapabilities::KEYBINDINGS),
        "titlebarui" | "titlebar" => Some(PluginCapabilities::TITLEBAR_UI),
        "sidebarui" | "sidebar" => Some(PluginCapabilities::SIDEBAR_UI),
        "statusbarui" | "statusbar" => Some(PluginCapabilities::STATUS_BAR_UI),
        "workspacelayout" | "layout" => Some(PluginCapabilities::WORKSPACE_LAYOUT),
        "overlayui" | "overlay" | "toast" | "toasts" => Some(PluginCapabilities::OVERLAY_UI),
        "settingsui" | "settings" => Some(PluginCapabilities::SETTINGS_UI),
        "themeprovider" | "themes" => Some(PluginCapabilities::THEME_PROVIDER),
        "surfaceeffects" | "surface" => Some(PluginCapabilities::SURFACE_EFFECTS),
        "motioneffects" | "motion" => Some(PluginCapabilities::MOTION_EFFECTS),
        "sessionhooks" | "hooks" => Some(PluginCapabilities::SESSION_HOOKS),
        "configstorage" | "config" => Some(PluginCapabilities::CONFIG_STORAGE),
        "cliflags" | "cli" => Some(PluginCapabilities::CLI_FLAGS),
        "networkio" | "network" => Some(PluginCapabilities::NETWORK_IO),
        "filesystemread" | "filesystem" => Some(PluginCapabilities::FILESYSTEM_READ),
        "terminalbarui" | "terminalbar" => Some(PluginCapabilities::TERMINAL_BAR_UI),
        "paneoverlayui" | "paneoverlay" => Some(PluginCapabilities::PANE_OVERLAY_UI),
        "workspaceview" => Some(PluginCapabilities::WORKSPACE_VIEW),
        "rowhighlighter" | "highlighter" | "highlight" => Some(PluginCapabilities::ROW_HIGHLIGHTER),
        "envisolation" => Some(PluginCapabilities::ENV_ISOLATION),
        "filedrop" => Some(PluginCapabilities::FILE_DROP),
        "services" => Some(PluginCapabilities::SERVICES),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_complete_manifest() {
        let toml_src = r#"
id = "com.example.git_badge"
name = "Git Status Badge"
version = "1.2.3"
description = "Shows branch in status bar"
author = "Jane Dev"
category = "chrome"
entry = "scripts/main.lua"
capabilities = ["COMMANDS", "KEYBINDINGS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT", "SESSION_HOOKS", "SETTINGS_UI"]
max_fuel = 250000
"#;
        let raw = ExternalPluginManifest::parse_toml(toml_src).unwrap();
        let valid = raw.validate().unwrap();
        assert_eq!(valid.id.as_str(), "com.example.git_badge");
        assert_eq!(valid.runtime, ExternalRuntimeKind::Lua);
        assert!(valid.capabilities.contains(PluginCapabilities::COMMANDS));
        assert!(
            valid
                .capabilities
                .contains(PluginCapabilities::STATUS_BAR_UI)
        );
        assert!(
            valid
                .capabilities
                .contains(PluginCapabilities::ROW_HIGHLIGHTER)
        );
        assert!(valid.capabilities.contains(PluginCapabilities::SETTINGS_UI));
        assert_eq!(valid.limits.max_fuel, 250_000);
    }

    #[test]
    fn rejects_path_traversal_unknown_caps_and_bad_semver() {
        let traversal = ExternalPluginManifest {
            id: "com.test.bad".to_string(),
            name: "Bad".to_string(),
            version: "1.0.0".to_string(),
            description: String::new(),
            author: "Test".to_string(),
            category: PluginCategory::Utility,
            runtime: None,
            entry: "../escape.lua".to_string(),
            capabilities: Vec::new(),
            enabled_by_default: true,
            max_fuel: None,
            max_memory_pages: None,
            max_call_depth: None,
        };
        assert!(matches!(
            traversal.validate(),
            Err(RuntimeError::ManifestValidation(_))
        ));

        let bad_cap = ExternalPluginManifest {
            entry: "plugin.wasm".to_string(),
            capabilities: vec!["ROOT_ACCESS".to_string()],
            ..traversal.clone()
        };
        assert!(matches!(
            bad_cap.validate(),
            Err(RuntimeError::ManifestValidation(_))
        ));

        let bad_ver = ExternalPluginManifest {
            entry: "plugin.wasm".to_string(),
            version: "v1".to_string(),
            ..traversal
        };
        assert!(matches!(
            bad_ver.validate(),
            Err(RuntimeError::ManifestValidation(_))
        ));
    }
}
