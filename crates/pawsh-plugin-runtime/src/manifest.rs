//! Manifest parsing, API/version compatibility checks, capability decoding, and strict
//! validation for external Pawsh plugins loaded from `<config_dir>/plugins/external/<plugin_dir>/plugin.toml`.

use crate::api::RuntimeError;
use crate::permissions::{
    ExternalCapabilities, ExternalCapabilityKind, PluginSignatureSpec, expand_user_path,
    validate_domain_pattern,
};
use pawsh_core::PluginId;
use pawsh_plugin_api::{PluginCapabilities, PluginCategory};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Current external plugin API / ABI contract version supported by this Pawsh build.
pub const CURRENT_PLUGIN_API_VERSION: u32 = 2;
/// Minimum compatible external plugin API version supported by this Pawsh build.
pub const MIN_SUPPORTED_PLUGIN_API_VERSION: u32 = 2;
/// Current compiled Pawsh host version used for `min_pawsh_version` compatibility checks.
pub const CURRENT_PAWSH_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default per-invocation instruction fuel limit for sandboxed WASM and Lua plugins.
pub const DEFAULT_MAX_FUEL: u64 = 500_000;
/// Hard ceiling on instruction fuel regardless of what a third-party manifest requests.
pub const HARD_MAX_FUEL: u64 = 10_000_000;
/// Default WASM linear memory cap (`16` pages = `1 MiB`).
pub const DEFAULT_MAX_MEMORY_PAGES: u32 = 16;
/// Hard ceiling on WASM linear memory (`64` pages = `4 MiB`).
pub const HARD_MAX_MEMORY_PAGES: u32 = 64;
/// Default maximum WASM table elements cap.
pub const DEFAULT_MAX_TABLE_ELEMENTS: usize = 4096;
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

/// Resource bounds enforced by both the `wasmi` WASM and sandboxed Lua VMs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxLimits {
    pub max_fuel: u64,
    pub max_memory_pages: u32,
    pub max_call_depth: usize,
    pub max_stack_depth: usize,
    pub max_table_entries: usize,
    pub max_string_bytes: usize,
    /// Maximum WASM table element count enforced by `wasmi::StoreLimits`.
    pub table_elements: usize,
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
            table_elements: DEFAULT_MAX_TABLE_ELEMENTS,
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
            max_string_bytes: self.max_string_bytes.clamp(1024, 2 * 1024 * 1024),
            table_elements: self.table_elements.clamp(64, 16_384),
        }
    }
}

/// Manifest-declared scoped I/O permissions (`[permissions]` table in `plugin.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestPermissions {
    /// Domain allow-list for `NETWORK_IO` (e.g. `["api.github.com", "*.example.com"]`).
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// Directory allow-list for `FILESYSTEM_READ` (e.g. `["~/.config/mytool"]`).
    #[serde(default)]
    pub allowed_paths: Vec<String>,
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
    /// External plugin API / ABI version (current: `2`).
    #[serde(default = "default_api_version")]
    pub api_version: u32,
    /// Minimum compatible Pawsh host semver (e.g. `"1.10.0"` or `"2.0.0"`).
    #[serde(default)]
    pub min_pawsh_version: Option<String>,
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
    /// Declared capability names (e.g. `["COMMAND_PALETTE", "STATUS_BAR", "DECLARATIVE_UI"]`).
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Optional scoped network domains & readable filesystem directories.
    #[serde(default)]
    pub permissions: ManifestPermissions,
    /// Optional inline Ed25519 signature block (`[signature]`).
    #[serde(default)]
    pub signature: Option<PluginSignatureSpec>,
    #[serde(default = "default_enabled")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub max_fuel: Option<u64>,
    #[serde(default)]
    pub max_memory_pages: Option<u32>,
    #[serde(default)]
    pub max_call_depth: Option<usize>,
}

const fn default_api_version() -> u32 {
    CURRENT_PLUGIN_API_VERSION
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
    pub api_version: u32,
    pub min_pawsh_version: Option<String>,
    pub description: String,
    pub author: String,
    pub category: PluginCategory,
    pub runtime: ExternalRuntimeKind,
    pub entry_relative: PathBuf,
    pub capabilities: PluginCapabilities,
    pub external_capabilities: ExternalCapabilities,
    pub allowed_domains: Vec<String>,
    pub allowed_paths: Vec<PathBuf>,
    pub signature: Option<PluginSignatureSpec>,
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

    /// Validates every manifest field against the current Pawsh host version.
    pub fn validate(&self) -> Result<ValidatedExternalManifest, RuntimeError> {
        self.validate_for_pawsh_version(CURRENT_PAWSH_VERSION)
    }

    /// Validates every manifest field, checking strict `api_version` and `min_pawsh_version`
    /// compatibility against `host_pawsh_version`.
    pub fn validate_for_pawsh_version(
        &self,
        host_pawsh_version: &str,
    ) -> Result<ValidatedExternalManifest, RuntimeError> {
        let id = self.id.trim();
        validate_plugin_id(id)?;
        let plugin_id = PluginId::from(id);

        if self.api_version < MIN_SUPPORTED_PLUGIN_API_VERSION
            || self.api_version > CURRENT_PLUGIN_API_VERSION
        {
            return Err(RuntimeError::IncompatibleApiVersion {
                plugin_id,
                found: self.api_version,
                supported: CURRENT_PLUGIN_API_VERSION,
            });
        }

        let min_pawsh_version = if let Some(ref raw_min) = self.min_pawsh_version {
            let trimmed = raw_min.trim();
            if trimmed.is_empty() {
                None
            } else {
                let required = parse_semver_strict(trimmed).map_err(|msg| {
                    RuntimeError::ManifestValidation(format!(
                        "invalid `min_pawsh_version` ('{trimmed}'): {msg}"
                    ))
                })?;
                let current = parse_semver_strict(host_pawsh_version).map_err(|msg| {
                    RuntimeError::ManifestValidation(format!(
                        "invalid host Pawsh version ('{host_pawsh_version}'): {msg}"
                    ))
                })?;
                if current < required {
                    return Err(RuntimeError::IncompatiblePawshVersion {
                        plugin_id,
                        required: trimmed.to_string(),
                        current: host_pawsh_version.to_string(),
                    });
                }
                Some(trimmed.to_string())
            }
        } else {
            None
        };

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

        let mut external_capabilities = ExternalCapabilities::empty();
        let mut capabilities = PluginCapabilities::empty();
        for cap_name in &self.capabilities {
            if let Some(ext_kind) = ExternalCapabilityKind::parse(cap_name) {
                external_capabilities |= ext_kind.bit();
                capabilities |= ext_kind.bit().to_core_capabilities();
            } else if let Some(core_cap) = parse_capability_name(cap_name) {
                capabilities |= core_cap;
                external_capabilities |= ExternalCapabilities::from_core_capabilities(core_cap);
            } else {
                return Err(RuntimeError::ManifestValidation(format!(
                    "unknown capability '{cap_name}' in manifest for '{id}'"
                )));
            }
        }

        let mut allowed_domains = Vec::with_capacity(self.permissions.allowed_domains.len());
        for dom in &self.permissions.allowed_domains {
            let clean = validate_domain_pattern(dom)?;
            if !allowed_domains.contains(&clean) {
                allowed_domains.push(clean);
            }
        }

        let mut allowed_paths = Vec::with_capacity(self.permissions.allowed_paths.len());
        for raw_p in &self.permissions.allowed_paths {
            let trimmed = raw_p.trim();
            if trimmed.is_empty() || trimmed.contains('\0') {
                return Err(RuntimeError::ManifestValidation(
                    "manifest `permissions.allowed_paths` cannot contain empty or NUL entries"
                        .to_string(),
                ));
            }
            let expanded = expand_user_path(trimmed);
            if expanded
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(RuntimeError::ManifestValidation(format!(
                    "manifest `permissions.allowed_paths` entry '{trimmed}' cannot contain '..'"
                )));
            }
            if !allowed_paths.contains(&expanded) {
                allowed_paths.push(expanded);
            }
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
            id: plugin_id,
            name: name.to_string(),
            version: version.to_string(),
            api_version: self.api_version,
            min_pawsh_version,
            description: self.description.trim().to_string(),
            author,
            category: self.category,
            runtime,
            entry_relative,
            capabilities,
            external_capabilities,
            allowed_domains,
            allowed_paths,
            signature: self.signature.clone(),
            enabled_by_default: self.enabled_by_default,
            limits: limits.clamped(),
        })
    }
}

fn parse_semver_strict(raw: &str) -> Result<Version, String> {
    let stripped = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or_else(|| raw.trim());
    Version::parse(stripped).map_err(|e| e.to_string())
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
    let _ = parse_semver_strict(version).map_err(|_| {
        RuntimeError::ManifestValidation(format!(
            "manifest `version` ('{version}') must follow semver MAJOR.MINOR.PATCH"
        ))
    })?;
    Ok(())
}

fn validate_relative_entry_path(raw: &str) -> Result<PathBuf, RuntimeError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(RuntimeError::ManifestValidation(
            "manifest `entry` path must not be empty".to_string(),
        ));
    }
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
        "commands" | "command" | "commandpalette" => Some(PluginCapabilities::COMMANDS),
        "keybindings" | "keybinding" => Some(PluginCapabilities::KEYBINDINGS),
        "titlebarui" | "titlebar" => Some(PluginCapabilities::TITLEBAR_UI),
        "sidebarui" | "sidebar" | "declarativeui" => Some(PluginCapabilities::SIDEBAR_UI),
        "statusbarui" | "statusbar" => Some(PluginCapabilities::STATUS_BAR_UI),
        "workspacelayout" | "layout" => Some(PluginCapabilities::WORKSPACE_LAYOUT),
        "overlayui" | "overlay" | "toast" | "toasts" => Some(PluginCapabilities::OVERLAY_UI),
        "settingsui" | "settings" => Some(PluginCapabilities::SETTINGS_UI),
        "themeprovider" | "themes" => Some(PluginCapabilities::THEME_PROVIDER),
        "surfaceeffects" | "surface" => Some(PluginCapabilities::SURFACE_EFFECTS),
        "motioneffects" | "motion" => Some(PluginCapabilities::MOTION_EFFECTS),
        "sessionhooks" | "sessionevents" | "hooks" => Some(PluginCapabilities::SESSION_HOOKS),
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
    fn parses_and_validates_complete_manifest_with_v2_fields_and_permissions() {
        let toml_src = r#"
id = "com.example.git_badge"
name = "Git Status Badge"
version = "1.2.3"
api_version = 2
min_pawsh_version = "1.10.0"
description = "Shows branch in status bar"
author = "Jane Dev"
category = "chrome"
entry = "scripts/main.lua"
capabilities = [
    "COMMAND_PALETTE",
    "STATUS_BAR",
    "SESSION_EVENTS",
    "DECLARATIVE_UI",
    "TERMINAL_READ",
    "NETWORK_IO",
    "FILESYSTEM_READ",
]
max_fuel = 250000

[permissions]
allowed_domains = ["api.github.com", "*.example.com"]
allowed_paths = ["/tmp"]
"#;
        let raw = ExternalPluginManifest::parse_toml(toml_src).unwrap();
        let valid = raw.validate_for_pawsh_version("2.0.0").unwrap();
        assert_eq!(valid.id.as_str(), "com.example.git_badge");
        assert_eq!(valid.api_version, 2);
        assert_eq!(valid.min_pawsh_version.as_deref(), Some("1.10.0"));
        assert_eq!(valid.runtime, ExternalRuntimeKind::Lua);
        assert!(
            valid
                .external_capabilities
                .contains(ExternalCapabilities::TERMINAL_READ)
        );
        assert!(
            valid
                .external_capabilities
                .contains(ExternalCapabilities::DECLARATIVE_UI)
        );
        assert!(
            valid
                .external_capabilities
                .contains(ExternalCapabilities::NETWORK_IO)
        );
        assert_eq!(
            valid.allowed_domains,
            vec!["api.github.com", "*.example.com"]
        );
        assert_eq!(valid.limits.max_fuel, 250_000);
    }

    #[test]
    fn rejects_incompatible_api_version_and_min_pawsh_version() {
        let base = ExternalPluginManifest {
            id: "com.test.compat".to_string(),
            name: "Compat".to_string(),
            version: "1.0.0".to_string(),
            api_version: 2,
            min_pawsh_version: Some("2.5.0".to_string()),
            description: String::new(),
            author: "Test".to_string(),
            category: PluginCategory::Utility,
            runtime: None,
            entry: "plugin.wasm".to_string(),
            capabilities: Vec::new(),
            permissions: ManifestPermissions::default(),
            signature: None,
            enabled_by_default: true,
            max_fuel: None,
            max_memory_pages: None,
            max_call_depth: None,
        };
        assert!(matches!(
            base.validate_for_pawsh_version("2.0.0"),
            Err(RuntimeError::IncompatiblePawshVersion { .. })
        ));
        base.validate_for_pawsh_version("2.5.0").unwrap();

        let old_api = ExternalPluginManifest {
            api_version: 1,
            min_pawsh_version: None,
            ..base.clone()
        };
        assert!(matches!(
            old_api.validate_for_pawsh_version("2.0.0"),
            Err(RuntimeError::IncompatibleApiVersion { found: 1, .. })
        ));

        let future_api = ExternalPluginManifest {
            api_version: 99,
            min_pawsh_version: None,
            ..base
        };
        assert!(matches!(
            future_api.validate_for_pawsh_version("2.0.0"),
            Err(RuntimeError::IncompatibleApiVersion { found: 99, .. })
        ));
    }

    #[test]
    fn rejects_path_traversal_unknown_caps_and_bad_semver() {
        let traversal = ExternalPluginManifest {
            id: "com.test.bad".to_string(),
            name: "Bad".to_string(),
            version: "1.0.0".to_string(),
            api_version: 2,
            min_pawsh_version: None,
            description: String::new(),
            author: "Test".to_string(),
            category: PluginCategory::Utility,
            runtime: None,
            entry: "../escape.lua".to_string(),
            capabilities: Vec::new(),
            permissions: ManifestPermissions::default(),
            signature: None,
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
