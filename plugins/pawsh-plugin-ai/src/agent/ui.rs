//! GPUI 0.3 approval-gated AI Agent Mode panel rendered inside the right-docked AI drawer.
//!
//! Enforces explicit human-in-the-loop approval before EVERY step (`RunCommand`, `ReadFile`,
//! `McpTool`), displays hazard & elevated `PROD`/`STAGING` double-confirm controls, surfaces
//! step execution history, and embeds the structured Agent Audit Log disclosure.

use crate::PLUGIN_ID;
use crate::agent::audit::{AgentAuditEntry, AgentUserDecision};
use crate::agent::i18n::AiAgentKey;
use crate::agent::ops::{decision_key, hazard_level_key, step_kind_key};
use crate::agent::state_machine::{
    AgentApprovalInput, AgentRunState, AgentRunStatus, PreparedAgentStep, validate_step_approval,
};
use crate::i18n::AiKey;
use crate::overlay_stream::{render_reasoning_disclosure, render_streaming_response_card};
use crate::safety::{CommandHazardLevel, ElevatedWarningBanner};
use crate::state::{AiInputFocus, AiMessage, AiOverlayMode};
use crate::streaming::{AiStreamPhase, AiStreamViewState};
use crate::suggestions::{
    agent_suggestions, render_prompt_suggestions, should_show_agent_suggestions,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, CollapsibleSection, ComponentTheme,
    ControlSize, Divider, TextInput, Tone, VirtualList,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    DensityMetrics, HostActionSink, ICON_SM, IconName, MotionPolicy, WorkspaceRenderView,
    render_icon, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Snapshot of Agent Mode, MCP summary, and recent audit entries captured outside locks.
pub struct AiAgentSnapshot {
    pub busy: bool,
    pub goal_text: String,
    pub goal_cursor: usize,
    pub goal_anchor: Option<usize>,
    pub goal_focused: bool,
    pub typed_confirm_text: String,
    pub typed_confirm_cursor: usize,
    pub typed_confirm_anchor: Option<usize>,
    pub typed_confirm_focused: bool,
    pub run: AgentRunState,
    pub stream: AiStreamViewState,
    pub max_timeout_secs: u64,
    pub enabled_mcp_servers: usize,
    pub available_mcp_tools: usize,
    pub audit_entries: Vec<AgentAuditEntry>,
    pub audit_expanded: bool,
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

const fn hazard_tone(level: CommandHazardLevel) -> Tone {
    match level {
        CommandHazardLevel::Safe => Tone::Success,
        CommandHazardLevel::Caution => Tone::Accent,
        CommandHazardLevel::Dangerous => Tone::Warning,
        CommandHazardLevel::Critical => Tone::Danger,
    }
}

const fn decision_tone(decision: AgentUserDecision) -> Tone {
    match decision {
        AgentUserDecision::Approved => Tone::Success,
        AgentUserDecision::Rejected | AgentUserDecision::Cancelled => Tone::Neutral,
        AgentUserDecision::TimedOut => Tone::Warning,
        AgentUserDecision::Blocked => Tone::Danger,
    }
}

/// Renders the complete Agent Mode workflow section inside the AI Assistant drawer.
pub fn render_agent_section(
    snap: &AiAgentSnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let is_active = snap.run.status.is_active();
    let sink_sel = Rc::clone(sink);

    let action_btn: AnyElement = if is_active {
        Button::new(
            "ai-agent-btn-stop",
            view.msg(AiAgentKey::AgentActionStop),
            ct,
        )
        .variant(ButtonVariant::Danger)
        .size(ControlSize::Sm)
        .icon(IconName::Square)
        .motion(motion)
        .on_click(dispatch(sink, AiMessage::StopAgentRun))
        .into_any_element()
    } else {
        Button::new(
            "ai-agent-btn-start",
            view.msg(AiAgentKey::AgentActionStart),
            ct,
        )
        .variant(ButtonVariant::Primary)
        .size(ControlSize::Sm)
        .icon(IconName::Play)
        .motion(motion)
        .on_click(dispatch(sink, AiMessage::StartAgentRun))
        .into_any_element()
    };

    let goal_row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .gap(ui_rem(m.input_gap))
        .child(
            div().flex_1().min_w(ui_rem(0.0)).child(
                TextInput::new("ai-agent-goal-input", snap.goal_text.clone(), ct)
                    .placeholder(view.msg(AiAgentKey::AgentGoalPlaceholder))
                    .focused(snap.goal_focused)
                    .selection(snap.goal_anchor, snap.goal_cursor)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch(
                        sink,
                        AiMessage::FocusInput(Some(AiInputFocus::AgentGoal)),
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sink_sel(
                            ACTIONS.message(AiMessage::SetSelection {
                                focus: AiInputFocus::AgentGoal,
                                anchor,
                                cursor,
                            }),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(action_btn);

    let mcp_label = if snap.enabled_mcp_servers > 0 {
        view.fmt(AiAgentKey::agent_mcp_summary(
            snap.enabled_mcp_servers,
            snap.available_mcp_tools,
        ))
    } else {
        view.msg(AiAgentKey::AgentMcpNone)
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };
    let status_summary = format!(
        "{} · {} · {}",
        view.fmt(AiAgentKey::agent_step_counter(
            snap.run.steps.len(),
            snap.run.max_steps,
        )),
        view.fmt(AiAgentKey::agent_timeout_badge(snap.max_timeout_secs)),
        mcp_label,
    );
    let status_strip = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .id("ai-agent-status-summary")
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(muted_color)
                .truncate()
                .cursor_pointer()
                .on_click({
                    let open_settings = dispatch(sink, AiMessage::OpenSettings);
                    move |_, window, cx| open_settings(window, cx)
                })
                .child(status_summary),
        )
        .child(if snap.run.status != AgentRunStatus::Idle && !is_active {
            Button::new(
                "ai-agent-btn-new-run",
                view.msg(AiAgentKey::AgentActionNewRun),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::ResetAgentRun))
            .into_any_element()
        } else {
            div().into_any_element()
        });

    let mut col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(goal_row)
        .child(status_strip);

    if should_show_agent_suggestions(snap) {
        let items = agent_suggestions(view.i18n.as_ref());
        col = col.child(render_prompt_suggestions(
            "ai-agent-suggest",
            AiOverlayMode::Agent,
            &items,
            view,
            ct,
            motion,
            sink,
        ));
    }

    if !snap.run.plan.is_empty() {
        col = col.child(render_plan_card(&snap.run.plan, view, m, ct, motion));
    }

    match &snap.run.status {
        AgentRunStatus::Planning => {
            col = col.child(
                div()
                    .id("ai-agent-planning-status")
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .text_size(ui_rem(11.5))
                    .text_color(ct.accent)
                    .child(render_icon(IconName::Activity, ICON_SM, ct.accent))
                    .child(view.msg(AiAgentKey::AgentStatusPlanning)),
            );
            if snap.stream.has_reasoning() {
                col = col.child(render_reasoning_disclosure(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
            if snap.stream.phase == AiStreamPhase::Streaming {
                col = col.child(render_streaming_response_card(
                    &snap.stream,
                    view,
                    ct,
                    motion,
                ));
            }
        }
        AgentRunStatus::AwaitingApproval => {
            if let Some(pending) = &snap.run.pending_step {
                col = col.child(render_pending_approval_card(
                    pending, snap, view, m, ct, motion, sink,
                ));
            }
        }
        AgentRunStatus::ExecutingStep => {
            col = col.child(
                div()
                    .id("ai-agent-executing-status")
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .text_size(ui_rem(11.5))
                    .text_color(ct.accent)
                    .child(render_icon(IconName::Activity, ICON_SM, ct.accent))
                    .child(view.msg(AiAgentKey::AgentStatusExecuting)),
            );
        }
        AgentRunStatus::Completed { summary } => {
            let (_, success_fg, _) = ct.tone_colors(Tone::Success);
            col = col.child(
                div()
                    .id("ai-agent-completed-status")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui_rem(5.0))
                            .text_size(ui_rem(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(success_fg)
                            .child(render_icon(IconName::ShieldCheck, ICON_SM, success_fg))
                            .child(view.msg(AiAgentKey::AgentStatusCompleted)),
                    )
                    .child(
                        div()
                            .text_size(ui_rem(11.5))
                            .text_color(ct.text)
                            .child(summary.clone()),
                    ),
            );
        }
        AgentRunStatus::StoppedByUser => {
            col = col.child(
                div()
                    .id("ai-agent-stopped-user-status")
                    .w_full()
                    .text_size(ui_rem(11.5))
                    .text_color(muted_color)
                    .child(view.msg(AiAgentKey::AgentStatusStoppedUser)),
            );
        }
        AgentRunStatus::StoppedOnFailure { reason } => {
            col = col.child(
                Banner::new(
                    "ai-agent-stopped-failure-banner",
                    view.fmt(AiAgentKey::agent_stopped_failure(reason)),
                    ct,
                )
                .icon(IconName::ShieldAlert)
                .tone(Tone::Danger)
                .motion(motion),
            );
        }
        AgentRunStatus::StoppedMaxSteps { max_steps } => {
            col = col.child(
                Banner::new(
                    "ai-agent-stopped-max-banner",
                    view.fmt(AiAgentKey::agent_stopped_max_steps(*max_steps)),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion),
            );
        }
        AgentRunStatus::Idle | AgentRunStatus::StoppedPluginDisabled => {}
    }

    if !snap.run.steps.is_empty() {
        col = col.child(render_step_history_card(snap, view, m, ct, motion));
    }

    col = col.child(render_audit_log_card(snap, view, m, ct, motion, sink));

    col.into_any_element()
}

fn render_plan_card(
    plan: &[String],
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let mut list = div().w_full().flex().flex_col().gap(ui_rem(3.0));
    for (idx, item) in plan.iter().enumerate() {
        list = list.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text)
                .child(format!("{}. {item}", idx + 1)),
        );
    }
    Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(5.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(view.msg(AiAgentKey::AgentPlanHeading)),
        )
        .child(list)
        .into_any_element()
}

fn render_pending_approval_card(
    step: &PreparedAgentStep,
    snap: &AiAgentSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let hazard = step.hazard_level();
    let h_tone = hazard_tone(hazard);
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let approval_input = AgentApprovalInput {
        explicit_approved: true,
        elevated_confirmed: snap.run.elevated_confirmed,
        typed_confirmation: snap.typed_confirm_text.clone(),
    };
    let can_approve = validate_step_approval(step, &approval_input).is_ok();

    let mut card = Card::new(ct)
        .gap(m.card_pad.min(10.0))
        .tone(match hazard {
            CommandHazardLevel::Critical => Tone::Danger,
            CommandHazardLevel::Dangerous => Tone::Warning,
            _ => Tone::Accent,
        })
        .motion(motion);

    // Header row: Awaiting Approval + Step Kind + Hazard badge
    card = card.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(ui_rem(5.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(5.0))
                    .child(render_icon(IconName::ShieldAlert, ICON_SM, ct.warning))
                    .child(
                        div()
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text)
                            .child(view.msg(AiAgentKey::AgentStatusAwaitingApproval)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .child(
                        Badge::new(view.msg(step_kind_key(step.kind())), ct)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs),
                    )
                    .child(
                        Badge::new(view.msg(hazard_level_key(hazard)), ct)
                            .tone(h_tone)
                            .size(ControlSize::Xs),
                    ),
            ),
    );

    match step {
        PreparedAgentStep::RunCommand {
            command,
            rationale,
            hazard: assessment,
            env_tier,
            is_local,
            env_guard_active,
            ..
        } => {
            match ElevatedWarningBanner::for_tier(*env_tier) {
                ElevatedWarningBanner::ProductionRed => {
                    card = card.child(
                        Banner::new(
                            "ai-agent-prod-banner",
                            view.fmt(AiAgentKey::agent_env_guard_notice(env_tier.label())),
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
                            "ai-agent-staging-banner",
                            view.fmt(AiAgentKey::agent_env_guard_notice(env_tier.label())),
                            ct,
                        )
                        .title(view.msg(AiKey::SafetyStagingTitle))
                        .tone(Tone::Warning)
                        .motion(motion),
                    );
                }
                ElevatedWarningBanner::None if *env_guard_active => {
                    card = card.child(
                        Banner::new(
                            "ai-agent-guard-banner",
                            view.fmt(AiAgentKey::agent_env_guard_notice(env_tier.label())),
                            ct,
                        )
                        .tone(Tone::Warning)
                        .motion(motion),
                    );
                }
                ElevatedWarningBanner::None => {}
            }

            if !*is_local {
                card = card.child(
                    Banner::new(
                        "ai-agent-remote-warn",
                        view.msg(AiAgentKey::AgentRemoteCommandWarning),
                        ct,
                    )
                    .tone(Tone::Warning)
                    .motion(motion),
                );
            }

            card = card.child(
                div()
                    .id("ai-agent-cmd-preview")
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .p(ui_rem(8.0))
                    .rounded(ui_rem(m.radius_sm))
                    .bg(view.theme.term_bg)
                    .border_1()
                    .border_color(border_col)
                    .overflow_x_scroll()
                    .font_family("monospace")
                    .text_size(ui_rem(12.0))
                    .text_color(view.theme.term_fg)
                    .child(div().whitespace_nowrap().child(command.clone()))
                    .smooth_scroll(),
            );

            if !assessment.reasons.is_empty() {
                let mut reason_row = div().w_full().flex().flex_wrap().gap(ui_rem(4.0));
                for reason in &assessment.reasons {
                    reason_row = reason_row.child(
                        Badge::new(reason.clone(), ct)
                            .tone(h_tone)
                            .size(ControlSize::Xs),
                    );
                }
                card = card.child(reason_row);
            }

            if !rationale.is_empty() {
                card = card.child(render_rationale_block(rationale, view, muted_color, ct));
            }
        }
        PreparedAgentStep::ReadFile {
            resolved_path,
            max_lines,
            rationale,
            file_size_bytes,
            ..
        } => {
            let size_note = file_size_bytes.map_or_else(
                || format!(" (max {max_lines} lines)"),
                |b| format!(" ({b} bytes, max {max_lines} lines)"),
            );
            card = card
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_color)
                        .child(view.msg(AiAgentKey::AgentResolvedPathLabel)),
                )
                .child(
                    div()
                        .id("ai-agent-readfile-path")
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .p(ui_rem(8.0))
                        .rounded(ui_rem(m.radius_sm))
                        .bg(view.theme.term_bg)
                        .border_1()
                        .border_color(border_col)
                        .overflow_x_scroll()
                        .font_family("monospace")
                        .text_size(ui_rem(11.5))
                        .text_color(view.theme.term_fg)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .child(format!("{}{size_note}", resolved_path.display())),
                        )
                        .smooth_scroll(),
                );
            if !rationale.is_empty() {
                card = card.child(render_rationale_block(rationale, view, muted_color, ct));
            }
        }
        PreparedAgentStep::McpTool {
            server_name,
            tool,
            redacted_arguments_preview,
            rationale,
            ..
        } => {
            card = card
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(view.fmt(AiAgentKey::agent_mcp_target(server_name, tool))),
                )
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .text_color(muted_color)
                        .child(view.msg(AiAgentKey::AgentMcpArgsLabel)),
                )
                .child(
                    div()
                        .id("ai-agent-mcp-args-scroll")
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .max_h(ui_rem(140.0))
                        .p(ui_rem(8.0))
                        .rounded(ui_rem(m.radius_sm))
                        .bg(view.theme.term_bg)
                        .border_1()
                        .border_color(border_col)
                        .overflow_y_scroll()
                        .font_family("monospace")
                        .text_size(ui_rem(11.0))
                        .text_color(view.theme.term_fg)
                        .child(redacted_arguments_preview.clone())
                        .smooth_scroll(),
                );
            if !rationale.is_empty() {
                card = card.child(render_rationale_block(rationale, view, muted_color, ct));
            }
        }
    }

    if step.requires_double_confirm() {
        card = card.child(
            Checkbox::new(
                "ai-agent-elevated-chk",
                snap.run.elevated_confirmed,
                IconName::Check,
                ct,
            )
            .label(view.msg(AiAgentKey::AgentCheckboxConfirm))
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleAgentElevatedConfirmed)),
        );
    }

    if let Some(phrase) = step.required_typed_confirmation() {
        let sink_typed = Rc::clone(sink);
        card = card.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(4.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.danger)
                        .child(view.fmt(AiAgentKey::agent_typed_confirm_prompt(phrase))),
                )
                .child(
                    TextInput::new(
                        "ai-agent-typed-confirm-input",
                        snap.typed_confirm_text.clone(),
                        ct,
                    )
                    .placeholder(phrase.to_string())
                    .focused(snap.typed_confirm_focused)
                    .selection(snap.typed_confirm_anchor, snap.typed_confirm_cursor)
                    .size(ControlSize::Sm)
                    .monospace(true)
                    .motion(motion)
                    .on_focus(dispatch(
                        sink,
                        AiMessage::FocusInput(Some(AiInputFocus::AgentTypedConfirm)),
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sink_typed(
                            ACTIONS.message(AiMessage::SetSelection {
                                focus: AiInputFocus::AgentTypedConfirm,
                                anchor,
                                cursor,
                            }),
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }

    card = card.child(Divider::horizontal(ct));

    let approve_variant = if hazard >= CommandHazardLevel::Dangerous {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Primary
    };

    let mut actions = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(
            Button::new(
                "ai-agent-btn-approve",
                view.msg(AiAgentKey::AgentActionApprove),
                ct,
            )
            .variant(approve_variant)
            .size(ControlSize::Sm)
            .icon(IconName::Check)
            .disabled(!can_approve)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::ApproveAgentStep)),
        )
        .child(
            Button::new(
                "ai-agent-btn-reject",
                view.msg(AiAgentKey::AgentActionReject),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Close)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::RejectAgentStep)),
        );

    if let PreparedAgentStep::RunCommand {
        hazard, env_tier, ..
    } = step
    {
        let insert_disabled = (hazard.requires_double_confirm || env_tier.is_elevated())
            && !snap.run.elevated_confirmed;
        actions = actions
            .child(
                Button::new(
                    "ai-agent-btn-insert",
                    view.msg(AiKey::ActionInsertPrompt),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::Terminal)
                .disabled(insert_disabled)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::InsertAgentCommand)),
            )
            .child(
                Button::new("ai-agent-btn-copy", view.msg(CoreKey::CommonCopy), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .icon(IconName::Copy)
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::CopyAgentCommand)),
            );
    }

    card.child(actions).into_any_element()
}

fn render_rationale_block(
    rationale: &str,
    view: &WorkspaceRenderView<'_>,
    muted_color: gpui_kit::Hsla,
    ct: &ComponentTheme,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(2.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted_color)
                .child(view.msg(AiAgentKey::AgentRationaleLabel)),
        )
        .child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text)
                .child(rationale.to_string()),
        )
        .into_any_element()
}

fn render_step_history_card(
    snap: &AiAgentSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let mut rows = div().w_full().flex().flex_col().gap(ui_rem(5.0));
    for rec in &snap.run.steps {
        let mut meta_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(muted_color)
                    .child(format!(
                        "#{} · {}",
                        rec.step_index,
                        view.msg(step_kind_key(rec.kind))
                    )),
            )
            .child(
                Badge::new(view.msg(decision_key(rec.decision)), ct)
                    .tone(decision_tone(rec.decision))
                    .size(ControlSize::Xs),
            );
        if let Some(code) = rec.outcome.as_ref().and_then(|o| o.exit_code) {
            if code == 0 {
                meta_row = meta_row.child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_family("monospace")
                        .text_color(muted_color)
                        .child(view.fmt(AiAgentKey::agent_exit_code(code))),
                );
            } else {
                meta_row = meta_row.child(
                    Badge::new(view.fmt(AiAgentKey::agent_exit_code(code)), ct)
                        .tone(Tone::Danger)
                        .size(ControlSize::Xs),
                );
            }
        }

        let mut item = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .p(ui_rem(6.0))
            .rounded(ui_rem(m.radius_sm))
            .bg(ct.control_bg)
            .border_1()
            .border_color(border_col)
            .flex()
            .flex_col()
            .gap(ui_rem(3.0))
            .child(meta_row)
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .font_family("monospace")
                    .text_color(ct.text)
                    .truncate()
                    .child(rec.target_summary.clone()),
            );

        if let Some(out) = rec
            .outcome
            .as_ref()
            .filter(|o| !o.redacted_output.trim().is_empty())
        {
            let snippet: String = out.redacted_output.chars().take(240).collect();
            item = item.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(10.5))
                    .font_family("monospace")
                    .text_color(muted_color)
                    .child(snippet),
            );
        }
        rows = rows.child(item);
    }

    Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(6.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(view.msg(AiAgentKey::AgentHistoryHeading)),
        )
        .child(rows)
        .into_any_element()
}

fn render_audit_log_card(
    snap: &AiAgentSnapshot,
    view: &WorkspaceRenderView<'_>,
    m: &DensityMetrics,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let controls = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            Button::new(
                "ai-audit-btn-open",
                view.msg(AiAgentKey::AuditActionOpen),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::FileText)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::OpenAuditLog)),
        )
        .child(
            Button::new(
                "ai-audit-btn-refresh",
                view.msg(AiAgentKey::AuditActionRefresh),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::RefreshAuditLog)),
        )
        .child(
            Button::new(
                "ai-audit-btn-clear",
                view.msg(AiAgentKey::AuditActionClear),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Trash)
            .disabled(snap.audit_entries.is_empty())
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::ClearAuditLog)),
        );

    let mut content = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pt(ui_rem(6.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(controls);

    if snap.audit_entries.is_empty() {
        content = content.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(muted_color)
                .child(view.msg(AiAgentKey::AuditEmpty)),
        );
    } else {
        struct AuditRowData {
            decision_label: SharedString,
            decision_tone: Tone,
            meta: String,
            target: String,
        }
        let rows: Rc<Vec<AuditRowData>> = Rc::new(
            snap.audit_entries
                .iter()
                .map(|entry| AuditRowData {
                    decision_label: view.msg(decision_key(entry.decision)),
                    decision_tone: decision_tone(entry.decision),
                    meta: format!(
                        "{} · {} · {}",
                        view.msg(hazard_level_key(entry.hazard_level)),
                        entry.env_tag,
                        entry.outcome
                    ),
                    target: entry.target.clone(),
                })
                .collect(),
        );
        let comp_copy = *ct;
        let radius_sm = m.radius_sm;
        // Wrap the scrollable `VirtualList` in a non-scroll container so Taffy's
        // `flex_col` intrinsic sizing honors `max_h(160)` instead of inflating the
        // audit disclosure card with blank space.
        content = content.child(
            div().w_full().min_w(ui_rem(0.0)).child(
                VirtualList::uniform_measured_item(
                    "ai-audit-list-scroll",
                    rows.len(),
                    move |idx, _, _| {
                        let Some(entry) = rows.get(idx) else {
                            return div().into_any_element();
                        };
                        div()
                            .id(("ai-audit-row", idx))
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .px(ui_rem(6.0))
                            .py(ui_rem(4.0))
                            .rounded(ui_rem(radius_sm))
                            .bg(comp_copy.control_bg)
                            .border_1()
                            .border_color(border_col)
                            .flex()
                            .flex_col()
                            .gap(ui_rem(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(6.0))
                                    .child(
                                        Badge::new(entry.decision_label.clone(), &comp_copy)
                                            .tone(entry.decision_tone)
                                            .size(ControlSize::Xs),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(ui_rem(0.0))
                                            .text_size(ui_rem(10.0))
                                            .text_color(muted_color)
                                            .truncate()
                                            .child(entry.meta.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(10.5))
                                    .font_family("monospace")
                                    .text_color(comp_copy.text)
                                    .truncate()
                                    .child(entry.target.clone()),
                            )
                            .into_any_element()
                    },
                )
                .sizing_behavior(ListSizingBehavior::Infer)
                .row_gap(ui_rem(4.0))
                .motion(motion)
                .w_full()
                .min_w(ui_rem(0.0))
                .max_h(ui_rem(160.0)),
            ),
        );
    }

    Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(4.0)
        .motion(motion)
        .child(
            CollapsibleSection::new(
                "ai-agent-audit-disclosure",
                view.msg(AiAgentKey::AuditHeading),
                snap.audit_expanded,
                IconName::ChevronRight,
                ct,
            )
            .trailing(SharedString::from(format!("{}", snap.audit_entries.len())))
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleAuditLogExpanded))
            .child(content),
        )
        .into_any_element()
}
