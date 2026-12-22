//! Sandboxed host API contributions, capability enforcement bridge, and error types shared
//! by both the pure-Rust WASM and Lua plugin runtimes.

use pawsh_core::{I18nRegistry, I18nScopeId, Locale, PluginId, RgbColor, parse_hex_color};
use pawsh_plugin_api::{PluginCapabilities, StatusAlign};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

/// Maximum number of dynamic translation entries accepted in a single `i18n_register` call.
const MAX_DYNAMIC_I18N_ENTRIES_PER_CALL: usize = 1024;

/// Unified runtime error covering manifest validation, capability enforcement, VM traps,
/// resource exhaustion, and lifecycle isolation.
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
        "plugin '{plugin_id}' denied calling '{api}': missing required capability '{capability}'"
    )]
    CapabilityDenied {
        plugin_id: PluginId,
        capability: &'static str,
        api: &'static str,
    },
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

/// Visual tone hint for status segments and toasts emitted by external plugins.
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

/// Status bar segment contributed by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalStatusSegment {
    pub id: String,
    pub owner: PluginId,
    pub text: String,
    pub align: ExternalStatusAlign,
    pub tone: ExternalTone,
    #[serde(default)]
    pub tooltip: Option<String>,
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
    pub toasts: Vec<ExternalToast>,
    pub logs: Vec<ExternalLogEntry>,
}

/// Capability-enforcing host bridge exposed to WASM imports and the Lua `pawsh.*` global table.
pub struct PluginHostBridge {
    plugin_id: PluginId,
    capabilities: PluginCapabilities,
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
            contributions: ExternalPluginContributions::default(),
            event_json: String::new(),
            result_json: None,
            i18n,
            i18n_scope,
            has_registered_i18n: false,
        }
    }

    pub fn plugin_id(&self) -> &PluginId {
        &self.plugin_id
    }

    pub fn capabilities(&self) -> PluginCapabilities {
        self.capabilities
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

    /// Returns the active UI locale BCP-47 tag (`"en"` or `"zh-CN"`).
    pub fn i18n_locale(&self) -> &'static str {
        self.i18n.locale().code()
    }

    /// Looks up `key` in the host [`I18nRegistry`] using `active_locale -> Locale::En -> key` fallback.
    pub fn i18n_t(&self, key: &str) -> String {
        self.i18n.t(key).into_owned()
    }

    /// Looks up `key` and interpolates `{name}` / `{count, plural, ...}` arguments.
    pub fn i18n_t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.i18n.t_args(key, args)
    }

    /// Registers dynamic owned translations for `locale_str` and `namespace` under this plugin's
    /// scoped owner ID (automatically purged on unload, fault, or reload).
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

    /// Parses a JSON payload for `i18n_register` (used by the WASM host import ABI).
    ///
    /// Expected format: `{"locale":"en","namespace":"myplugin","entries":{"k":"v"}}` (also accepts
    /// `"ns"` as an alias for `"namespace"`).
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

    fn require(
        &self,
        cap: PluginCapabilities,
        cap_name: &'static str,
        api: &'static str,
    ) -> Result<(), RuntimeError> {
        if self.capabilities.contains(cap) {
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

    /// Registers a command (requires `COMMANDS`).
    pub fn register_command(
        &mut self,
        reg: ExternalCommandRegistration,
    ) -> Result<(), RuntimeError> {
        self.require(PluginCapabilities::COMMANDS, "COMMANDS", "register_command")?;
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
        self.require(
            PluginCapabilities::KEYBINDINGS,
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

    /// Creates or updates a status bar segment (requires `STATUS_BAR_UI`).
    pub fn set_status_segment(
        &mut self,
        id: &str,
        text: String,
        align: ExternalStatusAlign,
        tone: ExternalTone,
        tooltip: Option<String>,
    ) -> Result<(), RuntimeError> {
        self.require(
            PluginCapabilities::STATUS_BAR_UI,
            "STATUS_BAR_UI",
            "set_status_segment",
        )?;
        if id.trim().is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "set_status_segment requires non-empty `id`".to_string(),
            ));
        }
        let seg = ExternalStatusSegment {
            id: id.to_string(),
            owner: self.plugin_id.clone(),
            text,
            align,
            tone,
            tooltip,
        };
        if let Some(existing) = self
            .contributions
            .status_segments
            .iter_mut()
            .find(|s| s.id == id)
        {
            *existing = seg;
        } else {
            self.contributions.status_segments.push(seg);
        }
        Ok(())
    }

    /// Adds a custom terminal output highlight rule (requires `ROW_HIGHLIGHTER`).
    #[allow(
        clippy::too_many_arguments,
        reason = "host API mirrors flat Lua/WASM highlight rule parameters"
    )]
    pub fn add_highlight_rule(
        &mut self,
        id: &str,
        pattern: String,
        is_regex: bool,
        case_insensitive: bool,
        fg_hex: Option<&str>,
        bg_hex: Option<&str>,
        bold: bool,
        italic: bool,
        underline: bool,
        priority: u16,
    ) -> Result<(), RuntimeError> {
        self.require(
            PluginCapabilities::ROW_HIGHLIGHTER,
            "ROW_HIGHLIGHTER",
            "add_highlight_rule",
        )?;
        if id.trim().is_empty() || pattern.is_empty() {
            return Err(RuntimeError::InvalidArgument(
                "add_highlight_rule requires non-empty `id` and `pattern`".to_string(),
            ));
        }
        if is_regex {
            regex::Regex::new(&pattern).map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid highlight regex '{pattern}': {err}"))
            })?;
        }
        let fg = match fg_hex {
            Some(hex) if !hex.trim().is_empty() => Some(parse_hex_color(hex).map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid fg hex '{hex}': {err}"))
            })?),
            _ => None,
        };
        let bg = match bg_hex {
            Some(hex) if !hex.trim().is_empty() => Some(parse_hex_color(hex).map_err(|err| {
                RuntimeError::InvalidArgument(format!("invalid bg hex '{hex}': {err}"))
            })?),
            _ => None,
        };
        let rule = ExternalHighlightRule {
            id: id.to_string(),
            owner: self.plugin_id.clone(),
            pattern,
            is_regex,
            case_insensitive,
            fg,
            bg,
            bold,
            italic,
            underline,
            priority,
        };
        if let Some(existing) = self
            .contributions
            .highlight_rules
            .iter_mut()
            .find(|r| r.id == id)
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
        self.require(
            PluginCapabilities::QUICK_CONNECT,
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

    /// Subscribes to a session lifecycle event (requires `SESSION_HOOKS`).
    pub fn on_session_event(
        &mut self,
        event_name: &str,
        handler: String,
    ) -> Result<(), RuntimeError> {
        self.require(
            PluginCapabilities::SESSION_HOOKS,
            "SESSION_HOOKS",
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

    /// Defines a typed plugin setting schema (requires `SETTINGS_UI` or `CONFIG_STORAGE`).
    pub fn define_setting(
        &mut self,
        key: &str,
        label: String,
        description: String,
        kind: ExternalSettingKind,
        default_value: serde_json::Value,
        options: Vec<String>,
    ) -> Result<(), RuntimeError> {
        if !self.capabilities.contains(PluginCapabilities::SETTINGS_UI)
            && !self
                .capabilities
                .contains(PluginCapabilities::CONFIG_STORAGE)
        {
            return Err(RuntimeError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "SETTINGS_UI",
                api: "define_setting",
            });
        }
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
        self.require(PluginCapabilities::OVERLAY_UI, "OVERLAY_UI", "emit_toast")?;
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

    /// Parses a JSON string for `register_command` (used by WASM host import ABI).
    pub fn register_command_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let reg: ExternalCommandRegistration = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("command JSON: {err}")))?;
        self.register_command(reg)
    }

    /// Parses a JSON string for `register_keybinding` (used by WASM host import ABI).
    pub fn register_keybinding_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        let reg: ExternalKeybindingRegistration = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("keybinding JSON: {err}")))?;
        self.register_keybinding(reg)
    }

    /// Parses a JSON string for `set_status_segment` (used by WASM host import ABI).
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
            tooltip: Option<String>,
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
        self.set_status_segment(&p.id, p.text, align, tone, p.tooltip)
    }

    /// Parses a JSON string for `add_highlight_rule` (used by WASM host import ABI).
    pub fn add_highlight_rule_json(&mut self, json: &str) -> Result<(), RuntimeError> {
        #[derive(Deserialize)]
        struct HighlightInput {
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
        let p: HighlightInput = serde_json::from_str(json)
            .map_err(|err| RuntimeError::InvalidArgument(format!("highlight_rule JSON: {err}")))?;
        self.add_highlight_rule(
            &p.id,
            p.pattern,
            p.is_regex,
            p.case_insensitive,
            p.fg.as_deref(),
            p.bg.as_deref(),
            p.bold,
            p.italic,
            p.underline,
            p.priority,
        )
    }

    /// Parses a JSON string for `register_quick_connect` (used by WASM host import ABI).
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

    /// Parses a JSON string for `on_session_event` (used by WASM host import ABI).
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

    /// Parses a JSON string for `define_setting` (used by WASM host import ABI).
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

    /// Parses a JSON string for `emit_toast` (used by WASM host import ABI).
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
}
