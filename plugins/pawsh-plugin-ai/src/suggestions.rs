//! Clickable empty-state prompt suggestions for the AI side panel (`pawsh.ai`).
//!
//! Displays exactly 3 concise, high-signal prompt cards when the user has not typed anything yet
//! and no conversation/result is active. Clicking any suggestion populates the prompt and starts
//! the AI request immediately while preserving double-click protection, P1.5 secret redaction,
//! missing-API-key feedback, and never-auto-execute safety invariants.

use crate::PLUGIN_ID;
use crate::agent::AgentRunStatus;
use crate::agent::ui::AiAgentSnapshot;
use crate::chat::build_context_snapshot;
use crate::chat_ui::AiChatSnapshot;
use crate::context_chips::{ContextChipKind, ContextSnapshot};
use crate::i18n::AiKey;
use crate::overlay::AiOverlaySnapshot;
use crate::state::{AiCoordinator, AiInputFocus, AiMessage, AiOverlayMode};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_core::I18nSnapshot;
use pawsh_plugin_api::{HostAction, PluginActions};
use pawsh_ui::components::{Badge, ComponentTheme, ControlSize, Tone, TooltipView};
use pawsh_ui::{
    HostActionSink, IconName, MotionPolicy, TextEditState, WorkspaceRenderView, render_icon, ui_rem,
};
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Exact number of suggested prompts shown in an empty AI side panel view.
pub const SUGGESTION_COUNT: usize = 3;

/// Single clickable suggested prompt shown when the user hasn't typed anything yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptSuggestion {
    pub id: &'static str,
    pub icon: IconName,
    pub title: String,
    pub prompt: String,
    /// Optional terminal context chip to attach (with P1.5 redaction) when clicked in Chat mode.
    pub attach_chip: Option<ContextChipKind>,
}

/// Returns `true` when Generate mode should show the 3 empty-state suggested prompts.
#[inline]
#[must_use]
pub fn should_show_generate_suggestions(snap: &AiOverlaySnapshot, show_live_stream: bool) -> bool {
    !snap.busy && !show_live_stream && snap.proposal.is_none() && snap.prompt_text.trim().is_empty()
}

/// Returns `true` when Chat mode should show the 3 empty-state suggested prompts.
#[inline]
#[must_use]
pub fn should_show_chat_suggestions(snap: &AiChatSnapshot, is_streaming_chat: bool) -> bool {
    let has_messages = snap
        .active_conversation
        .as_ref()
        .is_some_and(|conv| !conv.messages.is_empty());
    !snap.busy && !is_streaming_chat && !has_messages && snap.chat_input_text.trim().is_empty()
}

/// Returns `true` when Agent mode should show the 3 empty-state suggested prompts.
#[inline]
#[must_use]
pub fn should_show_agent_suggestions(snap: &AiAgentSnapshot) -> bool {
    !snap.busy
        && snap.run.status == AgentRunStatus::Idle
        && snap.run.steps.is_empty()
        && snap.goal_text.trim().is_empty()
}

/// Builds the 3 localized prompt suggestions for `AiOverlayMode::GenerateCommand`.
#[must_use]
pub fn generate_suggestions(i18n: &I18nSnapshot) -> [PromptSuggestion; SUGGESTION_COUNT] {
    [
        PromptSuggestion {
            id: "generate-port",
            icon: IconName::Activity,
            title: i18n.msg(AiKey::SuggestGeneratePortTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestGeneratePortPrompt).into_owned(),
            attach_chip: None,
        },
        PromptSuggestion {
            id: "generate-files",
            icon: IconName::Folder,
            title: i18n.msg(AiKey::SuggestGenerateFilesTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestGenerateFilesPrompt).into_owned(),
            attach_chip: None,
        },
        PromptSuggestion {
            id: "generate-git",
            icon: IconName::GitBranch,
            title: i18n.msg(AiKey::SuggestGenerateGitTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestGenerateGitPrompt).into_owned(),
            attach_chip: None,
        },
    ]
}

/// Builds the 3 localized prompt suggestions for `AiOverlayMode::Chat`.
///
/// Adapts context-aware suggestions when live terminal errors or local Git status are available,
/// falling back to universally useful terminal prompts on a fresh session.
#[must_use]
pub fn chat_suggestions(
    i18n: &I18nSnapshot,
    context: &ContextSnapshot,
) -> [PromptSuggestion; SUGGESTION_COUNT] {
    let error_or_ssh = if context.is_available(ContextChipKind::RecentErrors) {
        PromptSuggestion {
            id: "chat-error",
            icon: IconName::Bug,
            title: i18n.msg(AiKey::SuggestChatErrorTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestChatErrorPrompt).into_owned(),
            attach_chip: Some(ContextChipKind::RecentErrors),
        }
    } else {
        PromptSuggestion {
            id: "chat-ssh",
            icon: IconName::Bug,
            title: i18n.msg(AiKey::SuggestChatSshTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestChatSshPrompt).into_owned(),
            attach_chip: None,
        }
    };

    let git_or_logs = if context.is_available(ContextChipKind::GitStatus) {
        PromptSuggestion {
            id: "chat-git",
            icon: IconName::GitBranch,
            title: i18n.msg(AiKey::SuggestChatGitTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestChatGitPrompt).into_owned(),
            attach_chip: Some(ContextChipKind::GitStatus),
        }
    } else {
        PromptSuggestion {
            id: "chat-logs",
            icon: IconName::FileText,
            title: i18n.msg(AiKey::SuggestChatLogsTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestChatLogsPrompt).into_owned(),
            attach_chip: None,
        }
    };

    [
        PromptSuggestion {
            id: "chat-port",
            icon: IconName::Terminal,
            title: i18n.msg(AiKey::SuggestChatPortTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestChatPortPrompt).into_owned(),
            attach_chip: None,
        },
        error_or_ssh,
        git_or_logs,
    ]
}

/// Builds the 3 localized prompt suggestions for `AiOverlayMode::Agent`.
#[must_use]
pub fn agent_suggestions(i18n: &I18nSnapshot) -> [PromptSuggestion; SUGGESTION_COUNT] {
    [
        PromptSuggestion {
            id: "agent-project",
            icon: IconName::FileSearch,
            title: i18n.msg(AiKey::SuggestAgentProjectTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestAgentProjectPrompt).into_owned(),
            attach_chip: None,
        },
        PromptSuggestion {
            id: "agent-git",
            icon: IconName::GitBranch,
            title: i18n.msg(AiKey::SuggestAgentGitTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestAgentGitPrompt).into_owned(),
            attach_chip: None,
        },
        PromptSuggestion {
            id: "agent-system",
            icon: IconName::Activity,
            title: i18n.msg(AiKey::SuggestAgentSystemTitle).into_owned(),
            prompt: i18n.msg(AiKey::SuggestAgentSystemPrompt).into_owned(),
            attach_chip: None,
        },
    ]
}

/// Renders the 3 clickable suggested prompt cards matching Pawsh's design language across
/// Dark, Light, High-Contrast themes, Comfortable/Compact density, and 1.0x/1.5x scale.
pub fn render_prompt_suggestions(
    id_prefix: &'static str,
    mode: AiOverlayMode,
    suggestions: &[PromptSuggestion; SUGGESTION_COUNT],
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };
    let rest_border = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let hover_border = if ct.high_contrast {
        ct.accent
    } else {
        ct.border_overlay
    };
    let hover_bg = ct.control_hover;
    let active_bg = ct.control_active;
    let icon_bg = if ct.high_contrast {
        ct.elevated
    } else {
        ct.accent_subtle
    };
    let icon_fg = if ct.high_contrast { ct.text } else { ct.accent };

    let pad_x = m.scale_custom_pad(10.0, 6.0);
    let pad_y = m.scale_custom_pad(8.0, 5.0);
    let list_gap = m.scale_custom_gap(6.0, 4.0);
    let run_tooltip = view.msg(AiKey::SuggestionsTooltipRun);

    let mut container = div()
        .id(SharedString::from(format!("{id_prefix}-section")))
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(list_gap))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_color)
                .child(view.msg(AiKey::SuggestionsHeading)),
        );

    for item in suggestions {
        let click_sink = Rc::clone(sink);
        let msg = AiMessage::RunSuggestedPrompt {
            mode,
            prompt: item.prompt.clone(),
            attach_chip: item.attach_chip,
        };

        let mut title_row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(item.title.clone()),
            );

        if let Some(chip) = item.attach_chip {
            title_row = title_row.child(
                Badge::new(view.msg(chip.label_key()), ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
            );
        }

        title_row = title_row.child(div().flex_shrink_0().child(render_icon(
            IconName::ArrowRight,
            12.0,
            muted_color,
        )));

        let card = div()
            .id(SharedString::from(format!("{id_prefix}-{}", item.id)))
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(pad_x))
            .py(ui_rem(pad_y))
            .rounded(ui_rem(ct.radius_sm))
            .bg(ct.control_bg)
            .border_1()
            .border_color(rest_border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(move |s| s.bg(active_bg))
            .tooltip(TooltipView::for_text(run_tooltip.clone(), ct, motion))
            .on_click(move |_, window, cx| {
                click_sink(ACTIONS.message(msg.clone()), window, cx);
            })
            .flex()
            .items_start()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .w(ui_rem(22.0))
                    .h(ui_rem(22.0))
                    .rounded(ui_rem(ct.radius_xs))
                    .bg(icon_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(render_icon(item.icon, 13.0, icon_fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(2.0))
                    .child(title_row)
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .text_color(muted_color)
                            .child(item.prompt.clone()),
                    ),
            );

        container = container.child(card);
    }

    container.into_any_element()
}

impl AiCoordinator {
    /// Populates the active mode's prompt with a clicked suggestion and starts the AI request
    /// immediately without requiring a second click on Send/Generate/Start.
    ///
    /// Ignores clicks while a stream or agent run is already active (preventing double-clicks)
    /// and delegates to the standard submission flows so P1.5 secret redaction, missing-API-key
    /// errors, cancellation, and never-auto-execute safety rules behave identically to manual sends.
    pub fn run_suggested_prompt_async(
        self: &Arc<Self>,
        mode: AiOverlayMode,
        raw_prompt: &str,
        attach_chip: Option<ContextChipKind>,
    ) -> Vec<HostAction> {
        let prompt = raw_prompt.trim();
        if prompt.is_empty() {
            return Vec::new();
        }

        {
            let mut ui = self.ui.write();
            if ui.busy || ui.agent.status.is_active() {
                return Vec::new();
            }
            ui.mode = mode;
            ui.feedback = None;
            ui.clear_proposal_confirmations();
            match mode {
                AiOverlayMode::GenerateCommand => {
                    ui.inputs.prompt = TextEditState::new(prompt.to_string());
                    ui.inputs.focused = Some(AiInputFocus::Prompt);
                }
                AiOverlayMode::Chat => {
                    if let Some(chip) = attach_chip
                        && build_context_snapshot(&ui).is_available(chip)
                    {
                        ui.context_chips.enabled.insert(chip);
                    }
                    ui.inputs.chat_input = TextEditState::new(prompt.to_string());
                    ui.inputs.focused = Some(AiInputFocus::ChatInput);
                }
                AiOverlayMode::Agent => {
                    ui.inputs.agent_goal = TextEditState::new(prompt.to_string());
                    ui.inputs.focused = Some(AiInputFocus::AgentGoal);
                }
                AiOverlayMode::ExplainFailed | AiOverlayMode::SummarizeOutput => {
                    return Vec::new();
                }
            }
        }

        match mode {
            AiOverlayMode::GenerateCommand => self.submit_generate_async(),
            AiOverlayMode::Chat => self.submit_chat_async(),
            AiOverlayMode::Agent => self.start_agent_run_async(),
            AiOverlayMode::ExplainFailed | AiOverlayMode::SummarizeOutput => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChatConversation, ChatScope, ChatTurn};
    use crate::config::{AiConfig, AiProviderKind, EnvironmentTier};
    use crate::context_chips::{GitStatusInfo, GitStatusState};
    use crate::credentials::AiCredentialVault;
    use crate::i18n;
    use crate::providers::ChatRole;
    use crate::safety::AiCommandProposal;
    use crate::service::AiAssistantService;
    use crate::state::{AiFeedback, AiUiState, FailedCommandRecord};
    use crate::{AiUiPlugin, PLUGIN_ID};
    use parking_lot::RwLock;
    use pawsh_core::{I18nRegistry, Locale, PluginId, SessionId};
    use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
    use std::time::Duration;

    fn make_i18n_snapshot(locale: Locale) -> Arc<I18nSnapshot> {
        let reg = I18nRegistry::new();
        reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        reg.set_locale(locale);
        reg.snapshot()
    }

    fn make_test_harness(cfg: AiConfig) -> (Arc<AiCoordinator>, AiUiPlugin) {
        let active = Arc::new(RwLock::new(true));
        let config = Arc::new(RwLock::new(cfg));
        let store = Arc::new(InMemoryCredentialStore::new());
        let service = Arc::new(AiAssistantService::new(
            Arc::clone(&active),
            Arc::clone(&config),
            AiCredentialVault::with_store(store as Arc<dyn CredentialStore>),
        ));
        let coordinator = Arc::new(AiCoordinator::new(service, active, config));
        let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));
        (coordinator, ui_plugin)
    }

    #[test]
    fn all_modes_expose_exactly_three_non_empty_bilingual_suggestions() {
        for locale in [Locale::En, Locale::ZhCn] {
            let snap = make_i18n_snapshot(locale);
            let gen_items = generate_suggestions(&snap);
            assert_eq!(gen_items.len(), 3);
            for item in &gen_items {
                assert_ne!(item.title.trim(), "");
                assert_ne!(item.prompt.trim(), "");
                assert_eq!(item.attach_chip, None);
            }

            // Fresh session chat suggestions (no errors, no git)
            let empty_ctx = ContextSnapshot::default();
            let chat_fresh = chat_suggestions(&snap, &empty_ctx);
            assert_eq!(chat_fresh.len(), 3);
            for item in &chat_fresh {
                assert_ne!(item.title.trim(), "");
                assert_ne!(item.prompt.trim(), "");
                assert_eq!(item.attach_chip, None);
            }

            // Context-aware chat suggestions when errors & Git status exist
            let sid = SessionId::new();
            let rich_ctx = ContextSnapshot {
                recent_errors: vec![FailedCommandRecord {
                    session_id: sid,
                    block_id: 1,
                    command: "cargo test".to_string(),
                    exit_code: 101,
                    cwd: Some("/repo".to_string()),
                    output_tail: "error[E0425]".to_string(),
                }],
                git_status: GitStatusState::Ready(GitStatusInfo {
                    cwd: "/repo".to_string(),
                    branch: "main".to_string(),
                    ahead: 0,
                    behind: 0,
                    staged: 1,
                    modified: 1,
                    untracked: 0,
                    changed_files: vec!["M  src/lib.rs".to_string()],
                }),
                ..ContextSnapshot::default()
            };
            let chat_rich = chat_suggestions(&snap, &rich_ctx);
            assert_eq!(chat_rich.len(), 3);
            assert_eq!(chat_rich[0].attach_chip, None);
            assert_eq!(
                chat_rich[1].attach_chip,
                Some(ContextChipKind::RecentErrors)
            );
            assert_eq!(chat_rich[2].attach_chip, Some(ContextChipKind::GitStatus));
            assert_ne!(chat_rich[1].prompt, chat_fresh[1].prompt);
            assert_ne!(chat_rich[2].prompt, chat_fresh[2].prompt);

            let agent_items = agent_suggestions(&snap);
            assert_eq!(agent_items.len(), 3);
            for item in &agent_items {
                assert_ne!(item.title.trim(), "");
                assert_ne!(item.prompt.trim(), "");
            }
        }

        // Verify EN and zh-CN produce distinct localized strings
        let en = make_i18n_snapshot(Locale::En);
        let zh = make_i18n_snapshot(Locale::ZhCn);
        assert_ne!(
            generate_suggestions(&en)[0].prompt,
            generate_suggestions(&zh)[0].prompt
        );
        assert_ne!(
            chat_suggestions(&en, &ContextSnapshot::default())[0].prompt,
            chat_suggestions(&zh, &ContextSnapshot::default())[0].prompt
        );
        assert_ne!(
            agent_suggestions(&en)[0].prompt,
            agent_suggestions(&zh)[0].prompt
        );
    }

    #[test]
    fn visibility_predicates_hide_suggestions_on_typing_messages_results_or_busy() {
        let cfg = AiConfig::default();

        // 1. Generate mode
        let mut ui = AiUiState {
            mode: AiOverlayMode::GenerateCommand,
            ..AiUiState::default()
        };
        let snap = AiOverlaySnapshot::capture(&cfg, &ui);
        assert!(should_show_generate_suggestions(&snap, false));
        assert!(!should_show_generate_suggestions(&snap, true));

        ui.inputs.prompt = TextEditState::new("ls".to_string());
        assert!(!should_show_generate_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &ui),
            false
        ));

        ui.inputs.prompt = TextEditState::default();
        ui.proposal = Some(AiCommandProposal::new(
            "ls -la",
            "List files",
            Vec::new(),
            EnvironmentTier::Local,
        ));
        assert!(!should_show_generate_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &ui),
            false
        ));

        ui.proposal = None;
        ui.busy = true;
        assert!(!should_show_generate_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &ui),
            false
        ));

        // 2. Chat mode
        let mut chat_ui = AiUiState {
            mode: AiOverlayMode::Chat,
            ..AiUiState::default()
        };
        let snap = AiOverlaySnapshot::capture(&cfg, &chat_ui);
        assert!(should_show_chat_suggestions(&snap.chat, false));
        assert!(!should_show_chat_suggestions(&snap.chat, true));

        chat_ui.inputs.chat_input = TextEditState::new("hello".to_string());
        assert!(!should_show_chat_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &chat_ui).chat,
            false
        ));

        chat_ui.inputs.chat_input = TextEditState::default();
        let mut conv = ChatConversation::new("Active chat", ChatScope::Workspace);
        conv.push_turn(ChatTurn::user("hi".to_string(), None, Vec::new()));
        let cid = conv.id.clone();
        chat_ui.chat.conversations.push(conv);
        chat_ui.chat.active_workspace_id = Some(cid);
        assert!(!should_show_chat_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &chat_ui).chat,
            false
        ));

        // 3. Agent mode
        let mut agent_ui = AiUiState {
            mode: AiOverlayMode::Agent,
            ..AiUiState::default()
        };
        assert!(should_show_agent_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &agent_ui).agent
        ));

        agent_ui.inputs.agent_goal = TextEditState::new("check disk".to_string());
        assert!(!should_show_agent_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &agent_ui).agent
        ));

        agent_ui.inputs.agent_goal = TextEditState::default();
        agent_ui.busy = true;
        assert!(!should_show_agent_suggestions(
            &AiOverlaySnapshot::capture(&cfg, &agent_ui).agent
        ));
    }

    #[tokio::test]
    async fn clicking_chat_suggestion_submits_immediately_attaches_chip_and_blocks_double_click() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let request_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let req_count_srv = Arc::clone(&request_count);

        let server = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                req_count_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16_384];
                    let _ = sock.read(&mut buf).await;
                    let body = concat!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Use `lsof -i :8080` to inspect the port.\"}}]}\n\n",
                        "data: [DONE]\n\n"
                    );
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let _ = sock.write_all(body.as_bytes()).await;
                });
            }
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let (coord, ui_plugin) = make_test_harness(cfg);
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());

        let sid = SessionId::new();
        {
            let mut ui = coord.ui.write();
            ui.active_context.session_id = Some(sid);
            ui.record_recent_failed_command(FailedCommandRecord {
                session_id: sid,
                block_id: 3,
                command: "cargo check".to_string(),
                exit_code: 101,
                cwd: Some("/workspace".to_string()),
                output_tail: "error: missing semicolon".to_string(),
            });
        }

        // First click starts streaming immediately and attaches available RecentErrors chip.
        let actions = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::Chat,
            prompt: "Analyze the recent terminal error and suggest a safe fix.".to_string(),
            attach_chip: Some(ContextChipKind::RecentErrors),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert!(coord.ui.read().busy);
        assert!(coord.has_active_stream_handle());
        assert!(
            coord
                .ui
                .read()
                .context_chips
                .is_enabled(ContextChipKind::RecentErrors)
        );

        // Rapid second click while busy MUST be ignored (no duplicate user turn or second HTTP call).
        let dup_actions = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::Chat,
            prompt: "Second accidental click".to_string(),
            attach_chip: None,
        });
        assert!(dup_actions.is_empty());

        for _ in 0..80 {
            if !coord.ui.read().busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let ui = coord.ui.read();
        let conv = ui
            .chat
            .active_conversation(Some(sid))
            .expect("conversation created automatically");
        assert_eq!(conv.messages.len(), 2);
        assert_eq!(conv.messages[0].role, ChatRole::User);
        assert_eq!(
            conv.messages[0].content,
            "Analyze the recent terminal error and suggest a safe fix."
        );
        assert!(
            conv.messages[0]
                .attached_context
                .as_deref()
                .is_some_and(|ctx| ctx.contains("cargo check"))
        );
        assert_eq!(conv.messages[1].role, ChatRole::Assistant);
        assert!(conv.messages[1].content.contains("lsof -i :8080"));
        assert_eq!(request_count.load(std::sync::atomic::Ordering::SeqCst), 1);

        server.abort();
    }

    #[tokio::test]
    async fn clicking_generate_suggestion_populates_prompt_and_starts_synthesis_immediately() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16_384];
                let _ = sock.read(&mut buf).await;
                let payload = r#"{"choices":[{"delta":{"content":"{\"command\":\"lsof -i :8080\",\"explanation\":\"Inspect port 8080\",\"warnings\":[]}"}}]}"#;
                let body = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {payload}\n\ndata: [DONE]\n\n"
                );
                let _ = sock.write_all(body.as_bytes()).await;
            }
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let (coord, ui_plugin) = make_test_harness(cfg);
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());

        let _ = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::GenerateCommand,
            prompt: "Find which process is listening on port 8080".to_string(),
            attach_chip: None,
        });
        assert_eq!(
            coord.ui.read().inputs.prompt.text(),
            "Find which process is listening on port 8080"
        );
        assert!(coord.ui.read().busy);

        for _ in 0..80 {
            if !coord.ui.read().busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let ui = coord.ui.read();
        let proposal = ui
            .proposal
            .as_ref()
            .expect("proposal generated automatically");
        assert_eq!(proposal.command, "lsof -i :8080");
        assert!(!proposal.auto_execute());

        server.abort();
    }

    #[tokio::test]
    async fn clicking_suggestion_without_api_key_surfaces_same_helpful_error_as_manual_submit() {
        // Default AiConfig uses OpenAI, which requires an API key in OS Keychain.
        let (coord, ui_plugin) = make_test_harness(AiConfig::default());
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());

        let _ = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::GenerateCommand,
            prompt: "List the 10 largest files in the current directory".to_string(),
            attach_chip: None,
        });

        for _ in 0..60 {
            if !coord.ui.read().busy {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        let ui = coord.ui.read();
        assert!(!ui.busy);
        assert_eq!(
            ui.inputs.prompt.text(),
            "List the 10 largest files in the current directory"
        );
        match ui.feedback.as_ref() {
            Some(AiFeedback::Error(msg)) => {
                assert!(
                    msg.to_ascii_lowercase().contains("api key"),
                    "expected helpful missing API key feedback, got: {msg}"
                );
            }
            other => panic!("expected MissingApiKey error feedback, got: {other:?}"),
        }
    }

    #[tokio::test]
    async fn clicking_agent_suggestion_starts_planning_and_blocks_while_agent_active() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16_384];
                let _ = sock.read(&mut buf).await;
                let payload = r#"{"choices":[{"delta":{"content":"{\"plan\":[\"List directory\"],\"action\":\"run_command\",\"command\":\"ls -la\",\"rationale\":\"Inspect layout\"}"}}]}"#;
                let body = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {payload}\n\ndata: [DONE]\n\n"
                );
                let _ = sock.write_all(body.as_bytes()).await;
            }
        });

        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let (coord, ui_plugin) = make_test_harness(cfg);
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());

        let _ = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::Agent,
            prompt: "Inspect the current directory structure and summarize the key config files"
                .to_string(),
            attach_chip: None,
        });
        assert_eq!(
            coord.ui.read().inputs.agent_goal.text(),
            "Inspect the current directory structure and summarize the key config files"
        );
        assert!(coord.ui.read().agent.status.is_active());

        for _ in 0..80 {
            if coord.ui.read().agent.status == AgentRunStatus::AwaitingApproval {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            coord.ui.read().agent.status,
            AgentRunStatus::AwaitingApproval,
            "agent must pause for explicit user approval (never auto-execute)"
        );

        // Clicking another suggestion while awaiting approval must be ignored.
        let blocked = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::Agent,
            prompt: "Check disk space".to_string(),
            attach_chip: None,
        });
        assert!(blocked.is_empty());
        assert_eq!(
            coord.ui.read().agent.status,
            AgentRunStatus::AwaitingApproval
        );

        server.abort();
    }

    #[test]
    fn empty_or_whitespace_suggestion_is_ignored_cleanly() {
        let (coord, ui_plugin) = make_test_harness(AiConfig::default());
        let actions = ui_plugin.process_message(AiMessage::RunSuggestedPrompt {
            mode: AiOverlayMode::Chat,
            prompt: "   \n\t ".to_string(),
            attach_chip: Some(ContextChipKind::RecentErrors),
        });
        assert!(actions.is_empty());
        assert!(!coord.ui.read().busy);
        assert_eq!(coord.ui.read().chat.conversations.len(), 0);
    }
}
