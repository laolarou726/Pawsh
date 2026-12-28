//! Non-secret configuration schema, provider profiles, shell/OS context enums, and
//! environment tier classification for `pawsh.ai`.
//!
//! **STRICT SECURITY INVARIANT**: [`AiConfig`] NEVER contains API keys or secret tokens.
//! All API keys live exclusively inside the OS Credential Store (`pawsh_ssh::credentials::CredentialStore`).

use crate::mcp::{MAX_MCP_SERVERS, McpServerConfig};
use crate::pricing::{ModelPricing, sanitize_price_table};
use pawsh_core::{EnvironmentVisualStyle, SessionTarget};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default request timeout in seconds for BYOK LLM inference requests.
pub const DEFAULT_TIMEOUT_SECS: u64 = 45;
/// Default max characters of terminal output context attached to Explain & Fix / Summarize requests.
pub const DEFAULT_MAX_OUTPUT_CONTEXT_CHARS: usize = 8_000;
/// Maximum number of user-configured regex entries stored in a redaction list.
pub const MAX_REDACTION_PATTERNS: usize = 64;
/// Maximum byte length of a single user-configured redaction regex pattern.
pub const MAX_REDACTION_PATTERN_LEN: usize = 512;
/// Minimum configurable output token budget per provider profile.
pub const MIN_MAX_TOKENS: u32 = 64;
/// Maximum configurable output token budget per provider profile.
pub const MAX_MAX_TOKENS: u32 = 128_000;
/// Default per-provider output token limit (`max_tokens` / `maxOutputTokens` / `num_predict`).
pub const DEFAULT_MAX_TOKENS: u32 = 2_048;
/// Minimum sampling temperature.
pub const MIN_TEMPERATURE: f32 = 0.0;
/// Maximum sampling temperature for OpenAI, Gemini, OpenAI-Compatible, and Ollama.
pub const MAX_TEMPERATURE: f32 = 2.0;
/// Maximum sampling temperature supported by Anthropic Messages API (`0.0..=1.0`).
pub const ANTHROPIC_MAX_TEMPERATURE: f32 = 1.0;
/// Default sampling temperature tuned for reliable shell command synthesis.
pub const DEFAULT_TEMPERATURE: f32 = 0.2;
/// Default automatic retry attempts on transient HTTP 429 / 5xx / pre-stream network errors.
pub const DEFAULT_MAX_RETRIES: u32 = 3;
/// Upper bound for user-configured automatic retry attempts.
pub const MAX_RETRIES_CAP: u32 = 6;
/// Default maximum step budget per AI Agent Mode run (`1..=30`).
pub const DEFAULT_MAX_AGENT_STEPS: usize = 10;
/// Minimum configurable agent step cap.
pub const MIN_AGENT_STEPS: usize = 1;
/// Maximum configurable agent step cap.
pub const MAX_AGENT_STEPS: usize = 30;
/// Default maximum timeout in seconds per AI Agent planning turn or approved step (`5..=600`).
pub const DEFAULT_MAX_AGENT_TIMEOUT_SECS: u64 = 60;
/// Minimum configurable AI Agent max timeout in seconds.
pub const MIN_AGENT_TIMEOUT_SECS: u64 = 5;
/// Maximum configurable AI Agent max timeout in seconds (10 minutes).
pub const MAX_AGENT_TIMEOUT_SECS: u64 = 600;

const fn default_max_agent_steps() -> usize {
    DEFAULT_MAX_AGENT_STEPS
}

const fn default_max_agent_timeout_secs() -> u64 {
    DEFAULT_MAX_AGENT_TIMEOUT_SECS
}

const fn default_max_tokens() -> u32 {
    DEFAULT_MAX_TOKENS
}

const fn default_temperature() -> f32 {
    DEFAULT_TEMPERATURE
}

const fn default_max_retries() -> u32 {
    DEFAULT_MAX_RETRIES
}

/// Supported BYOK AI provider profiles.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderKind {
    #[default]
    OpenAi,
    Anthropic,
    Gemini,
    OpenAiCompatible,
    Ollama,
}

impl AiProviderKind {
    pub const ALL: [Self; 5] = [
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::OpenAiCompatible,
        Self::Ollama,
    ];

    /// Stable lowercase slug used for config maps and OS keychain account identifiers.
    #[inline]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenAiCompatible => "openai_compatible",
            Self::Ollama => "ollama",
        }
    }

    /// Typed translation key for the provider's display label.
    #[inline]
    pub const fn key(self) -> crate::i18n::AiKey {
        match self {
            Self::OpenAi => crate::i18n::AiKey::ProviderOpenAi,
            Self::Anthropic => crate::i18n::AiKey::ProviderAnthropic,
            Self::Gemini => crate::i18n::AiKey::ProviderGemini,
            Self::OpenAiCompatible => crate::i18n::AiKey::ProviderOpenAiCompatible,
            Self::Ollama => crate::i18n::AiKey::ProviderOllama,
        }
    }

    /// Translation key for the provider's display label.
    #[inline]
    pub const fn label_key(self) -> &'static str {
        self.key().key()
    }

    /// Default endpoint base URL for this provider.
    #[inline]
    pub const fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAi | Self::OpenAiCompatible => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::Ollama => "http://127.0.0.1:11434",
        }
    }

    /// Default model identifier for this provider.
    #[inline]
    pub const fn default_model(self) -> &'static str {
        match self {
            Self::OpenAi | Self::OpenAiCompatible => "gpt-4o-mini",
            Self::Anthropic => "claude-sonnet-4-20250514",
            Self::Gemini => "gemini-2.5-flash",
            Self::Ollama => "llama3.2",
        }
    }

    /// Returns `true` when this provider normally requires an API key in OS Keychain.
    /// Local Ollama requires no API key; OpenAI-Compatible treats keys as optional for local servers.
    #[inline]
    pub const fn requires_api_key(self) -> bool {
        matches!(self, Self::OpenAi | Self::Anthropic | Self::Gemini)
    }

    /// Returns `true` when this provider supports an optional or required API key in OS Keychain.
    #[inline]
    pub const fn supports_api_key(self) -> bool {
        !matches!(self, Self::Ollama)
    }

    /// Maximum sampling temperature permitted by this provider's API.
    #[inline]
    pub const fn max_temperature(self) -> f32 {
        match self {
            Self::Anthropic => ANTHROPIC_MAX_TEMPERATURE,
            Self::OpenAi | Self::Gemini | Self::OpenAiCompatible | Self::Ollama => MAX_TEMPERATURE,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::OpenAi => 0,
            Self::Anthropic => 1,
            Self::Gemini => 2,
            Self::OpenAiCompatible => 3,
            Self::Ollama => 4,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Anthropic,
            2 => Self::Gemini,
            3 => Self::OpenAiCompatible,
            4 => Self::Ollama,
            _ => Self::OpenAi,
        }
    }
}

/// Per-provider non-secret endpoint, model, and generation limit overrides persisted in `config.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderProfileConfig {
    pub base_url: String,
    pub model: String,
    /// Maximum output tokens per response (`64..=128_000`, default `2048`).
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    /// Sampling temperature (`0.0..=2.0`, clamped to `0.0..=1.0` for Anthropic, default `0.2`).
    #[serde(default = "default_temperature")]
    pub temperature: f32,
}

impl Default for ProviderProfileConfig {
    fn default() -> Self {
        Self::for_provider(AiProviderKind::OpenAi)
    }
}

impl ProviderProfileConfig {
    pub fn for_provider(kind: AiProviderKind) -> Self {
        Self {
            base_url: kind.default_base_url().to_string(),
            model: kind.default_model().to_string(),
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: DEFAULT_TEMPERATURE,
        }
    }

    pub fn sanitize_for(&mut self, kind: AiProviderKind) {
        if self.base_url.trim().is_empty() {
            self.base_url = kind.default_base_url().to_string();
        }
        if self.model.trim().is_empty() {
            self.model = kind.default_model().to_string();
        }
        self.max_tokens = self.max_tokens.clamp(MIN_MAX_TOKENS, MAX_MAX_TOKENS);
        let temp = if self.temperature.is_finite() {
            self.temperature
                .clamp(MIN_TEMPERATURE, kind.max_temperature())
        } else {
            DEFAULT_TEMPERATURE
        };
        self.temperature = (temp * 100.0).round() / 100.0;
    }
}

/// Non-secret plugin configuration stored under `[plugins.settings."pawsh.ai"]`.
///
/// Notice that **no API key field exists** anywhere in this struct or its children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// Active selected BYOK provider profile.
    pub provider: AiProviderKind,
    /// Per-provider non-secret URL, model & limit settings keyed by [`AiProviderKind::slug`].
    pub profiles: BTreeMap<String, ProviderProfileConfig>,
    /// HTTP request timeout in seconds (`5..=180`).
    pub timeout_secs: u64,
    /// Maximum automatic retries on transient HTTP 429 / 5xx / pre-stream network errors (`0..=6`).
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    /// Allow non-HTTPS endpoints on non-loopback LAN hosts (loopback is always permitted).
    pub allow_insecure_http: bool,
    /// Require OS biometric/Windows Hello verification when unlocking API keys from Keychain.
    pub require_os_verification: bool,
    /// Include active session CWD in command synthesis context.
    pub include_cwd_context: bool,
    /// Show 1-click "Explain & Fix" pill in status bar after a failed OSC 133 command.
    pub show_failed_command_badge: bool,
    /// Maximum characters of recent terminal output sent for diagnosis or summarization.
    pub max_output_context_chars: usize,
    /// Extra user-defined regex patterns whose matches are redacted before AI requests.
    pub redaction_denylist: Vec<String>,
    /// User-defined regex patterns whose matched spans are exempted from redaction.
    pub redaction_allowlist: Vec<String>,
    /// User-overridable model pricing table (USD per 1M input/output tokens) keyed by model ID.
    #[serde(default)]
    pub model_prices: BTreeMap<String, ModelPricing>,
    /// Maximum steps permitted per AI Agent Mode run (`1..=30`, default `10`).
    #[serde(default = "default_max_agent_steps")]
    pub max_agent_steps: usize,
    /// Maximum timeout in seconds per AI Agent planning turn or approved step (`5..=600`, default `60`).
    #[serde(default = "default_max_agent_timeout_secs")]
    pub max_agent_timeout_secs: u64,
    /// Configured MCP servers (stdio or Streamable HTTP; zero secrets stored here!).
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
}

impl Default for AiConfig {
    fn default() -> Self {
        let mut profiles = BTreeMap::new();
        for kind in AiProviderKind::ALL {
            profiles.insert(
                kind.slug().to_string(),
                ProviderProfileConfig::for_provider(kind),
            );
        }
        Self {
            provider: AiProviderKind::OpenAi,
            profiles,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            max_retries: DEFAULT_MAX_RETRIES,
            allow_insecure_http: false,
            require_os_verification: false,
            include_cwd_context: true,
            show_failed_command_badge: true,
            max_output_context_chars: DEFAULT_MAX_OUTPUT_CONTEXT_CHARS,
            redaction_denylist: Vec::new(),
            redaction_allowlist: Vec::new(),
            model_prices: BTreeMap::new(),
            max_agent_steps: DEFAULT_MAX_AGENT_STEPS,
            max_agent_timeout_secs: DEFAULT_MAX_AGENT_TIMEOUT_SECS,
            mcp_servers: Vec::new(),
        }
    }
}

impl AiConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    pub fn sanitize(&mut self) {
        self.timeout_secs = self.timeout_secs.clamp(5, 180);
        self.max_retries = self.max_retries.clamp(0, MAX_RETRIES_CAP);
        self.max_output_context_chars = self.max_output_context_chars.clamp(512, 32_000);
        for kind in AiProviderKind::ALL {
            let entry = self
                .profiles
                .entry(kind.slug().to_string())
                .or_insert_with(|| ProviderProfileConfig::for_provider(kind));
            entry.sanitize_for(kind);
        }
        sanitize_pattern_list(&mut self.redaction_denylist);
        sanitize_pattern_list(&mut self.redaction_allowlist);
        sanitize_price_table(&mut self.model_prices);
        self.max_agent_steps = self.max_agent_steps.clamp(MIN_AGENT_STEPS, MAX_AGENT_STEPS);
        self.max_agent_timeout_secs = self
            .max_agent_timeout_secs
            .clamp(MIN_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS);
        self.mcp_servers.truncate(MAX_MCP_SERVERS);
        for server in &mut self.mcp_servers {
            server.sanitize();
        }
    }

    /// Builds the active [`pawsh_core::SecretRedactor`] combining built-in secret rules with
    /// user-configured denylist and allowlist regexes.
    ///
    /// Outbound AI redaction is always enabled; users exempt safe false-positive patterns via
    /// [`Self::redaction_allowlist`].
    pub fn build_redactor(&self) -> pawsh_core::SecretRedactor {
        pawsh_core::SecretRedactor::with_lists_lossy(
            true,
            &self.redaction_denylist,
            &self.redaction_allowlist,
        )
    }

    /// Returns the sanitized AI Agent max timeout in seconds (`MIN_AGENT_TIMEOUT_SECS..=MAX_AGENT_TIMEOUT_SECS`).
    #[inline]
    pub fn effective_max_agent_timeout_secs(&self) -> u64 {
        self.max_agent_timeout_secs
            .clamp(MIN_AGENT_TIMEOUT_SECS, MAX_AGENT_TIMEOUT_SECS)
    }

    /// Returns the sanitized AI Agent max timeout as a [`std::time::Duration`].
    #[inline]
    pub fn max_agent_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.effective_max_agent_timeout_secs())
    }

    /// Returns the active provider's non-secret profile (`base_url` and `model`).
    pub fn active_profile(&self) -> ProviderProfileConfig {
        self.profile_for(self.provider)
    }

    pub fn profile_for(&self, kind: AiProviderKind) -> ProviderProfileConfig {
        self.profiles
            .get(kind.slug())
            .cloned()
            .unwrap_or_else(|| ProviderProfileConfig::for_provider(kind))
    }

    pub fn profile_mut(&mut self, kind: AiProviderKind) -> &mut ProviderProfileConfig {
        self.profiles
            .entry(kind.slug().to_string())
            .or_insert_with(|| ProviderProfileConfig::for_provider(kind))
    }
}

fn sanitize_pattern_list(patterns: &mut Vec<String>) {
    let mut cleaned = Vec::with_capacity(patterns.len().min(MAX_REDACTION_PATTERNS));
    for pat in patterns.drain(..) {
        let trimmed = pat.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_REDACTION_PATTERN_LEN {
            continue;
        }
        if !cleaned.iter().any(|existing: &String| existing == trimmed) {
            cleaned.push(trimmed.to_string());
            if cleaned.len() >= MAX_REDACTION_PATTERNS {
                break;
            }
        }
    }
    *patterns = cleaned;
}

/// Active shell dialect passed as context to command synthesis & diagnosis prompts.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellKind {
    Pwsh,
    Bash,
    Zsh,
    Fish,
    Cmd,
    Sh,
    Custom(String),
}

impl ShellKind {
    pub fn as_prompt_str(&self) -> &str {
        match self {
            Self::Pwsh => "pwsh",
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
            Self::Cmd => "cmd",
            Self::Sh => "sh",
            Self::Custom(s) => s.as_str(),
        }
    }

    /// Infers the likely shell dialect from a [`SessionTarget`] or local platform defaults.
    pub fn infer_from_target(target: Option<&SessionTarget>) -> Self {
        if let Some(t) = target {
            if let Some(local_cfg) = t.as_local_config()
                && let Some(prog) = local_cfg.program.as_deref()
            {
                return Self::from_program_name(prog);
            }
            if !t.is_local() {
                // Remote SSH / container sessions default to POSIX bash unless hinted otherwise.
                let lower = t.display_label().to_ascii_lowercase();
                if lower.contains("pwsh") || lower.contains("powershell") {
                    return Self::Pwsh;
                }
                if lower.contains("zsh") {
                    return Self::Zsh;
                }
                if lower.contains("fish") {
                    return Self::Fish;
                }
                return Self::Bash;
            }
            let label = t.display_label();
            let detected = Self::from_program_name(&label);
            if !matches!(detected, Self::Custom(_)) {
                return detected;
            }
        }
        Self::default_for_host_os()
    }

    pub fn from_program_name(program: &str) -> Self {
        let lower = program.to_ascii_lowercase();
        if lower.contains("pwsh") || lower.contains("powershell") {
            Self::Pwsh
        } else if lower.contains("zsh") {
            Self::Zsh
        } else if lower.contains("fish") {
            Self::Fish
        } else if lower.contains("bash") {
            Self::Bash
        } else if lower.contains("cmd.exe") || lower == "cmd" {
            Self::Cmd
        } else if lower.ends_with("/sh") || lower == "sh" || lower.contains("dash") {
            Self::Sh
        } else {
            Self::Custom(program.trim().to_string())
        }
    }

    pub fn default_for_host_os() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Pwsh
        }
        #[cfg(target_os = "macos")]
        {
            Self::Zsh
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Bash
        }
    }
}

/// Target operating system context passed to command synthesis & diagnosis prompts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetOs {
    Windows,
    MacOs,
    Linux,
}

impl TargetOs {
    #[inline]
    pub const fn as_prompt_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Linux => "linux",
        }
    }

    #[inline]
    pub const fn current() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Linux
        }
    }

    /// Infers target OS (remote SSH targets generally run Linux unless local).
    pub fn infer_from_target(target: Option<&SessionTarget>) -> Self {
        if let Some(t) = target
            && !t.is_local()
        {
            return Self::Linux;
        }
        Self::current()
    }
}

/// Environment isolation tier governing safety warnings and elevated confirmation gates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentTier {
    Prod,
    Staging,
    Dev,
    Testing,
    Sandbox,
    #[default]
    Local,
}

impl EnvironmentTier {
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Prod => "PROD",
            Self::Staging => "STAGING",
            Self::Dev => "DEV",
            Self::Testing => "TESTING",
            Self::Sandbox => "SANDBOX",
            Self::Local => "LOCAL",
        }
    }

    /// Returns `true` for elevated environments (`PROD` and `STAGING`) that trigger prominent
    /// warning banners and mandatory explicit confirmation before inserting or running commands.
    #[inline]
    pub const fn is_elevated(self) -> bool {
        matches!(self, Self::Prod | Self::Staging)
    }

    #[inline]
    pub const fn is_prod(self) -> bool {
        matches!(self, Self::Prod)
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "prod" | "production" | "prd" => Self::Prod,
            "staging" | "stage" | "stg" => Self::Staging,
            "dev" | "development" => Self::Dev,
            "testing" | "test" | "qa" => Self::Testing,
            "sandbox" | "sbx" | "lab" => Self::Sandbox,
            _ => Self::Local,
        }
    }

    /// Resolves the active session's [`EnvironmentTier`] from [`EnvironmentVisualStyle`] or
    /// [`SessionTarget::env_tag`].
    pub fn resolve(
        env_style: Option<&EnvironmentVisualStyle>,
        target: Option<&SessionTarget>,
    ) -> Self {
        if let Some(style) = env_style {
            let from_id = Self::from_tag(&style.id);
            if from_id != Self::Local {
                return from_id;
            }
            if style.require_broadcast_confirm {
                return Self::Prod;
            }
        }
        if let Some(t) = target
            && let Some(tag) = t.env_tag.as_deref()
        {
            return Self::from_tag(tag);
        }
        Self::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_never_serializes_any_api_key_or_secret_field_to_json_or_toml() {
        let cfg = AiConfig::default();
        let json = serde_json::to_string(&cfg).expect("serialize json");
        let toml_str = toml::to_string(&cfg).expect("serialize toml");

        for serialized in [&json, &toml_str] {
            let lower = serialized.to_ascii_lowercase();
            assert!(!lower.contains("api_key"));
            assert!(!lower.contains("secret"));
            assert!(!lower.contains("password"));
            assert!(!lower.replace("max_tokens", "").contains("token"));
            assert!(!lower.contains("bearer"));
        }

        let roundtrip = AiConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(roundtrip, cfg);
    }

    #[test]
    fn limits_temperature_retries_and_model_prices_are_backward_compatible_and_clamped() {
        // Legacy TOML from v1.9.0 without max_tokens, temperature, max_retries, or model_prices
        let legacy: toml::Value = toml::from_str(
            r#"
            provider = "anthropic"
            [profiles.anthropic]
            base_url = "https://api.anthropic.com"
            model = "claude-sonnet-4-20250514"
            "#,
        )
        .expect("parse legacy v1.9 toml");
        let parsed = AiConfig::from_toml(Some(&legacy));
        assert_eq!(parsed.provider, AiProviderKind::Anthropic);
        assert_eq!(parsed.max_retries, DEFAULT_MAX_RETRIES);
        assert!(parsed.model_prices.is_empty());
        let ant = parsed.profile_for(AiProviderKind::Anthropic);
        assert_eq!(ant.max_tokens, DEFAULT_MAX_TOKENS);
        assert!((ant.temperature - DEFAULT_TEMPERATURE).abs() < 1e-6);

        // Out-of-bounds values clamp cleanly per provider
        let mut dirty = AiConfig {
            max_retries: 99,
            ..AiConfig::default()
        };
        dirty.profile_mut(AiProviderKind::Anthropic).max_tokens = 12;
        dirty.profile_mut(AiProviderKind::Anthropic).temperature = 1.9;
        dirty.profile_mut(AiProviderKind::OpenAi).max_tokens = 999_999;
        dirty.profile_mut(AiProviderKind::OpenAi).temperature = f32::NAN;
        dirty.model_prices.insert(
            "  My-Model  ".to_string(),
            ModelPricing::new(-5.0, 25_000.0),
        );
        dirty.sanitize();

        assert_eq!(dirty.max_retries, MAX_RETRIES_CAP);
        assert_eq!(
            dirty.profile_for(AiProviderKind::Anthropic).max_tokens,
            MIN_MAX_TOKENS
        );
        assert!(
            (dirty.profile_for(AiProviderKind::Anthropic).temperature - ANTHROPIC_MAX_TEMPERATURE)
                .abs()
                < 1e-6
        );
        assert_eq!(
            dirty.profile_for(AiProviderKind::OpenAi).max_tokens,
            MAX_MAX_TOKENS
        );
        assert!(
            (dirty.profile_for(AiProviderKind::OpenAi).temperature - DEFAULT_TEMPERATURE).abs()
                < 1e-6
        );
        let cleaned_price = dirty.model_prices.get("my-model").expect("normalized key");
        assert!((cleaned_price.input_per_million - 0.0).abs() < 1e-9);
        assert!(
            (cleaned_price.output_per_million - crate::pricing::MAX_PRICE_PER_MILLION_USD).abs()
                < 1e-9
        );

        let rt = AiConfig::from_toml(Some(&dirty.to_toml()));
        assert_eq!(rt, dirty);
    }

    #[test]
    fn provider_defaults_and_ollama_no_key_policy() {
        assert!(AiProviderKind::OpenAi.requires_api_key());
        assert!(AiProviderKind::Anthropic.requires_api_key());
        assert!(AiProviderKind::Gemini.requires_api_key());
        assert!(!AiProviderKind::OpenAiCompatible.requires_api_key());
        assert!(AiProviderKind::OpenAiCompatible.supports_api_key());
        assert!(!AiProviderKind::Ollama.requires_api_key());
        assert!(!AiProviderKind::Ollama.supports_api_key());
    }

    #[test]
    fn redaction_lists_roundtrip_sanitize_and_default_cleanly() {
        // Legacy TOML without redaction fields deserializes with empty lists
        let legacy: toml::Value = toml::from_str(
            r#"
            provider = "ollama"
            timeout_secs = 30
            "#,
        )
        .expect("parse legacy toml");
        let parsed = AiConfig::from_toml(Some(&legacy));
        assert_eq!(parsed.provider, AiProviderKind::Ollama);
        assert_eq!(parsed.redaction_denylist, Vec::<String>::new());
        assert_eq!(parsed.redaction_allowlist, Vec::<String>::new());

        let mut cfg = AiConfig {
            redaction_denylist: vec![
                "  CORP_[0-9]+  ".to_string(),
                String::new(),
                "CORP_[0-9]+".to_string(),
            ],
            redaction_allowlist: vec!["AKIAIOSFODNN7EXAMPLE".to_string()],
            ..AiConfig::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.redaction_denylist, vec!["CORP_[0-9]+"]);
        assert_eq!(cfg.redaction_allowlist, vec!["AKIAIOSFODNN7EXAMPLE"]);

        let roundtrip = AiConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(roundtrip.redaction_denylist, cfg.redaction_denylist);
        assert_eq!(roundtrip.redaction_allowlist, cfg.redaction_allowlist);
    }

    #[test]
    fn max_agent_timeout_defaults_backward_compat_roundtrip_and_clamps() {
        // 1. Default value
        let def = AiConfig::default();
        assert_eq!(def.max_agent_timeout_secs, DEFAULT_MAX_AGENT_TIMEOUT_SECS);
        assert_eq!(
            def.effective_max_agent_timeout_secs(),
            DEFAULT_MAX_AGENT_TIMEOUT_SECS
        );
        assert_eq!(
            def.max_agent_timeout(),
            std::time::Duration::from_secs(DEFAULT_MAX_AGENT_TIMEOUT_SECS)
        );

        // 2. Backward compatibility: legacy TOML and JSON omitting max_agent_timeout_secs
        let legacy_toml: toml::Value = toml::from_str(
            r#"
            provider = "open_ai"
            timeout_secs = 30
            max_agent_steps = 8
            "#,
        )
        .expect("parse legacy toml");
        let direct_toml: AiConfig = legacy_toml
            .clone()
            .try_into()
            .expect("legacy toml must deserialize directly without fallback");
        assert_eq!(direct_toml.timeout_secs, 30);
        assert_eq!(direct_toml.max_agent_steps, 8);
        assert_eq!(
            direct_toml.max_agent_timeout_secs,
            DEFAULT_MAX_AGENT_TIMEOUT_SECS
        );
        let parsed_toml = AiConfig::from_toml(Some(&legacy_toml));
        assert_eq!(parsed_toml.provider, AiProviderKind::OpenAi);
        assert_eq!(parsed_toml.timeout_secs, 30);
        assert_eq!(parsed_toml.max_agent_steps, 8);
        assert_eq!(
            parsed_toml.max_agent_timeout_secs,
            DEFAULT_MAX_AGENT_TIMEOUT_SECS
        );

        let parsed_json: AiConfig =
            serde_json::from_str(r#"{"provider":"ollama","timeout_secs":25}"#)
                .expect("parse legacy json");
        assert_eq!(parsed_json.provider, AiProviderKind::Ollama);
        assert_eq!(parsed_json.timeout_secs, 25);
        assert_eq!(
            parsed_json.max_agent_timeout_secs,
            DEFAULT_MAX_AGENT_TIMEOUT_SECS
        );

        // 3. Explicit value roundtrip
        let custom = AiConfig {
            max_agent_timeout_secs: 180,
            ..AiConfig::default()
        };
        let rt = AiConfig::from_toml(Some(&custom.to_toml()));
        assert_eq!(rt.max_agent_timeout_secs, 180);
        assert_eq!(rt.max_agent_timeout(), std::time::Duration::from_secs(180));

        // 4. Below-min clamping (both direct helper and sanitize/from_toml)
        let mut too_low = AiConfig {
            max_agent_timeout_secs: 0,
            ..AiConfig::default()
        };
        assert_eq!(
            too_low.effective_max_agent_timeout_secs(),
            MIN_AGENT_TIMEOUT_SECS
        );
        too_low.sanitize();
        assert_eq!(too_low.max_agent_timeout_secs, MIN_AGENT_TIMEOUT_SECS);

        let low_toml: toml::Value = toml::from_str("max_agent_timeout_secs = 2").expect("low toml");
        assert_eq!(
            AiConfig::from_toml(Some(&low_toml)).max_agent_timeout_secs,
            MIN_AGENT_TIMEOUT_SECS
        );

        // 5. Above-max clamping (both direct helper and sanitize/from_toml)
        let mut too_high = AiConfig {
            max_agent_timeout_secs: u64::MAX,
            ..AiConfig::default()
        };
        assert_eq!(
            too_high.effective_max_agent_timeout_secs(),
            MAX_AGENT_TIMEOUT_SECS
        );
        assert_eq!(
            too_high.max_agent_timeout(),
            std::time::Duration::from_secs(MAX_AGENT_TIMEOUT_SECS)
        );
        too_high.sanitize();
        assert_eq!(too_high.max_agent_timeout_secs, MAX_AGENT_TIMEOUT_SECS);

        let high_toml: toml::Value =
            toml::from_str("max_agent_timeout_secs = 9999").expect("high toml");
        assert_eq!(
            AiConfig::from_toml(Some(&high_toml)).max_agent_timeout_secs,
            MAX_AGENT_TIMEOUT_SECS
        );
    }
}
