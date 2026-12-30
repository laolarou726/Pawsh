//! Plugin manifest, Command Palette registrations, status-bar badge renderer, and Preferences
//! global search index entries for `pawsh.ai`.

use crate::agent::AiAgentKey;
use crate::config::AiConfig;
use crate::context_chips::{CommandBlockRecord, GitStatusState};
use crate::i18n;
use crate::state::{AiCoordinator, AiInputFocus, AiOverlayMode, FailedCommandRecord};
use crate::{
    CAPABILITIES, CMD_AGENT, CMD_CHAT, CMD_EXPLAIN_FAILED_COMMAND, CMD_GENERATE_COMMAND,
    CMD_OPEN_SETTINGS, CMD_SUMMARIZE_OUTPUT, PLUGIN_ID, TAB_AI,
};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HostAction, HostEvent, KeybindingSpec, PluginActivateContext,
    PluginCategory, PluginManifest, PluginResult, SettingsSearchItem,
};
use pawsh_ui::components::Tone;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;
use std::sync::Arc;

/// Returns the static plugin manifest for `pawsh.ai` (disabled by default).
pub fn ai_plugin_manifest() -> PluginManifest {
    PluginManifest {
        id: PluginId::from(PLUGIN_ID),
        name: "AI Terminal Assistant (BYOK)",
        version: env!("CARGO_PKG_VERSION"),
        description: "Optional BYOK AI assistant (OpenAI, Anthropic, Gemini, OpenAI-Compatible, Ollama) with OS Keychain keys and strict never-auto-execute safety.",
        author: "Pawsh",
        category: PluginCategory::Utility,
        capabilities: CAPABILITIES,
        optional_dependencies: &[
            "pawsh.command_blocks",
            "pawsh.env_isolation",
            "pawsh.status_bar",
        ],
        enabled_by_default: false,
    }
}

/// Registers all Command Palette actions and default keybindings for `pawsh.ai`.
pub fn register_ai_commands(ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
    ctx.register_command(
        CommandSpec::new(CMD_CHAT, PLUGIN_ID, "AI: Open Multi-Turn Chat")
            .with_description(
                "Chat interactively with terminal context chips, Markdown code blocks, and encrypted history",
            )
            .with_category("Tools")
            .with_icon(IconName::SquareTerminal.asset_path()),
    )?;

    ctx.register_command(
        CommandSpec::new(CMD_AGENT, PLUGIN_ID, "AI: Open Agent Mode (Approval-Gated)")
            .with_description(
                "Run multi-step shell, file read, and MCP tool workflows with mandatory per-step approval and audit log",
            )
            .with_category("Tools")
            .with_icon(IconName::ShieldCheck.asset_path()),
    )?;

    ctx.register_command(
        CommandSpec::new(
            CMD_GENERATE_COMMAND,
            PLUGIN_ID,
            "AI: Generate Shell Command",
        )
        .with_description(
            "Synthesize a shell command from natural language with active shell/OS/CWD context (never auto-executes)",
        )
        .with_category("Tools")
        .with_icon(IconName::Terminal.asset_path())
        .with_keybinding(KeybindingSpec::new("cmd-alt-i", "ctrl-alt-i"))
        .with_shortcut_hints("⌘⌥I", "Ctrl+Alt+I"),
    )?;
    ctx.register_command(
        CommandSpec::new(
            CMD_EXPLAIN_FAILED_COMMAND,
            PLUGIN_ID,
            "AI: Explain & Fix Last Failed Command",
        )
        .with_description(
            "Diagnose the last failed OSC 133 command block and suggest a preview-only fix command",
        )
        .with_category("Tools")
        .with_icon(IconName::Bug.asset_path())
        .with_keybinding(KeybindingSpec::new("cmd-alt-shift-i", "ctrl-alt-shift-i"))
        .with_shortcut_hints("⌘⌥⇧I", "Ctrl+Alt+Shift+I"),
    )?;
    ctx.register_command(
        CommandSpec::new(
            CMD_SUMMARIZE_OUTPUT,
            PLUGIN_ID,
            "AI: Summarize Terminal Output / Logs",
        )
        .with_description(
            "Summarize selected terminal text or recent output into root causes, metrics, and next steps",
        )
        .with_category("Tools")
        .with_icon(IconName::FileText.asset_path()),
    )?;
    ctx.register_command(
        CommandSpec::new(
            CMD_OPEN_SETTINGS,
            PLUGIN_ID,
            "AI: Open AI Assistant Settings",
        )
        .with_description(
            "Configure BYOK provider profiles, OS Keychain API keys, and safety controls",
        )
        .with_category("Preferences")
        .with_icon(IconName::Settings.asset_path()),
    )?;

    Ok(())
}

/// Renders the optional right-aligned status-bar pill offering one-click "Explain & Fix" when
/// the active terminal session's last OSC 133 command exited non-zero.
pub fn render_failed_command_badge(
    exit_code: i32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let (bg, fg, border) = ct.tone_colors(Tone::Warning);
    let sink_click = Rc::clone(sink);
    div()
        .id("ai-status-explain-failed")
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            sink_click(
                HostAction::InvokeCommand(CommandId::from(CMD_EXPLAIN_FAILED_COMMAND)),
                window,
                cx,
            );
        })
        .child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(fg)
                .whitespace_nowrap()
                .child(view.fmt(i18n::AiKey::failed_badge(exit_code))),
        )
        .into_any_element()
}

/// Builds Preferences global search items for `pawsh.ai` (Provider, Limits, Pricing, Redaction,
/// Agent Mode, Pawsh MCP Server, and External MCP Servers).
pub fn build_settings_search_items(cfg: Option<&AiConfig>) -> Vec<SettingsSearchItem> {
    use crate::settings_tab::{SUB_AGENT_MCP, SUB_LIMITS_PRICING, SUB_PROVIDER, SUB_SAFETY};
    use i18n::AiKey as K;
    let mut items = vec![
        SettingsSearchItem::new(TAB_AI, K::SectionProvider.key())
            .with_anchor(SUB_PROVIDER)
            .with_keywords([
                K::ProviderOpenAi.key(),
                K::ProviderAnthropic.key(),
                K::ProviderGemini.key(),
                K::ProviderOpenAiCompatible.key(),
                K::ProviderOllama.key(),
                "deepseek",
                "openrouter",
                "claude",
                "gpt",
                "llm",
            ]),
        SettingsSearchItem::new(TAB_AI, K::FieldModel.key())
            .with_anchor(SUB_PROVIDER)
            .with_section(K::SectionProvider.key())
            .with_keywords([K::PlaceholderModel.key(), K::ActionFetchModels.key()]),
        SettingsSearchItem::new(TAB_AI, K::FieldMaxTokens.key())
            .with_anchor(SUB_LIMITS_PRICING)
            .with_section(K::SectionLimits.key())
            .with_description(K::DescMaxTokens.key())
            .with_keywords(["max_tokens", "limit", "output", "budget"]),
        SettingsSearchItem::new(TAB_AI, K::FieldTemperature.key())
            .with_anchor(SUB_LIMITS_PRICING)
            .with_section(K::SectionLimits.key())
            .with_keywords(["temperature", "sampling", "creativity"]),
        SettingsSearchItem::new(TAB_AI, K::FieldMaxRetries.key())
            .with_anchor(SUB_LIMITS_PRICING)
            .with_section(K::SectionLimits.key())
            .with_description(K::DescMaxRetries.key())
            .with_keywords(["retry", "429", "5xx", "backoff", "rate limit"]),
        SettingsSearchItem::new(TAB_AI, K::SectionPricing.key())
            .with_anchor(SUB_LIMITS_PRICING)
            .with_description(K::PricingOverview.key())
            .with_keywords(["cost", "price", "usd", "billing", "usage", "token"]),
        SettingsSearchItem::new(TAB_AI, K::FieldBaseUrl.key())
            .with_anchor(SUB_PROVIDER)
            .with_section(K::SectionProvider.key())
            .with_keyword(K::HintOpenAiCompatUrl.key()),
        SettingsSearchItem::new(TAB_AI, K::FieldApiKey.key())
            .with_anchor(SUB_PROVIDER)
            .with_section(K::SectionCredentials.key())
            .with_keywords([K::ActionSetKey.key(), K::ActionTestKey.key(), "token"]),
        SettingsSearchItem::new(TAB_AI, K::ToggleAllowHttp.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionContext.key())
            .with_description(K::ToggleAllowHttpDesc.key()),
        SettingsSearchItem::new(TAB_AI, K::ToggleOsVerify.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionContext.key())
            .with_description(K::ToggleOsVerifyDesc.key()),
        SettingsSearchItem::new(TAB_AI, K::ToggleIncludeCwd.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionContext.key()),
        SettingsSearchItem::new(TAB_AI, K::ToggleFailedBadge.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionContext.key()),
        SettingsSearchItem::new(TAB_AI, K::FieldRedactionDenylist.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionRedaction.key())
            .with_description(K::DescRedactionDenylist.key())
            .with_keywords(["redact", "secret", "denylist", "regex", "mask"]),
        SettingsSearchItem::new(TAB_AI, K::FieldRedactionAllowlist.key())
            .with_anchor(SUB_SAFETY)
            .with_section(K::SectionRedaction.key())
            .with_description(K::DescRedactionAllowlist.key())
            .with_keywords(["redact", "allowlist", "exempt", "regex"]),
        SettingsSearchItem::new(TAB_AI, AiAgentKey::FieldMaxAgentSteps.key())
            .with_anchor(SUB_AGENT_MCP)
            .with_section(AiAgentKey::SectionAgent.key())
            .with_description(AiAgentKey::DescMaxAgentSteps.key())
            .with_keywords(["agent", "steps", "approval", "audit"]),
        SettingsSearchItem::new(TAB_AI, AiAgentKey::FieldMaxAgentTimeout.key())
            .with_anchor(SUB_AGENT_MCP)
            .with_section(AiAgentKey::SectionAgent.key())
            .with_description(AiAgentKey::DescMaxAgentTimeout.key())
            .with_keywords([
                "agent",
                "timeout",
                "max_timeout",
                "seconds",
                "duration",
                "limit",
            ]),
        SettingsSearchItem::new(TAB_AI, AiAgentKey::PawshMcpServerTitle.key())
            .with_anchor(SUB_AGENT_MCP)
            .with_section(AiAgentKey::SectionPawshMcpServer.key())
            .with_description(AiAgentKey::PawshMcpServerDesc.key())
            .with_keywords([
                "pawsh mcp",
                "mcp server",
                "claude",
                "cursor",
                "external agent",
                "bridge",
                "mcp",
            ]),
        SettingsSearchItem::new(TAB_AI, AiAgentKey::SectionMcp.key())
            .with_anchor(SUB_AGENT_MCP)
            .with_description(AiAgentKey::McpOverview.key())
            .with_keywords(["mcp", "stdio", "http", "tools", "json-rpc"]),
    ];
    if let Some(cfg) = cfg {
        let prof = cfg.active_profile();
        if !prof.model.trim().is_empty() {
            items.push(
                SettingsSearchItem::new(TAB_AI, K::FieldModel.key())
                    .with_anchor(SUB_PROVIDER)
                    .with_section(K::SectionProvider.key())
                    .with_keyword(prof.model.clone()),
            );
        }
        if !prof.base_url.trim().is_empty() {
            items.push(
                SettingsSearchItem::new(TAB_AI, K::FieldBaseUrl.key())
                    .with_anchor(SUB_PROVIDER)
                    .with_section(K::SectionProvider.key())
                    .with_keyword(prof.base_url),
            );
        }
    }
    items
}

fn apply_session_cwd_update(
    coordinator: &Arc<AiCoordinator>,
    session_id: SessionId,
    cwd: &str,
    actions: &mut Vec<HostAction>,
) {
    let (is_active_session, refresh_git) = {
        let mut ui = coordinator.ui.write();
        ui.session_cwds.insert(session_id, cwd.to_string());
        let is_active = ui.active_context.session_id == Some(session_id);
        if is_active {
            let cwd_changed = ui.active_context.cwd.as_deref() != Some(cwd);
            ui.active_context.cwd = Some(cwd.to_string());
            if cwd_changed {
                ui.git_status = GitStatusState::Idle;
            }
        }
        (
            is_active,
            is_active && ui.drawer_open && ui.mode == AiOverlayMode::Chat,
        )
    };
    if is_active_session {
        actions.push(HostAction::NotifyPluginUi);
    }
    if refresh_git {
        coordinator.refresh_git_status_async(false);
    }
}

/// Processes domain [`HostEvent`] notifications (OSC 133 command completion, CWD updates,
/// session closure, focus/locale transitions) on [`AiCoordinator`].
pub fn handle_domain_host_event(
    coordinator: &Arc<AiCoordinator>,
    event: &HostEvent,
) -> Vec<HostAction> {
    let mut actions = coordinator.drain_pending_actions();
    match event {
        HostEvent::CommandFinished {
            session_id,
            block_id,
            command,
            exit_code,
            duration_ms,
            cwd,
            ..
        } => {
            let mut should_refresh_git = false;
            {
                let mut ui = coordinator.ui.write();
                let tail = ui.recent_output_for(*session_id);
                let resolved_cwd = cwd
                    .clone()
                    .or_else(|| ui.session_cwds.get(session_id).cloned());
                ui.last_command_blocks.insert(
                    *session_id,
                    CommandBlockRecord {
                        session_id: *session_id,
                        block_id: *block_id,
                        command: command.clone(),
                        exit_code: *exit_code,
                        duration_ms: *duration_ms,
                        cwd: resolved_cwd.clone(),
                        output_tail: tail.clone(),
                    },
                );
                if let Some(code) = exit_code {
                    if *code != 0 {
                        let failed_rec = FailedCommandRecord {
                            session_id: *session_id,
                            block_id: *block_id,
                            command: command.clone(),
                            exit_code: *code,
                            cwd: resolved_cwd,
                            output_tail: tail,
                        };
                        ui.failed_commands.insert(*session_id, failed_rec.clone());
                        ui.record_recent_failed_command(failed_rec);
                        actions.push(HostAction::NotifyPluginUi);
                    } else if ui.failed_commands.remove(session_id).is_some() {
                        actions.push(HostAction::NotifyPluginUi);
                    }
                }
                if ui.drawer_open && ui.mode == AiOverlayMode::Chat {
                    should_refresh_git = true;
                    actions.push(HostAction::NotifyPluginUi);
                }
            }
            if should_refresh_git {
                coordinator.refresh_git_status_async(true);
            }
        }
        HostEvent::CwdChanged { session_id, cwd } => {
            apply_session_cwd_update(coordinator, *session_id, cwd, &mut actions);
        }
        HostEvent::SessionCwdUpdated(upd) => {
            apply_session_cwd_update(coordinator, upd.session_id, &upd.cwd, &mut actions);
        }
        HostEvent::SessionClosed { session_id } => {
            let mut ui = coordinator.ui.write();
            ui.session_cwds.remove(session_id);
            ui.session_output_tails.remove(session_id);
            ui.failed_commands.remove(session_id);
            ui.last_command_blocks.remove(session_id);
            ui.recent_failed_commands.remove(session_id);
            ui.chat.forget_closed_session(*session_id);
        }
        HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
            let mut ui = coordinator.ui.write();
            if matches!(
                ui.inputs.focused,
                Some(
                    AiInputFocus::Prompt
                        | AiInputFocus::OutputText
                        | AiInputFocus::ChatInput
                        | AiInputFocus::ChatRename
                        | AiInputFocus::AgentGoal
                        | AiInputFocus::AgentTypedConfirm
                )
            ) {
                ui.inputs.focused = None;
                actions.push(HostAction::NotifyPluginUi);
            }
        }
        HostEvent::LocaleChanged(_) => {
            actions.push(HostAction::NotifyPluginUi);
        }
        _ => {}
    }
    actions
}
