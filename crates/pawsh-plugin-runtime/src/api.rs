//! Sandboxed host API contributions, capability enforcement bridge, and error types shared
//! by both the pure-Rust `wasmi` WASM and Lua plugin runtimes.

use crate::capabilities_io::{
    ExternalFsReadResponse, ExternalHttpRequest, ExternalHttpResponse, ExternalScrollbackRequest,
    ExternalScrollbackResponse, ExternalTerminalWriteRequest, MAX_TERMINAL_READ_LINES,
    MAX_TERMINAL_WRITE_BYTES, TerminalBridge, execute_sandboxed_fs_read,
    execute_sandboxed_http_blocking,
};
use crate::declarative_ui::{DeclarativePanel, validate_declarative_panel};
use crate::permissions::ExternalCapabilities;
use pawsh_core::{I18nRegistry, I18nScopeId, Locale, PluginId, RgbColor, parse_hex_color};
use pawsh_plugin_api::{PluginCapabilities, StatusAlign};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

/// Maximum number of dynamic translation entries accepted in a single `i18n_register` call.
const MAX_DYNAMIC_I18N_ENTRIES_PER_CALL: usize = 1024;
/// Maximum entries permitted in a plugin's ephemeral key-value store.
const MAX_PLUGIN_KV_ENTRIES: usize = 512;
/// Maximum UTF-8 byte size for a single key-value entry (`64 KiB`).
const MAX_PLUGIN_KV_VALUE_BYTES: usize = 64 * 1024;

/// Unified runtime error covering manifest validation, compatibility, Ed25519 signing,
/// capability enforcement, sandboxed I/O, VM traps, resource exhaustion, and isolation.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse plugin.toml: {0}")]
    ManifestParse(String),
    #[error("invalid plugin manifest: {0}")]
    ManifestValidation(String),
    #[error(
        "plugin '{plugin_id}' requires incompatible plugin API v{found} (this Pawsh supports API v{supported})"
    )]
    IncompatibleApiVersion {
        plugin_id: PluginId,
        found: u32,
        supported: u32,
    },
    #[error("plugin '{plugin_id}' requires Pawsh >= {required}, but running Pawsh {current}")]
    IncompatiblePawshVersion {
        plugin_id: PluginId,
        required: String,
        current: String,
    },
    #[error("invalid plugin Ed25519 signature: {0}")]
    InvalidSignature(String),
    #[error(
        "plugin '{plugin_id}' denied calling '{api}': missing required capability '{capability}'"
    )]
    CapabilityDenied {
        plugin_id: PluginId,
        capability: &'static str,
        api: &'static str,
    },
    #[error("plugin '{plugin_id}' network request denied for '{url}': {reason}")]
    NetworkDenied {
        plugin_id: PluginId,
        url: String,
        reason: String,
    },
    #[error("plugin network I/O error: {0}")]
    NetworkError(String),
    #[error("plugin '{plugin_id}' filesystem read denied for '{path}': {reason}")]
    FilesystemDenied {
        plugin_id: PluginId,
        path: String,
        reason: String,
    },
    #[error("plugin '{plugin_id}' terminal access denied: {reason}")]
    TerminalDenied { plugin_id: PluginId, reason: String },
    #[error("plugin '{plugin_id}' exceeded sandbox fuel limit ({limit} instructions)")]
    FuelExhausted { plugin_id: PluginId, limit: u64 },
    #[error(
        "plugin '{plugin_id}' memory access out of bounds (offset={offset}, len={len}, size={memory_size})"
    )]
    MemoryOutOfBounds {
        plugin_id: PluginId,
        offset: usize,
        len: usize,
        memory_size: usize,
    },
    #[error("plugin '{plugin_id}' exceeded sandbox call depth limit ({limit})")]
    CallDepthExceeded { plugin_id: PluginId, limit: usize },
    #[error("WASM binary decode error: {0}")]
    WasmDecode(String),
    #[error("WASM trap: {0}")]
    WasmTrap(String),
    #[error("Lua syntax error: {0}")]
    LuaSyntax(String),
    #[error("Lua runtime error: {0}")]
    LuaRuntime(String),
    #[error("invalid host API argument: {0}")]
    InvalidArgument(String),
    #[error("invalid plugin archive: {0}")]
    ArchiveInvalid(String),
    #[error("external plugin '{0}' not found")]
    PluginNotFound(PluginId),
    #[error("external plugin '{plugin_id}' is faulted: {reason}")]
    PluginFaulted { plugin_id: PluginId, reason: String },
    #[error("external plugin '{plugin_id}' panicked during {phase}")]
    Panicked {
        plugin_id: PluginId,
        phase: &'static str,
    },
}

/// Visual tone hint for status segments, declarative UI badges/buttons, and toasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

impl ExternalTone {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "accent" | "info" => Self::Accent,
            "success" | "ok" => Self::Success,
            "warning" | "warn" => Self::Warning,
            "danger" | "error" => Self::Danger,
            _ => Self::Neutral,
        }
    }
}

/// Command registered by an external WASM or Lua plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalCommandRegistration {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_ext_category")]
    pub category: String,
    #[serde(default)]
    pub icon_path: Option<String>,
    /// Exported WASM function name or Lua handler name/key invoked when the command runs.
    #[serde(default)]
    pub handler: Option<String>,
}

fn default_ext_category() -> String {
    "External".to_string()
}

/// Keybinding registered by an external plugin for one of its commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalKeybindingRegistration {
    pub command_id: String,
    #[serde(default)]
    pub macos: Option<String>,
    #[serde(default)]
    pub other: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
}

/// Input parameters for creating or updating a status bar segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusSegmentInput {
    pub id: String,
    pub text: String,
    pub align: ExternalStatusAlign,
    pub tone: ExternalTone,
    pub icon: Option<String>,
    pub tooltip: Option<String>,
    pub click_command: Option<String>,
}

/// Status bar segment contributed by an external plugin (`STATUS_BAR` capability).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalStatusSegment {
    pub id: String,
    pub owner: PluginId,
    pub text: String,
    pub align: ExternalStatusAlign,
    pub tone: ExternalTone,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub tooltip: Option<String>,
    #[serde(default)]
    pub click_command: Option<String>,
}

/// Serializable mirror of [`StatusAlign`] for external plugin payloads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalStatusAlign {
    #[default]
    Left,
    Right,
}

impl ExternalStatusAlign {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("right") {
            Self::Right
        } else {
            Self::Left
        }
    }

    pub const fn to_status_align(self) -> StatusAlign {
        match self {
            Self::Left => StatusAlign::Left,
            Self::Right => StatusAlign::Right,
        }
    }
}

/// Input parameters for registering a custom terminal output highlight rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightRuleInput {
    pub id: String,
    pub pattern: String,
    pub is_regex: bool,
    pub case_insensitive: bool,
    pub fg_hex: Option<String>,
    pub bg_hex: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub priority: u16,
}

/// Custom terminal output highlight rule contributed by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalHighlightRule {
    pub id: String,
    pub owner: PluginId,
    pub pattern: String,
    #[serde(default)]
    pub is_regex: bool,
    #[serde(default)]
    pub case_insensitive: bool,
    #[serde(default)]
    pub fg: Option<RgbColor>,
    #[serde(default)]
    pub bg: Option<RgbColor>,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default = "default_highlight_priority")]
    pub priority: u16,
}

const fn default_highlight_priority() -> u16 {
    50
}

/// Quick-connect target contributed by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalQuickConnectItem {
    pub id: String,
    pub owner: PluginId,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default = "default_transport_id")]
    pub transport_id: String,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub payload: serde_json::Value,
}

fn default_transport_id() -> String {
    "local".to_string()
}

/// Session lifecycle hook subscription registered by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSessionHook {
    pub event_name: String,
    pub handler: String,
}

/// Typed setting schema declared by an external plugin (`pawsh.define_setting`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalSettingKind {
    #[default]
    String,
    Bool,
    Number,
    Select,
}

impl ExternalSettingKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bool" | "boolean" => Self::Bool,
            "number" | "int" | "integer" | "float" => Self::Number,
            "select" | "enum" => Self::Select,
            _ => Self::String,
        }
    }
}

/// Single plugin setting declaration surfaced in Preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalSettingDef {
    pub key: String,
    pub owner: PluginId,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: ExternalSettingKind,
    #[serde(default)]
    pub default_value: serde_json::Value,
    #[serde(default)]
    pub options: Vec<String>,
}

/// Toast notification emitted by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalToast {
    pub owner: PluginId,
    pub tone: ExternalTone,
    #[serde(default)]
    pub title: Option<String>,
    pub message: String,
}

/// Structured log line emitted by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalLogEntry {
    pub owner: PluginId,
    pub level: String,
    pub message: String,
}

/// Complete snapshot of active contributions made by a single external plugin.
#[derive(Clone, Debug, Default)]
pub struct ExternalPluginContributions {
    pub commands: Vec<ExternalCommandRegistration>,
    pub keybindings: Vec<ExternalKeybindingRegistration>,
    pub status_segments: Vec<ExternalStatusSegment>,
    pub highlight_rules: Vec<ExternalHighlightRule>,
    pub quick_connect: Vec<ExternalQuickConnectItem>,
    pub session_hooks: Vec<ExternalSessionHook>,
    pub settings: Vec<ExternalSettingDef>,
    pub declarative_panels: Vec<DeclarativePanel>,
    pub toasts: Vec<ExternalToast>,
    pub logs: Vec<ExternalLogEntry>,
    pub kv_store: BTreeMap<String, String>,
}

/// Capability-enforcing host bridge exposed to `wasmi` imports and the Lua `pawsh.*` global table.
pub struct PluginHostBridge {
    plugin_id: PluginId,
    capabilities: PluginCapabilities,
    external_capabilities: ExternalCapabilities,
    approved_domains: Vec<String>,
    approved_paths: Vec<PathBuf>,
    allow_loopback_http: bool,
    terminal_bridge: Option<Arc<dyn TerminalBridge>>,
    contributions: ExternalPluginContributions,
    event_json: String,
    result_json: Option<String>,
    i18n: Arc<I18nRegistry>,
    i18n_scope: I18nScopeId,
    has_registered_i18n: bool,
}

impl PluginHostBridge {
    pub fn new(plugin_id: PluginId, capabilities: PluginCapabilities) -> Self {
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        let i18n_scope = i18n.alloc_scope();
        Self::with_i18n(plugin_id, capabilities, i18n, i18n_scope)
    }

    /// Creates a host bridge wired to an explicit [`ExternalCapabilities`] policy.
    pub fn with_external_capabilities(
        plugin_id: PluginId,
        external_capabilities: ExternalCapabilities,
        approved_domains: Vec<String>,
        approved_paths: Vec<PathBuf>,
        i18n: Arc<I18nRegistry>,
        i18n_scope: I18nScopeId,
    ) -> Self {
        Self {
            plugin_id,
            capabilities: external_capabilities.to_core_capabilities(),
            external_capabilities,
            approved_domains,
            approved_paths,
            allow_loopback_http: false,
            terminal_bridge: None,
            contributions: ExternalPluginContributions::default(),
            event_json: String::new(),
            result_json: None,
            i18n,
            i18n_scope,
            has_registered_i18n: false,
        }
    }

    /// Creates a host bridge wired to a shared [`I18nRegistry`] and isolated [`I18nScopeId`].
    pub fn with_i18n(
        plugin_id: PluginId,
        capabilities: PluginCapabilities,
        i18n: Arc<I18nRegistry>,
        i18n_scope: I18nScopeId,
    ) -> Self {
        Self {
            plugin_id,
            capabilities,
            external_capabilities: ExternalCapabilities::from_core_capabilities(capabilities),
            approved_domains: Vec::new(),
            approved_paths: Vec::new(),
            allow_loopback_http: false,
            terminal_bridge: None,
            contributions: ExternalPluginContributions::default(),
            event_json: String::new(),
            result_json: None,
            i18n,
            i18n_scope,
            has_registered_i18n: false,
        }
    }

    pub fn set_terminal_bridge(&mut self, bridge: Option<Arc<dyn TerminalBridge>>) {
        self.terminal_bridge = bridge;
    }

    pub fn set_allow_loopback_http(&mut self, allow: bool) {
        self.allow_loopback_http = allow;
    }

    pub fn set_external_capabilities(&mut self, caps: ExternalCapabilities) {
        self.external_capabilities = caps;
        self.capabilities = caps.to_core_capabilities();
    }

    pub fn set_approved_domains(&mut self, domains: Vec<String>) {
        self.approved_domains = domains;
    }

    pub fn set_approved_paths(&mut self, paths: Vec<PathBuf>) {
        self.approved_paths = paths;
    }

    pub fn plugin_id(&self) -> &PluginId {
        &self.plugin_id
    }

    pub fn capabilities(&self) -> PluginCapabilities {
        self.capabilities
    }

    pub fn external_capabilities(&self) -> ExternalCapabilities {
        self.external_capabilities
    }

    pub fn approved_domains(&self) -> &[String] {
        &self.approved_domains
    }

    pub fn approved_paths(&self) -> &[PathBuf] {
        &self.approved_paths
    }

    pub fn contributions(&self) -> &ExternalPluginContributions {
        &self.contributions
    }

    pub fn i18n(&self) -> &Arc<I18nRegistry> {
        &self.i18n
    }

    pub const fn i18n_scope(&self) -> I18nScopeId {
        self.i18n_scope
    }

    pub const fn has_registered_i18n(&self) -> bool {
        self.has_registered_i18n
    }

    pub fn i18n_locale(&self) -> &'static str {
        self.i18n.locale().code()
    }

    pub fn i18n_t(&self, key: &str) -> String {
        self.i18n.t(key).into_owned()
    }

    pub fn i18n_t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.i18n.t_args(key, args)
    }

    pub fn i18n_register(
        &mut self,
        locale_str: &str,
        namespace: &str,
        entries: Vec<(String, String)>,
    ) -> Result<(), RuntimeError> {
        let locale = Locale::parse(locale_str).ok_or_else(|| {
            RuntimeError::InvalidArgument(format!("unsupported i18n locale '{locale_str}'"))
        })?;
        if entries.len() > MAX_DYNAMIC_I18N_ENTRIES_PER_CALL {
            return Err(RuntimeError::InvalidArgument(format!(
                "i18n_register exceeded maximum of {MAX_DYNAMIC_I18N_ENTRIES_PER_CALL} entries per call"
            )));
        }
        if entries.is_empty() {
            return Ok(());
        }
        self.i18n
            .register_scoped_dynamic_bundle(
                self.i18n_scope,
                &self.plugin_id,
                locale,
                namespace,
                entries,
            )
            .map_err(|err| RuntimeError::InvalidArgument(err.to_string()))?;
        self.has_registered_i18n = true;
        Ok(())
    }

    pub fn i18n_register_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct Payload {
            locale: String,
            #[serde(default, alias = "ns")]
            namespace: String,
            entries: BTreeMap<String, String>,
        }
        let p: Payload = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("i18n_register JSON: {err}")))?;
        self.i18n_register(&p.locale, &p.namespace, p.entries.into_iter().collect())
    }

    pub fn set_event_json(&mut self, json: impl Into<String>) {
        self.event_json = json.into();
        self.result_json = None;
    }

    pub fn event_json(&self) -> &str {
        &self.event_json
    }

    pub fn take_result_json(&mut self) -> Option<String> {
        self.result_json.take()
    }

    pub fn write_result_json(&mut self, json: String) {
        self.result_json = Some(json);
    }

    /// Reads a key from this plugin's ephemeral KV store.
    pub fn kv_get(&self, key: &str) -> Option<&str> {
        self.contributions.kv_store.get(key).map(String::as_str)
    }

    /// Stores or updates a bounded key-value pair in this plugin's ephemeral KV store.
    pub fn kv_set(&mut self, key: String, value: String) -> Result<(), RuntimeError> {
        if key.is_empty() || key.len() > 256 {
            return Err(RuntimeError::InvalidArgument(
                "kv_set key must be 1..=256 bytes".to_string(),
            ));
        }
        if value.len() > MAX_PLUGIN_KV_VALUE_BYTES {
            return Err(RuntimeError::InvalidArgument(format!(
                "kv_set value exceeds {MAX_PLUGIN_KV_VALUE_BYTES} bytes"
            )));
        }
        if !self.contributions.kv_store.contains_key(&key)
            && self.contributions.kv_store.len() >= MAX_PLUGIN_KV_ENTRIES
        {
            return Err(RuntimeError::InvalidArgument(format!(
                "kv_set exceeded maximum of {MAX_PLUGIN_KV_ENTRIES} keys"
            )));
        }
        self.contributions.kv_store.insert(key, value);
        Ok(())
    }

    fn require_ext(
        &self,
        cap: ExternalCapabilities,
        cap_name: &'static str,
        api: &'static str,
    ) -> Result<(), RuntimeError> {
        if self.external_capabilities.contains(cap) {
            Ok(())
        } else {
            Err(RuntimeError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: cap_name,
                api,
            })
        }
    }

    /// Always allowed inside the sandbox: records a structured plugin log entry.
    pub fn log(&mut self, level: &str, message: String) {
        let normalized = match level.trim().to_ascii_lowercase().as_str() {
            "trace" => "trace",
            "debug" => "debug",
            "warn" | "warning" => "warn",
            "error" => "error",
            _ => "info",
        };
        tracing::debug!(plugin = %self.plugin_id, level = normalized, msg = %message, "external plugin log");
        if self.contributions.logs.len() >= 256 {
            self.contributions.logs.remove(0);
        }
        self.contributions.logs.push(ExternalLogEntry {
            owner: self.plugin_id.clone(),
            level: normalized.to_string(),
            message,
        });
    }

    /// Registers a Command Palette entry (requires `COMMAND_PALETTE` / `COMMANDS`).
    pub fn register_command(
        &mut self,
        reg: ExternalCommandRegistration,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::COMMAND_PALETTE,
            "COMMAND_PALETTE",
            "register_command",
        )?;
        if reg.id.trim().is_empty() || reg.title.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "register_command requires non-empty `id` and `title`".to_string(),
            ));
        }
        if let Some(existing) = self
            .contributions
            .commands
            .iter_mut()
            .find(|c| c.id == reg.id)
        {
            *existing = reg;
        } else {
            self.contributions.commands.push(reg);
        }
        Ok(())
    }

    /// Registers a keybinding for a command (requires `KEYBINDINGS`).
    pub fn register_keybinding(
        &mut self,
        reg: ExternalKeybindingRegistration,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::KEYBINDINGS,
            "KEYBINDINGS",
            "register_keybinding",
        )?;
        if reg.command_id.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "register_keybinding requires non-empty `command_id`".to_string(),
            ));
        }
        if reg.macos.is_none() && reg.other.is_none() {
            return Err(RuntimeError::InvalidArgument(
                "register_keybinding requires at least one of `macos` or `other` chord".to_string(),
            ));
        }
        self.contributions.keybindings.push(reg);
        Ok(())
    }

    /// Creates or updates a status bar segment (requires `STATUS_BAR` / `STATUS_BAR_UI`).
    pub fn set_status_segment_full(
        &mut self,
        input: StatusSegmentInput,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::STATUS_BAR,
            "STATUS_BAR_UI",
            "set_status_segment",
        )?;
        if input.id.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "set_status_segment requires non-empty `id`".to_string(),
            ));
        }
        let seg = ExternalStatusSegment {
            id: input.id,
            owner: self.plugin_id.clone(),
            text: input.text,
            align: input.align,
            tone: input.tone,
            icon: input.icon,
            tooltip: input.tooltip,
            click_command: input.click_command,
        };
        if let Some(existing) = self
            .contributions
            .status_segments
            .iter_mut()
            .find(|s| s.id == seg.id)
        {
            *existing = seg;
        } else {
            self.contributions.status_segments.push(seg);
        }
        Ok(())
    }

    /// Backward-compatible status bar segment helper.
    pub fn set_status_segment(
        &mut self,
        id: &str,
        text: String,
        align: ExternalStatusAlign,
        tone: ExternalTone,
        tooltip: Option<String>,
    ) -> Result<(), RuntimeError> {
        self.set_status_segment_full(StatusSegmentInput {
            id: id.to_string(),
            text,
            align,
            tone,
            icon: None,
            tooltip,
            click_command: None,
        })
    }

    /// Adds a custom terminal output highlight rule (requires `ROW_HIGHLIGHTER`).
    pub fn add_highlight_rule(&mut self, input: HighlightRuleInput) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::ROW_HIGHLIGHTER,
            "ROW_HIGHLIGHTER",
            "add_highlight_rule",
        )?;
        if input.id.trim().is_empty() || input.pattern.is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "add_highlight_rule requires non-empty `id` and `pattern`".to_string(),
            ));
        }
        if input.is_regex {
            regex::Regex::new(&input.pattern).map_err(|err| {
                RuntimeError::InvalidArgument(format!(
                    "invalid highlight regex '{}': {err}",
                    input.pattern
                ))
            })?;
        }
        let fg = match input.fg_hex.as_deref() {
            Some(hex) if !hex.trim().is_empty() => Some(parse_hex_color(hex).map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid fg hex '{hex}': {err}"))
            })?),
            _ => None,
        };
        let bg = match input.bg_hex.as_deref() {
            Some(hex) if !hex.trim().is_empty() => Some(parse_hex_color(hex).map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid bg hex '{hex}': {err}"))
            })?),
            _ => None,
        };
        let rule = ExternalHighlightRule {
            id: input.id,
            owner: self.plugin_id.clone(),
            pattern: input.pattern,
            is_regex: input.is_regex,
            case_insensitive: input.case_insensitive,
            fg,
            bg,
            bold: input.bold,
            italic: input.italic,
            underline: input.underline,
            priority: input.priority,
        };
        if let Some(existing) = self
            .contributions
            .highlight_rules
            .iter_mut()
            .find(|r| r.id == rule.id)
        {
            *existing = rule;
        } else {
            self.contributions.highlight_rules.push(rule);
        }
        Ok(())
    }

    /// Registers a quick-connect target (requires `QUICK_CONNECT`).
    pub fn register_quick_connect(
        &mut self,
        id: &str,
        title: String,
        subtitle: String,
        transport_id: String,
        badge: Option<String>,
        payload: serde_json::Value,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::QUICK_CONNECT,
            "QUICK_CONNECT",
            "register_quick_connect",
        )?;
        if id.trim().is_empty() || title.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "register_quick_connect requires non-empty `id` and `title`".to_string(),
            ));
        }
        let item = ExternalQuickConnectItem {
            id: id.to_string(),
            owner: self.plugin_id.clone(),
            title,
            subtitle,
            transport_id: if transport_id.trim().is_empty() {
                "local".to_string()
            } else {
                transport_id
            },
            badge,
            payload,
        };
        if let Some(existing) = self
            .contributions
            .quick_connect
            .iter_mut()
            .find(|q| q.id == id)
        {
            *existing = item;
        } else {
            self.contributions.quick_connect.push(item);
        }
        Ok(())
    }

    /// Subscribes to a session lifecycle event (requires `SESSION_EVENTS` / `SESSION_HOOKS`).
    pub fn on_session_event(
        &mut self,
        event_name: &str,
        handler: String,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::SESSION_EVENTS,
            "SESSION_EVENTS",
            "on_session_event",
        )?;
        if event_name.trim().is_empty() || handler.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "on_session_event requires non-empty `event_name` and `handler`".to_string(),
            ));
        }
        self.contributions.session_hooks.push(ExternalSessionHook {
            event_name: event_name.trim().to_ascii_lowercase(),
            handler,
        });
        Ok(())
    }

    /// Defines a typed plugin setting schema (requires `SETTINGS_UI`).
    pub fn define_setting(
        &mut self,
        key: &str,
        label: String,
        description: String,
        kind: ExternalSettingKind,
        default_value: serde_json::Value,
        options: Vec<String>,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::SETTINGS_UI,
            "SETTINGS_UI",
            "define_setting",
        )?;
        if key.trim().is_empty() || label.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "define_setting requires non-empty `key` and `label`".to_string(),
            ));
        }
        let def = ExternalSettingDef {
            key: key.to_string(),
            owner: self.plugin_id.clone(),
            label,
            description,
            kind,
            default_value,
            options,
        };
        if let Some(existing) = self
            .contributions
            .settings
            .iter_mut()
            .find(|s| s.key == key)
        {
            *existing = def;
        } else {
            self.contributions.settings.push(def);
        }
        Ok(())
    }

    /// Emits a non-blocking toast notification (requires `OVERLAY_UI`).
    pub fn emit_toast(
        &mut self,
        tone: ExternalTone,
        title: Option<String>,
        message: String,
    ) -> Result<(), RuntimeError> {
        self.require_ext(ExternalCapabilities::OVERLAY_UI, "OVERLAY_UI", "emit_toast")?;
        if message.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "emit_toast requires non-empty `message`".to_string(),
            ));
        }
        if self.contributions.toasts.len() >= 64 {
            self.contributions.toasts.remove(0);
        }
        self.contributions.toasts.push(ExternalToast {
            owner: self.plugin_id.clone(),
            tone,
            title,
            message,
        });
        Ok(())
    }

    /// Publishes or updates a validated declarative UI panel (requires `DECLARATIVE_UI`).
    pub fn set_declarative_panel(
        &mut self,
        mut panel: DeclarativePanel,
    ) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::DECLARATIVE_UI,
            "DECLARATIVE_UI",
            "set_declarative_panel",
        )?;
        panel.owner = self.plugin_id.clone();
        validate_declarative_panel(&panel)?;
        if let Some(existing) = self
            .contributions
            .declarative_panels
            .iter_mut()
            .find(|p| p.id == panel.id)
        {
            *existing = panel;
        } else {
            if self.contributions.declarative_panels.len() >= 8 {
                return Err(RuntimeError::InvalidArgument(
                    "plugin exceeded maximum of 8 declarative panels".to_string(),
                ));
            }
            self.contributions.declarative_panels.push(panel);
        }
        Ok(())
    }

    /// Reads bounded, redacted terminal scrollback lines (requires `TERMINAL_READ`).
    pub fn terminal_read_scrollback(
        &self,
        req: &ExternalScrollbackRequest,
    ) -> Result<ExternalScrollbackResponse, RuntimeError> {
        self.require_ext(
            ExternalCapabilities::TERMINAL_READ,
            "TERMINAL_READ",
            "terminal_read_scrollback",
        )?;
        let Some(ref term) = self.terminal_bridge else {
            return Err(RuntimeError::TerminalDenied {
                plugin_id: self.plugin_id.clone(),
                reason: "no active terminal bridge attached".to_string(),
            });
        };
        let lines = usize::try_from(req.max_lines)
            .unwrap_or(MAX_TERMINAL_READ_LINES)
            .clamp(1, MAX_TERMINAL_READ_LINES);
        term.read_scrollback(req.session_id.as_deref(), lines)
    }

    /// Sends text to a terminal session (requires `TERMINAL_WRITE`; respects env-isolation!).
    pub fn terminal_write(&self, req: &ExternalTerminalWriteRequest) -> Result<(), RuntimeError> {
        self.require_ext(
            ExternalCapabilities::TERMINAL_WRITE,
            "TERMINAL_WRITE",
            "terminal_write",
        )?;
        if req.text.len() > MAX_TERMINAL_WRITE_BYTES {
            return Err(RuntimeError::InvalidArgument(format!(
                "terminal_write payload exceeds {MAX_TERMINAL_WRITE_BYTES} bytes"
            )));
        }
        let Some(ref term) = self.terminal_bridge else {
            return Err(RuntimeError::TerminalDenied {
                plugin_id: self.plugin_id.clone(),
                reason: "no active terminal bridge attached".to_string(),
            });
        };
        term.write_text(req.session_id.as_deref(), &req.text)
    }

    /// Executes a real, domain-allow-listed HTTPS request (requires `NETWORK_IO`).
    pub fn http_request(
        &self,
        req: &ExternalHttpRequest,
    ) -> Result<ExternalHttpResponse, RuntimeError> {
        self.require_ext(
            ExternalCapabilities::NETWORK_IO,
            "NETWORK_IO",
            "http_request",
        )?;
        execute_sandboxed_http_blocking(
            &self.plugin_id,
            req,
            &self.approved_domains,
            self.allow_loopback_http,
        )
    }

    /// Reads a local file inside canonicalized approved directories (requires `FILESYSTEM_READ`).
    pub fn fs_read_file(&self, path: &str) -> Result<ExternalFsReadResponse, RuntimeError> {
        self.require_ext(
            ExternalCapabilities::FILESYSTEM_READ,
            "FILESYSTEM_READ",
            "fs_read_file",
        )?;
        execute_sandboxed_fs_read(&self.plugin_id, path, &self.approved_paths)
    }

    // --- JSON host import adapters used by `wasmi` host imports ---

    pub fn register_command_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let reg: ExternalCommandRegistration = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("command JSON: {err}")))?;
        self.register_command(reg)
    }

    pub fn register_keybinding_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let reg: ExternalKeybindingRegistration = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("keybinding JSON: {err}")))?;
        self.register_keybinding(reg)
    }

    pub fn set_status_segment_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct Payload {
            id: String,
            text: String,
            #[serde(default)]
            align: Option<String>,
            #[serde(default)]
            tone: Option<String>,
            #[serde(default)]
            icon: Option<String>,
            #[serde(default)]
            tooltip: Option<String>,
            #[serde(default)]
            click_command: Option<String>,
        }
        let p: Payload = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("status_segment JSON: {err}")))?;
        let align = p
            .align
            .as_deref()
            .map_or(ExternalStatusAlign::Left, ExternalStatusAlign::parse);
        let tone = p
            .tone
            .as_deref()
            .map_or(ExternalTone::Neutral, ExternalTone::parse);
        self.set_status_segment_full(StatusSegmentInput {
            id: p.id,
            text: p.text,
            align,
            tone,
            icon: p.icon,
            tooltip: p.tooltip,
            click_command: p.click_command,
        })
    }

    pub fn add_highlight_rule_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct HighlightJson {
            id: String,
            pattern: String,
            #[serde(default)]
            is_regex: bool,
            #[serde(default)]
            case_insensitive: bool,
            #[serde(default)]
            fg: Option<String>,
            #[serde(default)]
            bg: Option<String>,
            #[serde(default)]
            bold: bool,
            #[serde(default)]
            italic: bool,
            #[serde(default)]
            underline: bool,
            #[serde(default = "default_highlight_priority")]
            priority: u16,
        }
        let p: HighlightJson = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("highlight_rule JSON: {err}")))?;
        self.add_highlight_rule(HighlightRuleInput {
            id: p.id,
            pattern: p.pattern,
            is_regex: p.is_regex,
            case_insensitive: p.case_insensitive,
            fg_hex: p.fg,
            bg_hex: p.bg,
            bold: p.bold,
            italic: p.italic,
            underline: p.underline,
            priority: p.priority,
        })
    }

    pub fn register_quick_connect_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct QuickConnectInput {
            id: String,
            title: String,
            #[serde(default)]
            subtitle: String,
            #[serde(default)]
            transport_id: String,
            #[serde(default)]
            badge: Option<String>,
            #[serde(default)]
            payload: serde_json::Value,
        }
        let p: QuickConnectInput = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("quick_connect JSON: {err}")))?;
        self.register_quick_connect(
            &p.id,
            p.title,
            p.subtitle,
            p.transport_id,
            p.badge,
            p.payload,
        )
    }

    pub fn on_session_event_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct SessionEventInput {
            event_name: String,
            handler: String,
        }
        let p: SessionEventInput = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("session_event JSON: {err}")))?;
        self.on_session_event(&p.event_name, p.handler)
    }

    pub fn define_setting_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct SettingInput {
            key: String,
            label: String,
            #[serde(default)]
            description: String,
            #[serde(default)]
            kind: Option<String>,
            #[serde(default)]
            default_value: serde_json::Value,
            #[serde(default)]
            options: Vec<String>,
        }
        let p: SettingInput = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("define_setting JSON: {err}")))?;
        let kind = p
            .kind
            .as_deref()
            .map_or(ExternalSettingKind::String, ExternalSettingKind::parse);
        self.define_setting(
            &p.key,
            p.label,
            p.description,
            kind,
            p.default_value,
            p.options,
        )
    }

    pub fn emit_toast_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct Payload {
            #[serde(default)]
            level: Option<String>,
            #[serde(default)]
            tone: Option<String>,
            #[serde(default)]
            title: Option<String>,
            message: String,
        }
        let p: Payload = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("emit_toast JSON: {err}")))?;
        let tone = p
            .tone
            .as_deref()
            .or(p.level.as_deref())
            .map_or(ExternalTone::Neutral, ExternalTone::parse);
        self.emit_toast(tone, p.title, p.message)
    }

    pub fn set_declarative_panel_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let panel: DeclarativePanel = serde_json::from_str(json).map_err(|err| {
            RuntimeError::InvalidArgument(format!("declarative_panel JSON: {err}"))
        })?;
        self.set_declarative_panel(panel)
    }

    pub fn terminal_read_scrollback_json(&self, json: &str) -> Result<String, RuntimeError> {
        let req: ExternalScrollbackRequest = serde_json::from_str(json).map_err(|err| {
            RuntimeError::InvalidArgument(format!("terminal_read_scrollback JSON: {err}"))
        })?;
        let resp = self.terminal_read_scrollback(&req)?;
        serde_json::to_string(&resp)
            .map_err(|err| RuntimeError::InvalidArgument(format!("scrollback JSON: {err}")))
    }

    pub fn terminal_write_json(&self, json: &str) -> Result<(), RuntimeError> {
        let req: ExternalTerminalWriteRequest = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("terminal_write JSON: {err}")))?;
        self.terminal_write(&req)
    }

    pub fn http_request_json(&self, json: &str) -> Result<String, RuntimeError> {
        let req: ExternalHttpRequest = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("http_request JSON: {err}")))?;
        let resp = self.http_request(&req)?;
        serde_json::to_string(&resp)
            .map_err(|err| RuntimeError::InvalidArgument(format!("http_response JSON: {err}")))
    }

    pub fn fs_read_file_json(&self, json: &str) -> Result<String, RuntimeError> {
        #[derive(Deserialize)]
        struct Req {
            path: String,
        }
        let req: Req = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("fs_read_file JSON: {err}")))?;
        let resp = self.fs_read_file(&req.path)?;
        serde_json::to_string(&resp)
            .map_err(|err| RuntimeError::InvalidArgument(format!("fs_read_file JSON: {err}")))
    }
}
