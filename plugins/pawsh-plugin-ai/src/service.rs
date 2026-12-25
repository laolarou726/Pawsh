//! Public [`AiAssistantService`] registered in `ServiceRegistry` while `pawsh.ai` is enabled.
//!
//! Exposes the three core AI capabilities:
//! 1. Natural-Language-to-Shell Command Synthesis (`synthesize_command`)
//! 2. One-Click "Explain & Fix" on Failed `OSC 133` Command Blocks (`explain_failed_command`)
//! 3. Terminal Output / Log Summarization (`summarize_output`)
//!
//! Strictly obeys the zero-overhead disabled policy and never-auto-execute safety contract.

use crate::config::{AiConfig, AiProviderKind, EnvironmentTier, ShellKind, TargetOs};
use crate::credentials::AiCredentialVault;
use crate::providers::{
    AiError, FailedCommandDiagnosis, OutputSummary, execute_chat_request,
    parse_command_synthesis_reply, parse_explain_fix_reply, parse_output_summary_reply,
};
use crate::safety::AiCommandProposal;
use parking_lot::RwLock;
use pawsh_ssh::credentials::VaultStatus;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Input context for Natural-Language-to-Shell command synthesis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSynthesisRequest {
    pub prompt: String,
    pub shell: ShellKind,
    pub os: TargetOs,
    pub cwd: Option<String>,
    pub env_tier: EnvironmentTier,
}

/// Extended input context for failed OSC 133 command diagnosis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplainFailedRequest {
    pub command: String,
    pub exit_code: i32,
    pub output_tail: String,
    pub env_tier: EnvironmentTier,
    pub shell: ShellKind,
    pub os: TargetOs,
    pub cwd: Option<String>,
}

/// Runtime service backing `pawsh.ai` commands, UI overlay, and cross-plugin integrations.
#[derive(Clone)]
pub struct AiAssistantService {
    active: Arc<RwLock<bool>>,
    config: Arc<RwLock<AiConfig>>,
    vault: AiCredentialVault,
}

impl AiAssistantService {
    pub fn new(
        active: Arc<RwLock<bool>>,
        config: Arc<RwLock<AiConfig>>,
        vault: AiCredentialVault,
    ) -> Self {
        Self {
            active,
            config,
            vault,
        }
    }

    /// Creates a standalone active service instance (ideal for headless tests or direct embedding).
    pub fn standalone(config: AiConfig, vault: AiCredentialVault) -> Self {
        Self {
            active: Arc::new(RwLock::new(true)),
            config: Arc::new(RwLock::new(config)),
            vault,
        }
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        *self.active.read()
    }

    pub fn config_snapshot(&self) -> AiConfig {
        self.config.read().clone()
    }

    #[inline]
    pub fn vault(&self) -> &AiCredentialVault {
        &self.vault
    }

    /// Queries the OS Credential Store status (Windows Hello / Apple Keychain / Secret Service).
    pub async fn vault_status(&self) -> VaultStatus {
        self.vault.probe_status().await
    }

    /// Metadata-only check whether an API key is stored in OS Keychain for `provider`.
    pub async fn has_api_key(&self, provider: AiProviderKind) -> Result<bool, AiError> {
        self.vault
            .has_api_key(provider)
            .await
            .map_err(|e| AiError::Credential(e.to_string()))
    }

    /// Stores an API key securely in the OS Credential Store (zeroizing temporary buffers).
    pub async fn store_api_key(
        &self,
        provider: AiProviderKind,
        api_key: Zeroizing<String>,
    ) -> Result<(), AiError> {
        self.vault
            .store_api_key(provider, api_key)
            .await
            .map_err(|e| AiError::Credential(e.to_string()))
    }

    /// Removes the stored API key for `provider` from the OS Credential Store.
    pub async fn clear_api_key(&self, provider: AiProviderKind) -> Result<(), AiError> {
        self.vault
            .delete_api_key(provider)
            .await
            .map_err(|e| AiError::Credential(e.to_string()))
    }

    /// Capability 1: Natural-Language-to-Shell Command Synthesis.
    ///
    /// Returns a preview-only [`AiCommandProposal`] (`auto_execute() == false`).
    pub async fn synthesize_command(
        &self,
        req: CommandSynthesisRequest,
    ) -> Result<AiCommandProposal, AiError> {
        self.ensure_active()?;
        let prompt_trimmed = req.prompt.trim();
        if prompt_trimmed.is_empty() {
            return Err(AiError::InvalidConfig(
                "describe the command you want to generate".to_string(),
            ));
        }

        let cfg = self.config_snapshot();
        let api_key = self.load_active_key(&cfg).await?;
        let cwd_line = if cfg.include_cwd_context {
            req.cwd.as_deref().unwrap_or("(unknown)")
        } else {
            "(omitted by user privacy setting)"
        };

        let system_prompt = build_synthesis_system_prompt(&req.shell, req.os, req.env_tier);
        let user_prompt = format!(
            "Shell: {}\nOS: {}\nCWD: {}\nEnvironment Tier: {}\nRequest: {}",
            req.shell.as_prompt_str(),
            req.os.as_prompt_str(),
            cwd_line,
            req.env_tier.label(),
            prompt_trimmed
        );

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(operation = "synthesize_command", provider, model = %model, "AI request started");
        let reply =
            execute_chat_request(&cfg, api_key.as_ref(), &system_prompt, &user_prompt)
                .await
                .inspect_err(|err| {
                    tracing::error!(operation = "synthesize_command", provider, %err, "AI request failed");
                })?;
        tracing::info!(
            operation = "synthesize_command",
            provider,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        parse_command_synthesis_reply(&reply, req.env_tier)
    }

    /// Capability 2: One-Click "Explain & Fix" on Failed `OSC 133` Command Blocks.
    pub async fn explain_failed_command(
        &self,
        command: &str,
        exit_code: i32,
        output_tail: &str,
        env_tier: EnvironmentTier,
    ) -> Result<FailedCommandDiagnosis, AiError> {
        self.explain_failed_command_with_context(ExplainFailedRequest {
            command: command.to_string(),
            exit_code,
            output_tail: output_tail.to_string(),
            env_tier,
            shell: ShellKind::default_for_host_os(),
            os: TargetOs::current(),
            cwd: None,
        })
        .await
    }

    /// Capability 2 (full context variant): Diagnoses a failed command block with shell/OS/CWD.
    pub async fn explain_failed_command_with_context(
        &self,
        req: ExplainFailedRequest,
    ) -> Result<FailedCommandDiagnosis, AiError> {
        self.ensure_active()?;
        if req.command.trim().is_empty() {
            return Err(AiError::InvalidConfig(
                "failed command text must not be empty".to_string(),
            ));
        }
        let cfg = self.config_snapshot();
        let api_key = self.load_active_key(&cfg).await?;
        let clipped_tail = clip_tail_chars(&req.output_tail, cfg.max_output_context_chars);
        let cwd_line = if cfg.include_cwd_context {
            req.cwd.as_deref().unwrap_or("(unknown)")
        } else {
            "(omitted)"
        };

        let system_prompt = build_explain_fix_system_prompt(&req.shell, req.os, req.env_tier);
        let user_prompt = format!(
            "Failed Command: {}\nExit Code: {}\nShell: {}\nOS: {}\nCWD: {}\nEnvironment Tier: {}\nRecent Output:\n{}",
            req.command,
            req.exit_code,
            req.shell.as_prompt_str(),
            req.os.as_prompt_str(),
            cwd_line,
            req.env_tier.label(),
            clipped_tail
        );

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(operation = "explain_failed_command", provider, model = %model, exit_code = req.exit_code, "AI request started");
        let reply =
            execute_chat_request(&cfg, api_key.as_ref(), &system_prompt, &user_prompt)
                .await
                .inspect_err(|err| {
                    tracing::error!(operation = "explain_failed_command", provider, %err, "AI request failed");
                })?;
        tracing::info!(
            operation = "explain_failed_command",
            provider,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        parse_explain_fix_reply(&req.command, req.exit_code, &reply, req.env_tier)
    }

    /// Capability 3: Output / Log Summarization.
    pub async fn summarize_output(
        &self,
        output_text: &str,
        context_hint: Option<&str>,
    ) -> Result<OutputSummary, AiError> {
        self.ensure_active()?;
        let trimmed = output_text.trim();
        if trimmed.is_empty() {
            return Err(AiError::InvalidConfig(
                "no terminal output provided to summarize".to_string(),
            ));
        }

        let cfg = self.config_snapshot();
        let api_key = self.load_active_key(&cfg).await?;
        let clipped = clip_tail_chars(trimmed, cfg.max_output_context_chars);

        let system_prompt = "You are a senior systems engineer summarizing terminal output or logs. \
Respond ONLY with valid JSON matching: {\"summary\": string, \"root_causes\": [string], \"key_metrics\": [string], \"next_steps\": [string]}. Keep every item concise and factual.";
        let user_prompt = match context_hint.map(str::trim).filter(|s| !s.is_empty()) {
            Some(ctx) => format!("Context: {ctx}\nTerminal Output:\n{clipped}"),
            None => format!("Terminal Output:\n{clipped}"),
        };

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(operation = "summarize_output", provider, model = %model, input_chars = clipped.len(), "AI request started");
        let reply =
            execute_chat_request(&cfg, api_key.as_ref(), system_prompt, &user_prompt)
                .await
                .inspect_err(|err| {
                    tracing::error!(operation = "summarize_output", provider, %err, "AI request failed");
                })?;
        tracing::info!(
            operation = "summarize_output",
            provider,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        parse_output_summary_reply(&reply)
    }

    /// Runs an explicit connectivity & credential check against the active provider.
    pub async fn test_connection(&self) -> Result<String, AiError> {
        self.ensure_active()?;
        let cfg = self.config_snapshot();
        let api_key = self.load_active_key(&cfg).await?;
        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        tracing::info!(operation = "test_connection", provider, model = %model, "AI connectivity test started");
        let reply = execute_chat_request(
            &cfg,
            api_key.as_ref(),
            "Respond with OK only.",
            "Reply with OK.",
        )
        .await
        .inspect_err(|err| {
            tracing::error!(operation = "test_connection", provider, %err, "AI connectivity test failed");
        })?;
        tracing::info!(
            operation = "test_connection",
            provider,
            "AI connectivity test succeeded"
        );
        let preview: String = reply.chars().take(40).collect();
        Ok(format!(
            "Connected to {} ({}): {}",
            cfg.provider.slug(),
            cfg.active_profile().model,
            preview
        ))
    }

    fn ensure_active(&self) -> Result<(), AiError> {
        if *self.active.read() {
            Ok(())
        } else {
            Err(AiError::PluginDisabled)
        }
    }

    async fn load_active_key(&self, cfg: &AiConfig) -> Result<Option<Zeroizing<String>>, AiError> {
        if !cfg.provider.supports_api_key() {
            return Ok(None);
        }
        self.vault
            .get_api_key(cfg.provider, cfg.require_os_verification)
            .await
            .map_err(|e| AiError::Credential(e.to_string()))
    }
}

fn build_synthesis_system_prompt(
    shell: &ShellKind,
    os: TargetOs,
    env_tier: EnvironmentTier,
) -> String {
    format!(
        "You are Pawsh's terminal command synthesis assistant for shell '{}' on OS '{}' (environment: {}). \
Produce a single safe, idiomatic shell command that directly fulfills the user's request. \
Respond ONLY with valid JSON matching: {{\"command\": string, \"explanation\": string, \"warnings\": [string]}}. \
Do not wrap in prose. Add warnings if the command modifies state or is risky in {}.",
        shell.as_prompt_str(),
        os.as_prompt_str(),
        env_tier.label(),
        env_tier.label()
    )
}

fn build_explain_fix_system_prompt(
    shell: &ShellKind,
    os: TargetOs,
    env_tier: EnvironmentTier,
) -> String {
    format!(
        "You are Pawsh's terminal error diagnosis assistant for shell '{}' on OS '{}' (environment: {}). \
Explain why the command failed and suggest a safe corrective command when appropriate. \
Respond ONLY with valid JSON matching: {{\"diagnosis\": string, \"fix_command\": string | null, \"explanation\": string, \"warnings\": [string]}}.",
        shell.as_prompt_str(),
        os.as_prompt_str(),
        env_tier.label()
    )
}

fn clip_tail_chars(input: &str, max_chars: usize) -> String {
    let total = input.chars().count();
    if total <= max_chars {
        return input.to_string();
    }
    let skip = total - max_chars;
    let tail: String = input.chars().skip(skip).collect();
    format!("...[truncated]...\n{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};

    #[tokio::test]
    async fn disabled_service_rejects_requests_with_zero_network_activity() {
        let store = Arc::new(InMemoryCredentialStore::new());
        let vault = AiCredentialVault::with_store(store as Arc<dyn CredentialStore>);
        let svc = AiAssistantService::new(
            Arc::new(RwLock::new(false)),
            Arc::new(RwLock::new(AiConfig::default())),
            vault,
        );
        let res = svc
            .explain_failed_command("cargo test", 101, "error[E0425]", EnvironmentTier::Dev)
            .await;
        assert_eq!(res, Err(AiError::PluginDisabled));
    }
}
