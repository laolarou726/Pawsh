//! GPUI 0.3 AI Terminal Assistant right-docked workspace panel, titlebar toggle button,
//! and fallback overlay modal for `pawsh.ai`.
//!
//! Designed for side-by-side use alongside the live terminal:
//! - Docked cleanly on the right edge via [`DrawerContainer`] so terminal output and prompt
//!   remain visible at all times.
//! - Every generated/fix command renders in a preview card (**never auto-executed**) with
//!   **Insert** (no Enter, immediately focuses terminal), **Run** (two-step explicit
//!   confirmation), and **Copy**.
//! - Elevated `PROD` (red) / `STAGING` (amber) environments require an explicit review checkbox
//!   before Insert or Run.
//! - Keeps chrome minimal and terminal-native: single-line context strip, inline unconfigured-key
//!   notice, and crisp input/preview workflows with zero onboarding filler.

use crate::PLUGIN_ID;
use crate::agent::AiAgentKey;
use crate::agent::ui::{AiAgentSnapshot, render_agent_section};
use crate::chat::build_context_snapshot;
use crate::chat_ui::{AiChatSnapshot, ChatConversationSummary, render_chat_section};
use crate::config::{AiConfig, AiProviderKind};
use crate::i18n::AiKey;
use crate::overlay_stream::{
    render_reasoning_disclosure, render_stop_button, render_streaming_response_card,
    render_usage_cost_strip,
};
use crate::pricing::SessionUsageTracker;
use crate::providers::{FailedCommandDiagnosis, OutputSummary};
use crate::safety::{AiCommandProposal, ElevatedWarningBanner, UserCommandIntent};
use crate::service::RedactedAiPayload;
use crate::state::{
    ActiveSessionContext, AiFeedback, AiInputFocus, AiMessage, AiOverlayMode, AiUiState,
    FailedCommandRecord,
};
use crate::streaming::{AiStreamPhase, AiStreamViewState};
use crate::suggestions::{
    generate_suggestions, render_prompt_suggestions, should_show_generate_suggestions,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{CoreKey, RedactionCategory};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, CollapsibleSection, ComponentTheme,
    ControlSize, Divider, DrawerContainer, DrawerDock, EmptyState, IconButton, Modal,
    SegmentedControl, SegmentedItem, TextInput, Tone, TooltipView,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    BASE_UI_REM_PX, HostActionSink, ICON_SM, ICON_TOOLBAR, IconName, MotionPolicy,
    WorkspaceRenderView, render_icon,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Returns the platform-appropriate primary AI Assistant shortcut label.
#[inline]
pub const fn platform_ai_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘⌥I"
    } else {
        "Ctrl+Alt+I"
    }
}

/// Snapshot captured outside the lock before rendering GPUI AI drawer/overlay elements.
pub struct AiOverlaySnapshot {
    pub provider: AiProviderKind,
    pub model: String,
    pub mode: AiOverlayMode,
    pub busy: bool,
    pub stream: AiStreamViewState,
    pub drawer_width_px: f32,
    pub needs_key_setup: bool,
    pub recent_output_lines: usize,
    pub prompt_text: String,
    pub prompt_cursor: usize,
    pub prompt_anchor: Option<usize>,
    pub prompt_focused: bool,
    pub output_text: String,
    pub output_cursor: usize,
    pub output_anchor: Option<usize>,
    pub output_focused: bool,
    pub context: ActiveSessionContext,
    pub last_failed: Option<FailedCommandRecord>,
    pub proposal: Option<AiCommandProposal>,
    pub diagnosis: Option<FailedCommandDiagnosis>,
    pub summary: Option<OutputSummary>,
    pub outbound_preview: Option<RedactedAiPayload>,
    pub preview_payload_open: bool,
    pub elevated_confirmed: bool,
    pub run_confirmation_armed: bool,
    pub session_usage: SessionUsageTracker,
    pub feedback: Option<AiFeedback>,
    pub chat: AiChatSnapshot,
    pub agent: AiAgentSnapshot,
}

impl AiOverlaySnapshot {
    pub fn capture(config: &AiConfig, ui: &AiUiState) -> Self {
        let last_failed = ui
            .active_context
            .session_id
            .and_then(|sid| ui.failed_commands.get(&sid).cloned());
        let recent_output_lines = ui
            .active_context
            .session_id
            .map_or(0, |sid| ui.recent_output_line_count(sid));
        let outbound_preview = ui
            .preview_outbound_payload(config)
            .or_else(|| ui.last_sent_payload.clone());
        let resolved_scope = ui.chat.resolved_scope(ui.active_context.session_id);
        let conversations_in_scope = ui
            .chat
            .conversations_in_scope(resolved_scope)
            .into_iter()
            .map(|c| ChatConversationSummary {
                id: c.id.clone(),
                title: c.title.clone(),
                message_count: c.messages.len(),
            })
            .collect();
        let chat_snap = AiChatSnapshot {
            active_scope: ui.chat.active_scope,
            resolved_scope,
            has_active_session: ui.active_context.session_id.is_some(),
            conversations_in_scope,
            active_conversation: ui
                .chat
                .active_conversation(ui.active_context.session_id)
                .cloned(),
            expanded_reasoning_ids: ui.chat.expanded_reasoning_ids.clone(),
            renaming_conversation_id: ui.chat.renaming_conversation_id.clone(),
            pending_delete_id: ui.chat.pending_delete_id.clone(),
            storage_mode: ui.chat.storage_mode,
            persistence_error: ui.chat.persistence_error.clone(),
            chat_input_text: ui.inputs.chat_input.text().to_string(),
            chat_input_cursor: ui.inputs.chat_input.cursor(),
            chat_input_anchor: ui.inputs.chat_input.selection_anchor(),
            chat_input_focused: ui.inputs.focused == Some(AiInputFocus::ChatInput),
            rename_text: ui.inputs.chat_rename.text().to_string(),
            rename_cursor: ui.inputs.chat_rename.cursor(),
            rename_anchor: ui.inputs.chat_rename.selection_anchor(),
            rename_focused: ui.inputs.focused == Some(AiInputFocus::ChatRename),
            context_chips: ui.context_chips.clone(),
            context_snapshot: build_context_snapshot(ui),
            env_tier: ui.active_context.env_tier,
            elevated_confirmed: ui.elevated_confirmed,
            busy: ui.busy,
            streaming_conversation_id: ui.chat.streaming_conversation_id.clone(),
            stream: ui.stream.clone(),
            outbound_preview: outbound_preview.clone(),
            preview_payload_open: ui.preview_payload_open,
        };
        let enabled_mcp_servers = config.mcp_servers.iter().filter(|s| s.enabled).count();
        let available_mcp_tools = config
            .mcp_servers
            .iter()
            .filter(|s| s.enabled)
            .map(|s| {
                ui.mcp_ui.discovered_tools.get(&s.id).map_or(0, |tools| {
                    tools
                        .iter()
                        .filter(|t| !s.policy_for_tool(&t.name).is_denied())
                        .count()
                })
            })
            .sum();
        let agent_snap = AiAgentSnapshot {
            busy: ui.busy,
            goal_text: ui.inputs.agent_goal.text().to_string(),
            goal_cursor: ui.inputs.agent_goal.cursor(),
            goal_anchor: ui.inputs.agent_goal.selection_anchor(),
            goal_focused: ui.inputs.focused == Some(AiInputFocus::AgentGoal),
            typed_confirm_text: ui.inputs.agent_typed_confirm.text().to_string(),
            typed_confirm_cursor: ui.inputs.agent_typed_confirm.cursor(),
            typed_confirm_anchor: ui.inputs.agent_typed_confirm.selection_anchor(),
            typed_confirm_focused: ui.inputs.focused == Some(AiInputFocus::AgentTypedConfirm),
            run: ui.agent.clone(),
            stream: ui.stream.clone(),
            max_timeout_secs: config.effective_max_agent_timeout_secs(),
            enabled_mcp_servers,
            available_mcp_tools,
            audit_entries: ui.audit_entries.clone(),
            audit_expanded: ui.audit_expanded,
        };
        Self {
            provider: config.provider,
            model: config.active_profile().model,
            mode: ui.mode,
            busy: ui.busy,
            stream: ui.stream.clone(),
            drawer_width_px: ui.drawer_width_px,
            needs_key_setup: ui.needs_api_key_setup(config),
            recent_output_lines,
            prompt_text: ui.inputs.prompt.text().to_string(),
            prompt_cursor: ui.inputs.prompt.cursor(),
            prompt_anchor: ui.inputs.prompt.selection_anchor(),
            prompt_focused: ui.inputs.focused == Some(AiInputFocus::Prompt),
            output_text: ui.inputs.output_text.text().to_string(),
            output_cursor: ui.inputs.output_text.cursor(),
            output_anchor: ui.inputs.output_text.selection_anchor(),
            output_focused: ui.inputs.focused == Some(AiInputFocus::OutputText),
            context: ui.active_context.clone(),
            last_failed,
            proposal: ui.proposal.clone(),
            diagnosis: ui.diagnosis.clone(),
            summary: ui.summary.clone(),
            outbound_preview,
            preview_payload_open: ui.preview_payload_open,
            elevated_confirmed: ui.elevated_confirmed,
            run_confirmation_armed: ui.run_confirmation_armed,
            session_usage: ui.session_usage.clone(),
            feedback: ui.feedback.clone(),
            chat: chat_snap,
            agent: agent_snap,
        }
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the titlebar AI Assistant toggle button in `TitlebarSlot::Right` (only when enabled).
pub fn render_titlebar_toggle(
    drawer_open: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let motion = view.effective_motion();
    let tip = view.msg(AiKey::TooltipToggleAssistant);
    let btn_box = view.chrome_metrics().titlebar_btn_box;

    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            IconButton::new("ai-titlebar-toggle", IconName::Sparkles, &theme.components)
                .variant(ButtonVariant::Ghost)
                .box_size(btn_box)
                .icon_size(ICON_TOOLBAR)
                .active(drawer_open)
                .tooltip_with_shortcut(tip, platform_ai_shortcut())
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ToggleDrawer)),
        )
        .into_any_element()
}

/// Renders the non-blocking right-docked AI Assistant drawer beside the active terminal.
pub fn render_ai_drawer(
    snap: &AiOverlaySnapshot,
    progress: f32,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let drawer_w = view
        .viewport_metrics()
        .clamp_drawer_width_rems(snap.drawer_width_px.clamp(310.0, 440.0), 0.44, 310.0)
        .0
        * BASE_UI_REM_PX;

    // Compact 38px header matching Snippets & SFTP right drawers
    let header = div()
        .h(ui_rem(38.0))
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(12.0))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .child(render_icon(
                    IconName::SquareTerminal,
                    ICON_TOOLBAR,
                    theme.accent,
                ))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(AiKey::DrawerTitle)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .flex_shrink_0()
                .child(
                    IconButton::new("ai-drawer-settings", IconName::Settings, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(AiKey::TooltipOpenSettings))
                        .motion(motion)
                        .on_click(dispatch(sink, AiMessage::OpenSettings)),
                )
                .child(
                    IconButton::new("ai-drawer-close", IconName::Close, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(CoreKey::CommonClose))
                        .motion(motion)
                        .on_click(dispatch(sink, AiMessage::CloseDrawer)),
                ),
        );

    let scroll_body = div()
        .id("ai-drawer-scroll")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .child(render_ai_panel_body(snap, view, ct, motion, sink))
        .smooth_scroll();

    let inner = div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(scroll_body);

    let mut drawer_theme = *ct;
    drawer_theme.surface = theme.sidebar_bg;
    DrawerContainer::new(DrawerDock::Right, drawer_w, progress, &drawer_theme)
        .motion(motion)
        .child(inner)
        .into_any_element()
}

/// Renders the centered Z5 AI Terminal Assistant overlay modal (legacy/fallback entrypoint).
pub fn render_ai_overlay(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let modal_w = 680.0_f32;
    let modal_max_h = 660.0_f32;

    Modal::new("ai-assistant-modal", ct)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.msg(AiKey::OverlayTitle))
        .icon(IconName::SquareTerminal)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(dispatch(sink, AiMessage::CloseOverlay))
        .child(render_ai_panel_body(snap, view, ct, motion, sink))
        .into_any_element()
}

fn render_ai_panel_body(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let mode_idx = match snap.mode {
        AiOverlayMode::GenerateCommand => 0,
        AiOverlayMode::ExplainFailed => 1,
        AiOverlayMode::SummarizeOutput => 2,
        AiOverlayMode::Chat => 3,
        AiOverlayMode::Agent => 4,
    };
    let sink_mode = Rc::clone(sink);

    let mode_seg = SegmentedControl::new(
        "ai-overlay-mode-seg",
        vec![
            SegmentedItem::new(view.msg(AiKey::ModeGenerate)),
            SegmentedItem::new(view.msg(AiKey::ModeExplain)),
            SegmentedItem::new(view.msg(AiKey::ModeSummarize)),
            SegmentedItem::new(view.msg(AiKey::ModeChat)),
            SegmentedItem::new(view.msg(AiAgentKey::ModeAgent)),
        ],
        mode_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .full_width(true)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let mode = match idx {
            1 => AiOverlayMode::ExplainFailed,
            2 => AiOverlayMode::SummarizeOutput,
            3 => AiOverlayMode::Chat,
            4 => AiOverlayMode::Agent,
            _ => AiOverlayMode::GenerateCommand,
        };
        sink_mode(ACTIONS.message(AiMessage::SetMode(mode)), window, cx);
    });

    // Compact single-line model + session context bar (elevated env / redaction badges only when relevant)
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };
    let provider_label = format!("{} · {}", view.msg(snap.provider.key()), snap.model);
    let open_settings_click = dispatch(sink, AiMessage::OpenSettings);
    let provider_btn = div()
        .id("ai-drawer-provider-chip")
        .flex_shrink_0()
        .max_w(ui_rem(180.0))
        .px(ui_rem(5.0))
        .py(ui_rem(2.0))
        .rounded(ui_rem(ct.radius_xs))
        .cursor_pointer()
        .hover(|s| s.bg(ct.control_hover))
        .tooltip(TooltipView::for_text(
            format!(
                "{provider_label} — {}",
                view.msg(AiKey::TooltipOpenSettings)
            ),
            ct,
            motion,
        ))
        .on_click(move |_, window, cx| {
            open_settings_click(window, cx);
        })
        .flex()
        .items_center()
        .gap(ui_rem(4.0))
        .child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(snap.model.clone()),
        );

    let mut ctx_parts = vec![
        snap.context.shell.as_prompt_str().to_string(),
        snap.context.os.as_prompt_str().to_string(),
    ];
    if let Some(cwd) = snap.context.cwd.as_deref().filter(|s| !s.is_empty()) {
        ctx_parts.push(truncate_cwd_tail(cwd, 20));
    }
    let ctx_summary = ctx_parts.join(" · ");

    let mut ctx_right = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_end()
        .gap(ui_rem(5.0))
        .child(
            div()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(10.5))
                .font_family("monospace")
                .text_color(muted_color)
                .whitespace_nowrap()
                .truncate()
                .child(ctx_summary),
        );

    match ElevatedWarningBanner::for_tier(snap.context.env_tier) {
        ElevatedWarningBanner::ProductionRed => {
            ctx_right = ctx_right.child(
                Badge::new(snap.context.env_tier.label(), ct)
                    .tone(Tone::Danger)
                    .size(ControlSize::Xs),
            );
        }
        ElevatedWarningBanner::StagingAmber => {
            ctx_right = ctx_right.child(
                Badge::new(snap.context.env_tier.label(), ct)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs),
            );
        }
        ElevatedWarningBanner::None => {}
    }
    if let Some(preview) = snap
        .outbound_preview
        .as_ref()
        .filter(|p| p.redacted_count > 0)
    {
        ctx_right = ctx_right.child(
            Badge::new(format_redacted_count(preview.redacted_count, view), ct)
                .tone(Tone::Success)
                .size(ControlSize::Xs),
        );
    }

    let ctx_bar = div()
        .w_full()
        .min_w(px(0.0))
        .pb(ui_rem(4.0))
        .border_b_1()
        .border_color(ct.border_divider)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(provider_btn)
        .child(ctx_right);

    let mut body = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(mode_seg)
        .child(ctx_bar);

    if snap.needs_key_setup {
        let (warn_bg, warn_fg, warn_border) = ct.tone_colors(Tone::Warning);
        let border_col = if ct.high_contrast {
            ct.border_overlay
        } else {
            warn_border
        };
        let fg_col = if ct.high_contrast { ct.text } else { warn_fg };
        body = body.child(
            div()
                .id("ai-setup-required-banner")
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(8.0))
                .py(ui_rem(5.0))
                .rounded(ui_rem(ct.radius_sm))
                .bg(warn_bg)
                .border_1()
                .border_color(border_col)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(render_icon(IconName::Key, 12.0, fg_col))
                        .child(
                            div()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(view.msg(AiKey::SetupRequiredTitle)),
                        ),
                )
                .child(
                    Button::new(
                        "ai-setup-configure-btn",
                        view.msg(AiKey::ActionConfigureAi),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::OpenSettings)),
                ),
        );
    }

    if let Some(fb) = &snap.feedback {
        let (msg, tone) = match fb {
            AiFeedback::Info(m) => (m.clone(), Tone::Accent),
            AiFeedback::Success(m) => (m.clone(), Tone::Success),
            AiFeedback::Error(m) => (m.clone(), Tone::Danger),
        };
        body = body.child(
            Banner::new("ai-overlay-feedback", msg, ct)
                .tone(tone)
                .motion(motion)
                .dismiss(IconName::Close, dispatch(sink, AiMessage::DismissFeedback)),
        );
    }

    let stream_matches_mode = snap.stream.mode.is_none() || snap.stream.mode == Some(snap.mode);
    let show_live_stream = stream_matches_mode
        && matches!(
            snap.stream.phase,
            AiStreamPhase::Streaming | AiStreamPhase::Stopped
        );
    let show_reasoning = stream_matches_mode && snap.stream.has_reasoning();

    match snap.mode {
        AiOverlayMode::GenerateCommand => {
            body = body.child(render_generate_section(snap, view, ct, motion, sink));
            if let Some(preview) = &snap.outbound_preview {
                body = body.child(render_outbound_preview_disclosure(
                    preview,
                    snap.preview_payload_open,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_reasoning {
                body = body.child(render_reasoning_disclosure(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_live_stream {
                body = body.child(render_streaming_response_card(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                ));
            } else if let Some(proposal) = &snap.proposal {
                body = body.child(render_command_preview_card(
                    proposal,
                    snap.elevated_confirmed,
                    snap.run_confirmation_armed,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            } else if should_show_generate_suggestions(snap, show_live_stream) {
                let items = generate_suggestions(view.i18n.as_ref());
                body = body.child(render_prompt_suggestions(
                    "ai-generate-suggest",
                    AiOverlayMode::GenerateCommand,
                    &items,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
        }
        AiOverlayMode::ExplainFailed => {
            body = body.child(render_explain_failed_section(snap, view, ct, motion, sink));
            if let Some(preview) = &snap.outbound_preview {
                body = body.child(render_outbound_preview_disclosure(
                    preview,
                    snap.preview_payload_open,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_reasoning {
                body = body.child(render_reasoning_disclosure(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_live_stream {
                body = body.child(render_streaming_response_card(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                ));
            } else if let Some(diag) = &snap.diagnosis {
                body = body.child(
                    Card::new(ct)
                        .gap(6.0)
                        .motion(motion)
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(view.msg(AiKey::PreviewDiagnosis)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .text_color(ct.text_muted)
                                .child(diag.diagnosis.clone()),
                        ),
                );
                if let Some(fix) = &diag.suggested_fix {
                    body = body.child(render_command_preview_card(
                        fix,
                        snap.elevated_confirmed,
                        snap.run_confirmation_armed,
                        view,
                        ct,
                        motion,
                        sink,
                    ));
                }
            }
        }
        AiOverlayMode::SummarizeOutput => {
            body = body.child(render_summarize_section(snap, view, ct, motion, sink));
            if let Some(preview) = &snap.outbound_preview {
                body = body.child(render_outbound_preview_disclosure(
                    preview,
                    snap.preview_payload_open,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_reasoning {
                body = body.child(render_reasoning_disclosure(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if show_live_stream {
                body = body.child(render_streaming_response_card(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                ));
            } else if let Some(summary) = &snap.summary {
                body = body.child(render_summary_card(summary, view, ct, motion));
            }
        }
        AiOverlayMode::Chat => {
            let preview_el = snap.outbound_preview.as_ref().map(|preview| {
                render_outbound_preview_disclosure(
                    preview,
                    snap.preview_payload_open,
                    view,
                    ct,
                    motion,
                    sink,
                )
            });
            body = body.child(render_chat_section(
                &snap.chat, preview_el, view, ct, motion, sink,
            ));
        }
        AiOverlayMode::Agent => {
            body = body.child(render_agent_section(&snap.agent, view, ct, motion, sink));
        }
    }

    if let Some(usage_strip) = render_usage_cost_strip(
        snap.session_usage.last_message.as_ref(),
        &snap.session_usage,
        view,
        ct,
        motion,
        sink,
    ) {
        body = body.child(usage_strip);
    }

    body.into_any_element()
}

fn format_redacted_count(count: usize, view: &WorkspaceRenderView<'_>) -> SharedString {
    match count {
        0 => view.msg(AiKey::RedactedNone),
        1 => view.msg(AiKey::RedactedCountOne),
        n => view.fmt(AiKey::redacted_count_many(n)),
    }
}

const fn redaction_category_key(category: RedactionCategory) -> AiKey {
    match category {
        RedactionCategory::PemPrivateKey => AiKey::RedactionCatPem,
        RedactionCategory::AwsKey => AiKey::RedactionCatAws,
        RedactionCategory::GitHubToken => AiKey::RedactionCatGitHub,
        RedactionCategory::GitLabToken => AiKey::RedactionCatGitLab,
        RedactionCategory::SlackToken => AiKey::RedactionCatSlack,
        RedactionCategory::ApiKey => AiKey::RedactionCatApiKey,
        RedactionCategory::HttpAuthHeader => AiKey::RedactionCatHttpAuth,
        RedactionCategory::Jwt => AiKey::RedactionCatJwt,
        RedactionCategory::ConnectionString => AiKey::RedactionCatConnStr,
        RedactionCategory::GenericSecret => AiKey::RedactionCatGeneric,
        RedactionCategory::Custom => AiKey::RedactionCatCustom,
    }
}

fn render_outbound_preview_disclosure(
    preview: &RedactedAiPayload,
    open: bool,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let count_label = format_redacted_count(preview.redacted_count, view);
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let note_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let mut content = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pt(ui_rem(m.form_field_gap))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(m.input_gap))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(render_icon(
                            IconName::ShieldCheck,
                            ICON_SM,
                            if preview.redacted_count > 0 {
                                ct.success
                            } else {
                                note_color
                            },
                        ))
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .text_color(note_color)
                                .child(view.msg(AiKey::PayloadPreviewNote)),
                        ),
                )
                .child(
                    Button::new(
                        "ai-preview-edit-redaction-rules",
                        view.msg(AiKey::PayloadPreviewCustomize),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::OpenSettings)),
                ),
        );

    if !preview.categories.is_empty() {
        let mut cat_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(4.0));
        for (&category, &count) in &preview.categories {
            let label = format!("{} ×{count}", view.msg(redaction_category_key(category)));
            cat_row = cat_row.child(
                Badge::new(label, ct)
                    .tone(Tone::Success)
                    .size(ControlSize::Xs),
            );
        }
        content = content.child(cat_row);
    }

    content = content.child(
        div()
            .id("ai-outbound-payload-scroll")
            .w_full()
            .min_w(ui_rem(0.0))
            .max_h(ui_rem(180.0))
            .p(ui_rem(m.card_pad.min(10.0)))
            .rounded(ui_rem(m.radius_sm))
            .bg(view.theme.term_bg)
            .border_1()
            .border_color(border_col)
            .overflow_y_scroll()
            .font_family("monospace")
            .text_size(ui_rem(11.0))
            .text_color(view.theme.term_fg)
            .child(preview.user_prompt.clone())
            .smooth_scroll(),
    );

    Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(m.form_field_gap)
        .motion(motion)
        .child(
            CollapsibleSection::new(
                "ai-outbound-payload-disclosure",
                view.msg(AiKey::PayloadPreviewTitle),
                open,
                IconName::ChevronRight,
                ct,
            )
            .trailing(count_label)
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::TogglePayloadPreview))
            .child(content),
        )
        .into_any_element()
}

fn truncate_cwd_tail(cwd: &str, max_chars: usize) -> String {
    let count = cwd.chars().count();
    if count <= max_chars {
        return cwd.to_string();
    }
    let tail: String = cwd
        .chars()
        .skip(count - max_chars.saturating_sub(1))
        .collect();
    format!("…{tail}")
}

fn render_generate_section(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_sel = Rc::clone(sink);
    let action_btn: AnyElement = if snap.busy {
        render_stop_button(view, ct, motion, sink)
    } else {
        Button::new("ai-btn-generate", view.msg(AiKey::ActionGenerate), ct)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::CornerDownLeft)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SubmitGenerate))
            .into_any_element()
    };
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                TextInput::new("ai-prompt-input", snap.prompt_text.clone(), ct)
                    .placeholder(view.msg(AiKey::PlaceholderPrompt))
                    .focused(snap.prompt_focused)
                    .selection(snap.prompt_anchor, snap.prompt_cursor)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch(
                        sink,
                        AiMessage::FocusInput(Some(AiInputFocus::Prompt)),
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sink_sel(
                            ACTIONS.message(AiMessage::SetSelection {
                                focus: AiInputFocus::Prompt,
                                anchor,
                                cursor,
                            }),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(action_btn)
        .into_any_element()
}

fn render_explain_failed_section(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let action_btn: AnyElement = if snap.busy {
        render_stop_button(view, ct, motion, sink)
    } else {
        Button::new(
            "ai-btn-explain-failed",
            view.msg(AiKey::ActionExplainFix),
            ct,
        )
        .variant(ButtonVariant::Primary)
        .size(ControlSize::Sm)
        .icon(IconName::Bug)
        .motion(motion)
        .on_click(dispatch(sink, AiMessage::SubmitExplainFailed))
        .into_any_element()
    };

    if let Some(rec) = &snap.last_failed {
        Card::new(ct)
            .gap(8.0)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                Badge::new(view.fmt(AiKey::chip_exit_code(rec.exit_code)), ct)
                                    .tone(Tone::Danger)
                                    .size(ControlSize::Xs),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(ui_rem(12.0))
                                    .font_family("monospace")
                                    .text_color(ct.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(rec.command.clone()),
                            ),
                    )
                    .child(div().w_full().flex().justify_end().child(action_btn)),
            )
            .into_any_element()
    } else {
        div()
            .w_full()
            .py(ui_rem(16.0))
            .child(
                EmptyState::new(view.msg(AiKey::FailedNone), ct)
                    .icon(IconName::Check)
                    .motion(motion),
            )
            .into_any_element()
    }
}

fn render_summarize_section(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_sel = Rc::clone(sink);
    let action_btn: AnyElement = if snap.busy {
        render_stop_button(view, ct, motion, sink)
    } else {
        Button::new("ai-btn-summarize", view.msg(AiKey::ActionSummarize), ct)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::FileText)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::SubmitSummarize))
            .into_any_element()
    };
    let mut wrap = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        TextInput::new("ai-output-input", snap.output_text.clone(), ct)
                            .placeholder(view.msg(AiKey::PlaceholderOutput))
                            .focused(snap.output_focused)
                            .selection(snap.output_anchor, snap.output_cursor)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_focus(dispatch(
                                sink,
                                AiMessage::FocusInput(Some(AiInputFocus::OutputText)),
                            ))
                            .on_selection_change(move |anchor, cursor, window, cx| {
                                sink_sel(
                                    ACTIONS.message(AiMessage::SetSelection {
                                        focus: AiInputFocus::OutputText,
                                        anchor,
                                        cursor,
                                    }),
                                    window,
                                    cx,
                                );
                            }),
                    ),
                )
                .child(action_btn),
        );

    if snap.recent_output_lines > 0 {
        let muted_color = if ct.high_contrast {
            ct.text
        } else {
            ct.text_muted
        };
        wrap = wrap.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(muted_color)
                .child(view.fmt(AiKey::captured_lines_hint(snap.recent_output_lines))),
        );
    }

    wrap.into_any_element()
}

fn render_command_preview_card(
    proposal: &AiCommandProposal,
    elevated_confirmed: bool,
    run_confirmation_armed: bool,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let banner = proposal.warning_banner();
    let needs_elevated = banner.requires_elevated_confirmation();
    let action_blocked = needs_elevated && !elevated_confirmed;

    let mut card = Card::new(ct)
        .gap(10.0)
        .tone(match banner {
            ElevatedWarningBanner::ProductionRed => Tone::Danger,
            ElevatedWarningBanner::StagingAmber => Tone::Warning,
            ElevatedWarningBanner::None => Tone::Neutral,
        })
        .motion(motion);

    // Prominent Red/Amber Elevated Environment Warning Banner for PROD/STAGING
    match banner {
        ElevatedWarningBanner::ProductionRed => {
            card = card.child(
                Banner::new(
                    "ai-prod-warning-banner",
                    view.msg(AiKey::SafetyProdBody),
                    ct,
                )
                .title(view.msg(AiKey::SafetyProdTitle))
                .tone(Tone::Danger)
                .motion(motion),
            );
        }
        ElevatedWarningBanner::StagingAmber => {
            card = card.child(
                Banner::new(
                    "ai-staging-warning-banner",
                    view.msg(AiKey::SafetyStagingBody),
                    ct,
                )
                .title(view.msg(AiKey::SafetyStagingTitle))
                .tone(Tone::Warning)
                .motion(motion),
            );
        }
        ElevatedWarningBanner::None => {}
    }

    card = card
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(view.msg(AiKey::PreviewHeading)),
                )
                .child(
                    Badge::new(proposal.env_tier.label(), ct)
                        .tone(match banner {
                            ElevatedWarningBanner::ProductionRed => Tone::Danger,
                            ElevatedWarningBanner::StagingAmber => Tone::Warning,
                            ElevatedWarningBanner::None => Tone::Accent,
                        })
                        .size(ControlSize::Xs),
                ),
        )
        .child(
            div()
                .id("ai-command-preview-scroll")
                .w_full()
                .min_w(px(0.0))
                .p(px(10.0))
                .rounded(px(ct.radius_sm))
                .bg(view.theme.term_bg)
                .border_1()
                .border_color(ct.border_subtle)
                .overflow_x_scroll()
                .font_family("monospace")
                .text_size(ui_rem(12.5))
                .text_color(view.theme.term_fg)
                .child(div().whitespace_nowrap().child(proposal.command.clone()))
                .smooth_scroll(),
        );

    if !proposal.explanation.is_empty() {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(view.msg(AiKey::PreviewExplanation)),
                )
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .text_color(ct.text)
                        .child(proposal.explanation.clone()),
                ),
        );
    }

    if !proposal.warnings.is_empty() {
        let mut warn_box = div().flex().flex_wrap().gap(px(5.0));
        for w in &proposal.warnings {
            warn_box = warn_box.child(
                Badge::new(w.clone(), ct)
                    .tone(Tone::Warning)
                    .size(ControlSize::Xs),
            );
        }
        card = card.child(warn_box);
    }

    if needs_elevated {
        card = card.child(
            Checkbox::new(
                "ai-elevated-confirm-chk",
                elevated_confirmed,
                IconName::Check,
                ct,
            )
            .label(view.msg(AiKey::SafetyConfirmElevated))
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleElevatedConfirmed)),
        );
    }

    card = card.child(Divider::horizontal(ct));

    // Action row: Insert into Prompt (no Enter), Run (two-step explicit confirmation), Copy
    let mut actions = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(
                "ai-btn-insert-prompt",
                view.msg(AiKey::ActionInsertPrompt),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::CornerDownLeft)
            .tooltip(view.msg(AiKey::TooltipInsertPrompt))
            .disabled(action_blocked)
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::ExecuteIntent(UserCommandIntent::InsertIntoPrompt {
                    elevated_confirmed,
                }),
            )),
        );

    if run_confirmation_armed {
        actions = actions
            .child(
                Button::new("ai-btn-run-confirm", view.msg(AiKey::ActionRunConfirm), ct)
                    .variant(ButtonVariant::Danger)
                    .size(ControlSize::Sm)
                    .icon(IconName::ShieldAlert)
                    .disabled(action_blocked)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        AiMessage::ExecuteIntent(UserCommandIntent::RunWithExplicitConfirmation {
                            confirmed: true,
                            elevated_confirmed,
                        }),
                    )),
            )
            .child(
                Button::new("ai-btn-run-cancel", view.msg(CoreKey::CommonCancel), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::CancelRunConfirmation)),
            );
    } else {
        actions = actions.child(
            Button::new("ai-btn-run-arm", view.msg(AiKey::ActionRunArm), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Play)
                .tooltip(view.msg(AiKey::TooltipRunCommand))
                .disabled(action_blocked)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::ArmRunConfirmation)),
        );
    }

    actions = actions.child(
        Button::new("ai-btn-copy-cmd", view.msg(CoreKey::CommonCopy), ct)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Copy)
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::ExecuteIntent(UserCommandIntent::CopyToClipboard),
            )),
    );

    card.child(actions).into_any_element()
}

fn render_summary_card(
    summary: &OutputSummary,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let mut card = Card::new(ct)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(view.msg(AiKey::SummaryHeading)),
        )
        .child(
            div()
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(summary.summary.clone()),
        );

    if !summary.root_causes.is_empty() {
        card = card.child(render_bullet_section(
            "root-causes",
            view.msg(AiKey::SummaryRootCauses),
            &summary.root_causes,
            Tone::Danger,
            ct,
        ));
    }
    if !summary.key_metrics.is_empty() {
        card = card.child(render_bullet_section(
            "metrics",
            view.msg(AiKey::SummaryMetrics),
            &summary.key_metrics,
            Tone::Accent,
            ct,
        ));
    }
    if !summary.next_steps.is_empty() {
        card = card.child(render_bullet_section(
            "next-steps",
            view.msg(AiKey::SummaryNextSteps),
            &summary.next_steps,
            Tone::Success,
            ct,
        ));
    }

    card.into_any_element()
}

fn render_bullet_section(
    section_id: &'static str,
    heading: impl Into<SharedString>,
    items: &[String],
    tone: Tone,
    ct: &ComponentTheme,
) -> AnyElement {
    let (_, fg, _) = ct.tone_colors(tone);
    let mut col = div().w_full().flex().flex_col().gap(px(3.0)).child(
        div()
            .text_size(ui_rem(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .child(heading.into()),
    );
    for (idx, item) in items.iter().enumerate() {
        col = col.child(
            div()
                .id(SharedString::from(format!(
                    "ai-sum-item-{section_id}-{idx}"
                )))
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .child(format!("• {item}")),
        );
    }
    col.into_any_element()
}
