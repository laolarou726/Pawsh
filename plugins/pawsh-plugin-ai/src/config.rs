//! Non-secret configuration schema, provider profiles, shell/OS context enums, and
//! environment tier classification for `pawsh.ai`.
//!
//! **STRICT SECURITY INVARIANT**: [`AiConfig`] NEVER contains API keys or secret tokens.
//! All API keys live exclusively inside the OS Credential Store (`pawsh_ssh::credentials::CredentialStore`).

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

/// Per-provider non-secret endpoint & model overrides persisted in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderProfileConfig {
    pub base_url: String,
    pub model: String,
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
        }
    }
}

/// Non-secret plugin configuration stored under `[plugins.settings."pawsh.ai"]`.
///
/// Notice that **no API key field exists** anywhere in this struct or its children.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// Active selected BYOK provider profile.
    pub provider: AiProviderKind,
    /// Per-provider non-secret URL & model settings keyed by [`AiProviderKind::slug`].
    pub profiles: BTreeMap<String, ProviderProfileConfig>,
    /// HTTP request timeout in seconds (`5..=180`).
    pub timeout_secs: u64,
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
            allow_insecure_http: false,
            require_os_verification: false,
            include_cwd_context: true,
            show_failed_command_badge: true,
            max_output_context_chars: DEFAULT_MAX_OUTPUT_CONTEXT_CHARS,
            redaction_denylist: Vec::new(),
            redaction_allowlist: Vec::new(),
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
        self.max_output_context_chars = self.max_output_context_chars.clamp(512, 32_000);
        for kind in AiProviderKind::ALL {
            let entry = self
                .profiles
                .entry(kind.slug().to_string())
                .or_insert_with(|| ProviderProfileConfig::for_provider(kind));
            if entry.base_url.trim().is_empty() {
                entry.base_url = kind.default_base_url().to_string();
            }
            if entry.model.trim().is_empty() {
                entry.model = kind.default_model().to_string();
            }
        }
        sanitize_pattern_list(&mut self.redaction_denylist);
        sanitize_pattern_list(&mut self.redaction_allowlist);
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
            assert!(!lower.contains("token"));
            assert!(!lower.contains("bearer"));
        }

        let roundtrip = AiConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(roundtrip, cfg);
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
}
