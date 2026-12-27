//! Public [`AiAssistantService`] registered in `ServiceRegistry` while `pawsh.ai` is enabled.
//!
//! Exposes the three core AI capabilities:
//! 1. Natural-Language-to-Shell Command Synthesis (`synthesize_command`)
//! 2. One-Click "Explain & Fix" on Failed `OSC 133` Command Blocks (`explain_failed_command`)
//! 3. Terminal Output / Log Summarization (`summarize_output`)
//!
//! Every prompt, terminal selection, failed command, working directory, and output tail is
//! scrubbed through Pawsh's shared [`pawsh_core::SecretRedactor`] BEFORE constructing or
//! transmitting any provider HTTP request.

use crate::config::{AiConfig, AiProviderKind, EnvironmentTier, ShellKind, TargetOs};
use crate::credentials::AiCredentialVault;
use crate::models::{ModelInfo, fetch_models};
use crate::providers::{
    AiError, FailedCommandDiagnosis, OutputSummary, PreparedHttpRequest,
    build_chat_request_for_profile, build_streaming_chat_request_for_profile, execute_chat_request,
    parse_command_synthesis_reply, parse_explain_fix_reply, parse_output_summary_reply,
};
use crate::safety::AiCommandProposal;
use crate::streaming::{StreamCancelToken, StreamCompletion, StreamEvent, execute_chat_stream};
use parking_lot::RwLock;
use pawsh_core::{RedactionCategory, RedactionResult};
use pawsh_ssh::credentials::VaultStatus;
use std::collections::BTreeMap;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Input context for Natural-Language-to-Shell command synthesis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSynthesisRequest {
    pub prompt: String,
    pub selection: Option<String>,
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

/// Exact sanitized prompt payload constructed after applying [`pawsh_core::SecretRedactor`].
///
/// Used both to construct outbound provider HTTP requests and to drive the AI overlay's
/// **"Preview what will be sent"** collapsible disclosure and redaction counter badge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RedactedAiPayload {
    pub system_prompt: String,
    pub user_prompt: String,
    pub redacted_count: usize,
    pub categories: BTreeMap<RedactionCategory, usize>,
}

impl RedactedAiPayload {
    #[inline]
    pub fn has_redactions(&self) -> bool {
        self.redacted_count > 0
    }
}

/// Prepares and redacts the exact synthesis payload (prompt, optional terminal selection, and CWD)
/// before constructing any provider request.
pub fn prepare_synthesis_payload(
    cfg: &AiConfig,
    req: &CommandSynthesisRequest,
) -> Result<RedactedAiPayload, AiError> {
    let prompt_trimmed = Zeroizing::new(req.prompt.trim().to_string());
    if prompt_trimmed.is_empty() {
        return Err(AiError::InvalidConfig(
            "describe the command you want to generate".to_string(),
        ));
    }

    let redactor = cfg.build_redactor();
    let mut stats = RedactionResult::default();

    let redacted_prompt = redactor.redact_detailed(&prompt_trimmed);
    stats.merge_stats_from(&redacted_prompt);

    let cwd_line = if cfg.include_cwd_context {
        match req.cwd.as_deref() {
            Some(raw_cwd) if !raw_cwd.trim().is_empty() => {
                let res = redactor.redact_detailed(raw_cwd);
                stats.merge_stats_from(&res);
                res.text
            }
            _ => "(unknown)".to_string(),
        }
    } else {
        "(omitted by user privacy setting)".to_string()
    };

    let selection_block = req
        .selection
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw_sel| {
            let sel_buf = Zeroizing::new(raw_sel.to_string());
            let redacted = redactor.redact_detailed(&sel_buf);
            stats.merge_stats_from(&redacted);
            clip_tail_chars(&redacted.text, cfg.max_output_context_chars)
        });

    let system_prompt = build_synthesis_system_prompt(&req.shell, req.os, req.env_tier);
    let mut user_prompt = format!(
        "Shell: {}\nOS: {}\nCWD: {}\nEnvironment Tier: {}\nRequest: {}",
        req.shell.as_prompt_str(),
        req.os.as_prompt_str(),
        cwd_line,
        req.env_tier.label(),
        redacted_prompt.text
    );
    if let Some(sel) = selection_block {
        user_prompt.push_str("\nSelected Terminal Text:\n");
        user_prompt.push_str(&sel);
    }

    Ok(RedactedAiPayload {
        system_prompt,
        user_prompt,
        redacted_count: stats.redacted_count,
        categories: stats.categories,
    })
}

/// Prepares and redacts the exact failed-command diagnosis payload (command, output tail, and CWD)
/// before constructing any provider request.
///
/// Output tail is redacted BEFORE clipping so multi-line PEM blocks or tokens straddling the clip
/// boundary can never leak raw secret material.
pub fn prepare_explain_failed_payload(
    cfg: &AiConfig,
    req: &ExplainFailedRequest,
) -> Result<(RedactedAiPayload, String), AiError> {
    if req.command.trim().is_empty() {
        return Err(AiError::InvalidConfig(
            "failed command text must not be empty".to_string(),
        ));
    }

    let redactor = cfg.build_redactor();
    let mut stats = RedactionResult::default();

    let raw_cmd = Zeroizing::new(req.command.clone());
    let redacted_cmd = redactor.redact_detailed(&raw_cmd);
    stats.merge_stats_from(&redacted_cmd);

    let raw_tail = Zeroizing::new(req.output_tail.clone());
    let redacted_tail = redactor.redact_detailed(&raw_tail);
    stats.merge_stats_from(&redacted_tail);
    let clipped_tail = clip_tail_chars(&redacted_tail.text, cfg.max_output_context_chars);

    let cwd_line = if cfg.include_cwd_context {
        match req.cwd.as_deref() {
            Some(raw_cwd) if !raw_cwd.trim().is_empty() => {
                let res = redactor.redact_detailed(raw_cwd);
                stats.merge_stats_from(&res);
                res.text
            }
            _ => "(unknown)".to_string(),
        }
    } else {
        "(omitted)".to_string()
    };

    let system_prompt = build_explain_fix_system_prompt(&req.shell, req.os, req.env_tier);
    let user_prompt = format!(
        "Failed Command: {}\nExit Code: {}\nShell: {}\nOS: {}\nCWD: {}\nEnvironment Tier: {}\nRecent Output:\n{}",
        redacted_cmd.text,
        req.exit_code,
        req.shell.as_prompt_str(),
        req.os.as_prompt_str(),
        cwd_line,
        req.env_tier.label(),
        clipped_tail
    );

    Ok((
        RedactedAiPayload {
            system_prompt,
            user_prompt,
            redacted_count: stats.redacted_count,
            categories: stats.categories,
        },
        redacted_cmd.text,
    ))
}

/// Prepares and redacts the exact output/log summarization payload (selected or captured terminal
/// output + optional context hint) before constructing any provider request.
pub fn prepare_summarize_payload(
    cfg: &AiConfig,
    output_text: &str,
    context_hint: Option<&str>,
) -> Result<RedactedAiPayload, AiError> {
    let trimmed = Zeroizing::new(output_text.trim().to_string());
    if trimmed.is_empty() {
        return Err(AiError::InvalidConfig(
            "no terminal output provided to summarize".to_string(),
        ));
    }

    let redactor = cfg.build_redactor();
    let mut stats = RedactionResult::default();

    let redacted_output = redactor.redact_detailed(&trimmed);
    stats.merge_stats_from(&redacted_output);
    let clipped = clip_tail_chars(&redacted_output.text, cfg.max_output_context_chars);

    let system_prompt = "You are a senior systems engineer summarizing terminal output or logs. \
Respond ONLY with valid JSON matching: {\"summary\": string, \"root_causes\": [string], \"key_metrics\": [string], \"next_steps\": [string]}. Keep every item concise and factual."
        .to_string();
    let user_prompt = match context_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw_ctx) => {
            let redacted_ctx = redactor.redact_detailed(raw_ctx);
            stats.merge_stats_from(&redacted_ctx);
            format!(
                "Context: {}\nTerminal Output:\n{}",
                redacted_ctx.text, clipped
            )
        }
        None => format!("Terminal Output:\n{clipped}"),
    };

    Ok(RedactedAiPayload {
        system_prompt,
        user_prompt,
        redacted_count: stats.redacted_count,
        categories: stats.categories,
    })
}

/// Builds the exact provider-specific HTTP request from an already-redacted [`RedactedAiPayload`].
pub fn build_redacted_http_request(
    cfg: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    payload: &RedactedAiPayload,
) -> Result<PreparedHttpRequest, AiError> {
    let profile = cfg.active_profile();
    build_chat_request_for_profile(
        cfg.provider,
        &profile,
        api_key,
        cfg.allow_insecure_http,
        &payload.system_prompt,
        &payload.user_prompt,
    )
}

/// Builds the exact provider-specific streaming HTTP request (`"stream": true` / SSE) from an
/// already-redacted [`RedactedAiPayload`].
pub fn build_redacted_streaming_http_request(
    cfg: &AiConfig,
    api_key: Option<&Zeroizing<String>>,
    payload: &RedactedAiPayload,
) -> Result<PreparedHttpRequest, AiError> {
    let profile = cfg.active_profile();
    build_streaming_chat_request_for_profile(
        cfg.provider,
        &profile,
        api_key,
        cfg.allow_insecure_http,
        &payload.system_prompt,
        &payload.user_prompt,
    )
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
        self.synthesize_command_with_redaction(req)
            .await
            .map(|(proposal, _)| proposal)
    }

    /// Capability 1 variant also returning the exact [`RedactedAiPayload`] sent to the provider.
    pub async fn synthesize_command_with_redaction(
        &self,
        req: CommandSynthesisRequest,
    ) -> Result<(AiCommandProposal, RedactedAiPayload), AiError> {
        let cancel = StreamCancelToken::new();
        let (proposal, _, payload) = self
            .synthesize_command_streaming(req, &cancel, |_| {})
            .await?;
        let proposal = proposal.ok_or(AiError::Cancelled)?;
        Ok((proposal, payload))
    }

    /// Capability 1 streaming variant delivering incremental [`StreamEvent`] chunks while
    /// preserving strict P1.5 redaction, cancellation safety, and never-auto-execute parsing.
    pub async fn synthesize_command_streaming<F>(
        &self,
        req: CommandSynthesisRequest,
        cancel: &StreamCancelToken,
        on_event: F,
    ) -> Result<
        (
            Option<AiCommandProposal>,
            StreamCompletion,
            RedactedAiPayload,
        ),
        AiError,
    >
    where
        F: FnMut(StreamEvent),
    {
        self.ensure_active()?;
        let cfg = self.config_snapshot();
        let payload = prepare_synthesis_payload(&cfg, &req)?;
        let api_key = self.load_active_key(&cfg).await?;

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(
            operation = "synthesize_command",
            provider,
            model = %model,
            streaming = true,
            redacted_count = payload.redacted_count,
            "AI request started"
        );
        let completion = execute_chat_stream(
            &cfg,
            api_key.as_ref(),
            &payload.system_prompt,
            &payload.user_prompt,
            cancel,
            on_event,
        )
        .await
        .inspect_err(|err| {
            tracing::error!(operation = "synthesize_command", provider, %err, "AI request failed");
        })?;
        tracing::info!(
            operation = "synthesize_command",
            provider,
            cancelled = completion.cancelled,
            redacted_count = payload.redacted_count,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        if completion.cancelled {
            return Ok((None, completion, payload));
        }
        let proposal = parse_command_synthesis_reply(&completion.text, req.env_tier)?;
        Ok((Some(proposal), completion, payload))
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
        self.explain_failed_command_with_redaction(req)
            .await
            .map(|(diag, _)| diag)
    }

    /// Capability 2 variant also returning the exact [`RedactedAiPayload`] sent to the provider.
    pub async fn explain_failed_command_with_redaction(
        &self,
        req: ExplainFailedRequest,
    ) -> Result<(FailedCommandDiagnosis, RedactedAiPayload), AiError> {
        let cancel = StreamCancelToken::new();
        let (diag, _, payload) = self
            .explain_failed_command_streaming(req, &cancel, |_| {})
            .await?;
        let diag = diag.ok_or(AiError::Cancelled)?;
        Ok((diag, payload))
    }

    /// Capability 2 streaming variant delivering incremental [`StreamEvent`] chunks.
    pub async fn explain_failed_command_streaming<F>(
        &self,
        req: ExplainFailedRequest,
        cancel: &StreamCancelToken,
        on_event: F,
    ) -> Result<
        (
            Option<FailedCommandDiagnosis>,
            StreamCompletion,
            RedactedAiPayload,
        ),
        AiError,
    >
    where
        F: FnMut(StreamEvent),
    {
        self.ensure_active()?;
        let cfg = self.config_snapshot();
        let (payload, redacted_cmd) = prepare_explain_failed_payload(&cfg, &req)?;
        let api_key = self.load_active_key(&cfg).await?;

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(
            operation = "explain_failed_command",
            provider,
            model = %model,
            streaming = true,
            exit_code = req.exit_code,
            redacted_count = payload.redacted_count,
            "AI request started"
        );
        let completion = execute_chat_stream(
            &cfg,
            api_key.as_ref(),
            &payload.system_prompt,
            &payload.user_prompt,
            cancel,
            on_event,
        )
        .await
        .inspect_err(|err| {
            tracing::error!(operation = "explain_failed_command", provider, %err, "AI request failed");
        })?;
        tracing::info!(
            operation = "explain_failed_command",
            provider,
            cancelled = completion.cancelled,
            redacted_count = payload.redacted_count,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        if completion.cancelled {
            return Ok((None, completion, payload));
        }
        let diag =
            parse_explain_fix_reply(&redacted_cmd, req.exit_code, &completion.text, req.env_tier)?;
        Ok((Some(diag), completion, payload))
    }

    /// Capability 3: Output / Log Summarization.
    pub async fn summarize_output(
        &self,
        output_text: &str,
        context_hint: Option<&str>,
    ) -> Result<OutputSummary, AiError> {
        self.summarize_output_with_redaction(output_text, context_hint)
            .await
            .map(|(summary, _)| summary)
    }

    /// Capability 3 variant also returning the exact [`RedactedAiPayload`] sent to the provider.
    pub async fn summarize_output_with_redaction(
        &self,
        output_text: &str,
        context_hint: Option<&str>,
    ) -> Result<(OutputSummary, RedactedAiPayload), AiError> {
        let cancel = StreamCancelToken::new();
        let (summary, _, payload) = self
            .summarize_output_streaming(output_text, context_hint, &cancel, |_| {})
            .await?;
        let summary = summary.ok_or(AiError::Cancelled)?;
        Ok((summary, payload))
    }

    /// Capability 3 streaming variant delivering incremental [`StreamEvent`] chunks.
    pub async fn summarize_output_streaming<F>(
        &self,
        output_text: &str,
        context_hint: Option<&str>,
        cancel: &StreamCancelToken,
        on_event: F,
    ) -> Result<(Option<OutputSummary>, StreamCompletion, RedactedAiPayload), AiError>
    where
        F: FnMut(StreamEvent),
    {
        self.ensure_active()?;
        let cfg = self.config_snapshot();
        let payload = prepare_summarize_payload(&cfg, output_text, context_hint)?;
        let api_key = self.load_active_key(&cfg).await?;

        let provider = cfg.provider.slug();
        let model = cfg.active_profile().model;
        let started = std::time::Instant::now();
        tracing::info!(
            operation = "summarize_output",
            provider,
            model = %model,
            streaming = true,
            input_chars = payload.user_prompt.len(),
            redacted_count = payload.redacted_count,
            "AI request started"
        );
        let completion = execute_chat_stream(
            &cfg,
            api_key.as_ref(),
            &payload.system_prompt,
            &payload.user_prompt,
            cancel,
            on_event,
        )
        .await
        .inspect_err(|err| {
            tracing::error!(operation = "summarize_output", provider, %err, "AI request failed");
        })?;
        tracing::info!(
            operation = "summarize_output",
            provider,
            cancelled = completion.cancelled,
            redacted_count = payload.redacted_count,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "AI request completed"
        );
        if completion.cancelled {
            return Ok((None, completion, payload));
        }
        let summary = parse_output_summary_reply(&completion.text)?;
        Ok((Some(summary), completion, payload))
    }

    /// Fetches available models from the active provider's model catalog API using OS Keychain
    /// credentials (bounded size, 10s timeout, cancellation-aware).
    pub async fn fetch_available_models(
        &self,
        cancel: &StreamCancelToken,
    ) -> Result<Vec<ModelInfo>, AiError> {
        self.ensure_active()?;
        let cfg = self.config_snapshot();
        let api_key = self.load_active_key(&cfg).await?;
        let provider = cfg.provider.slug();
        tracing::info!(
            operation = "fetch_models",
            provider,
            "AI model list fetch started"
        );
        let models = fetch_models(&cfg, api_key.as_ref(), cancel)
            .await
            .inspect_err(|err| {
                tracing::error!(operation = "fetch_models", provider, %err, "AI model list fetch failed");
            })?;
        tracing::info!(
            operation = "fetch_models",
            provider,
            count = models.len(),
            "AI model list fetch completed"
        );
        Ok(models)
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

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

    #[test]
    fn provider_payloads_redact_all_secret_categories_across_all_providers() {
        let cfg = AiConfig::default();
        let all_secrets_blob = concat!(
            "AWS_KEY=AKIAIOSFODNN7EXAMPLE ",
            "AWS_TEMP=ASIA9876543210FEDCBA ",
            "aws_secret_access_key=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\n",
            "JWT=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U\n",
            "password=SuperSecretPass123! api_key: \"YamlApiKey99\" {\"token\": \"JsonTok88\"}\n",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEASecretPemBody\n-----END RSA PRIVATE KEY-----\n",
            "ghp_1234567890abcdefghij1234567890 github_pat_11AAAAAA0123456789_abcdefghijklmnop\n",
            "xoxb-111111111111-222222222222-abcdefghijklmnop\n",
            "sk-proj-1234567890abcdefghijklmnop sk-ant-api03-1234567890abcdefghijklmnop AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe\n",
            "Authorization: Bearer tok_bearer_live_9876543210\n",
            "Authorization: Basic YWRtaW46c3VwZXJzZWNyZXQ=\n",
            "postgres://admin:DbSecretPass99@db.prod.internal:5432/app"
        );

        let forbidden_substrings = [
            "AKIAIOSFODNN7EXAMPLE",
            "ASIA9876543210FEDCBA",
            "wJalrXUtnFEMI",
            "dozjgNryP4J3jVmNHl0w5N",
            "SuperSecretPass123!",
            "YamlApiKey99",
            "JsonTok88",
            "MIIEpAIBAAKCAQEASecretPemBody",
            "ghp_1234567890abcdefghij1234567890",
            "github_pat_11AAAAAA0123456789",
            "xoxb-111111111111-222222222222",
            "sk-proj-1234567890abcdefghijklmnop",
            "sk-ant-api03-1234567890abcdefghijklmnop",
            "AIzaSyDaGmWKa4JsXZ-HjGw7ISLn_3namBGewQe",
            "tok_bearer_live_9876543210",
            "YWRtaW46c3VwZXJzZWNyZXQ=",
            "DbSecretPass99",
        ];

        // 1. Command synthesis (prompt + terminal selection + CWD)
        let synth = prepare_synthesis_payload(
            &cfg,
            &CommandSynthesisRequest {
                prompt: "debug curl with Authorization: Bearer tok_bearer_live_9876543210"
                    .to_string(),
                selection: Some(all_secrets_blob.to_string()),
                shell: ShellKind::Bash,
                os: TargetOs::Linux,
                cwd: Some("/srv/app/password=CwdSecret77".to_string()),
                env_tier: EnvironmentTier::Prod,
            },
        )
        .expect("prepare synthesis payload");
        assert!(synth.redacted_count >= 17);
        assert!(!synth.user_prompt.contains("CwdSecret77"));

        // Verify the actual outgoing HTTP JSON body (both non-streaming & streaming) for EVERY provider!
        let dummy_key = Zeroizing::new("sk-provider-auth-header-only".to_string());
        for provider in AiProviderKind::ALL {
            let mut p_cfg = cfg.clone();
            p_cfg.provider = provider;
            let key_opt = provider.supports_api_key().then_some(&dummy_key);
            for http_req in [
                build_redacted_http_request(&p_cfg, key_opt, &synth).expect("build provider req"),
                build_redacted_streaming_http_request(&p_cfg, key_opt, &synth)
                    .expect("build streaming provider req"),
            ] {
                let body_str = serde_json::to_string(&http_req.body).expect("serialize body");
                for secret in forbidden_substrings {
                    assert!(
                        !body_str.contains(secret),
                        "provider {} outgoing body leaked secret `{secret}`",
                        provider.slug()
                    );
                }
                assert!(!body_str.contains("CwdSecret77"));
            }
        }

        // 2. Explain & Fix (failed command + output tail)
        let (explain, redacted_cmd) = prepare_explain_failed_payload(
            &cfg,
            &ExplainFailedRequest {
                command: "psql postgres://admin:DbSecretPass99@db.prod.internal:5432/app"
                    .to_string(),
                exit_code: 2,
                output_tail: all_secrets_blob.to_string(),
                env_tier: EnvironmentTier::Prod,
                shell: ShellKind::Bash,
                os: TargetOs::Linux,
                cwd: Some("/srv/app".to_string()),
            },
        )
        .expect("prepare explain payload");
        assert!(!redacted_cmd.contains("DbSecretPass99"));
        assert!(explain.redacted_count >= 18);
        for secret in forbidden_substrings {
            assert!(
                !explain.user_prompt.contains(secret),
                "explain payload leaked `{secret}`"
            );
        }

        // 3. Summarize output
        let summarize =
            prepare_summarize_payload(&cfg, all_secrets_blob, Some("Context token=HintSecret44"))
                .expect("prepare summarize payload");
        assert!(!summarize.user_prompt.contains("HintSecret44"));
        assert!(summarize.redacted_count >= 18);
        for secret in forbidden_substrings {
            assert!(
                !summarize.user_prompt.contains(secret),
                "summarize payload leaked `{secret}`"
            );
        }
    }

    #[test]
    fn allowlist_exemptions_and_denylist_additions_apply_to_ai_payloads() {
        let cfg = AiConfig {
            redaction_denylist: vec![r"ACME_SECRET_[0-9]{6}".to_string()],
            redaction_allowlist: vec![r"AKIAIOSFODNN7EXAMPLE".to_string()],
            ..AiConfig::default()
        };

        let payload = prepare_summarize_payload(
            &cfg,
            "docs=AKIAIOSFODNN7EXAMPLE real=AKIA1111222233334444 corp=ACME_SECRET_987654",
            None,
        )
        .expect("prepare summarize");

        assert!(payload.user_prompt.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!payload.user_prompt.contains("AKIA1111222233334444"));
        assert!(!payload.user_prompt.contains("ACME_SECRET_987654"));
        assert_eq!(payload.redacted_count, 2);
        assert_eq!(payload.categories.get(&RedactionCategory::AwsKey), Some(&1));
        assert_eq!(payload.categories.get(&RedactionCategory::Custom), Some(&1));
    }

    #[tokio::test]
    async fn loopback_wire_payload_redacts_secrets_before_transmitting_to_provider() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 16_384];
            let n = sock.read(&mut buf).await.expect("read request");
            let wire_request = String::from_utf8_lossy(&buf[..n]).into_owned();

            let reply = r#"{"message":{"role":"assistant","content":"{\"diagnosis\":\"Auth failed\",\"fix_command\":\"aws sts get-caller-identity\",\"explanation\":\"Verify IAM identity\",\"warnings\":[]}"}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply.len(),
                reply
            );
            sock.write_all(resp.as_bytes()).await.expect("write resp");
            wire_request
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::Ollama,
            redaction_denylist: vec![r"INTERNAL_KEY_[A-Z0-9]{6}".to_string()],
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::Ollama).base_url = format!("http://{addr}");

        let store = Arc::new(InMemoryCredentialStore::new());
        let vault = AiCredentialVault::with_store(store as Arc<dyn CredentialStore>);
        let svc = AiAssistantService::standalone(cfg, vault);

        let (diag, payload) = svc
            .explain_failed_command_with_redaction(ExplainFailedRequest {
                command: "curl -H 'Authorization: Bearer live_wire_secret_tok' https://api.test"
                    .to_string(),
                exit_code: 22,
                output_tail: "AWS_ACCESS_KEY_ID=AKIA9999888877776666\n\
                              password=WirePassword123\n\
                              token=INTERNAL_KEY_XYZ789\n\
                              -----BEGIN PRIVATE KEY-----\nWIRE_PEM_SECRET\n-----END PRIVATE KEY-----"
                    .to_string(),
                env_tier: EnvironmentTier::Staging,
                shell: ShellKind::Bash,
                os: TargetOs::Linux,
                cwd: Some("/opt/app".to_string()),
            })
            .await
            .expect("explain failed");

        let wire = server.await.expect("server join");

        // Confirm zero raw secrets crossed the TCP wire!
        for raw_secret in [
            "live_wire_secret_tok",
            "AKIA9999888877776666",
            "WirePassword123",
            "INTERNAL_KEY_XYZ789",
            "WIRE_PEM_SECRET",
        ] {
            assert!(
                !wire.contains(raw_secret),
                "TCP wire request leaked `{raw_secret}`"
            );
        }
        assert!(wire.contains("[REDACTED_TOKEN]"));
        assert!(wire.contains("[REDACTED_AWS_KEY]"));
        assert!(wire.contains("[REDACTED_PEM_PRIVATE_KEY]"));
        assert_eq!(payload.redacted_count, 5);
        assert!(!diag.failed_command.contains("live_wire_secret_tok"));
    }
}
