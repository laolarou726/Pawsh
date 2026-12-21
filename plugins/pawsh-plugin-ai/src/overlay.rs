//! GPUI 0.3 AI Terminal Assistant overlay modal (`pawsh.ai.overlay`).
//!
//! Enforces the strict safety contract visually and interactively:
//! - Every generated/fix command renders in a Preview Card (**never auto-executed**).
//! - When active session tier is `PROD` (red) or `STAGING` (amber), renders a prominent
//!   Elevated Environment Warning banner with a mandatory confirmation checkbox gating both
//!   **Insert into Prompt** and **Run**.
//! - **Run** always requires a two-step explicit confirmation ("Run (Confirm)" -> "Confirm & Run Command").

use crate::PLUGIN_ID;
use crate::config::AiProviderKind;
use crate::providers::{FailedCommandDiagnosis, OutputSummary};
use crate::safety::{AiCommandProposal, ElevatedWarningBanner, UserCommandIntent};
use crate::state::{
    ActiveSessionContext, AiFeedback, AiInputFocus, AiMessage, AiOverlayMode, AiUiState,
    FailedCommandRecord,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ComponentTheme, ControlSize, Divider,
    Modal, SegmentedControl, SegmentedItem, TextInput, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, WorkspaceRenderView};
use std::rc::Rc;

/// Snapshot captured outside the lock before rendering GPUI overlay elements.
pub struct AiOverlaySnapshot {
    pub provider: AiProviderKind,
    pub model: String,
    pub mode: AiOverlayMode,
    pub busy: bool,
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
    pub elevated_confirmed: bool,
    pub run_confirmation_armed: bool,
    pub feedback: Option<AiFeedback>,
}

impl AiOverlaySnapshot {
    pub fn capture(provider: AiProviderKind, model: String, ui: &AiUiState) -> Self {
        let last_failed = ui
            .active_context
            .session_id
            .and_then(|sid| ui.failed_commands.get(&sid).cloned());
        Self {
            provider,
            model,
            mode: ui.mode,
            busy: ui.busy,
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
            elevated_confirmed: ui.elevated_confirmed,
            run_confirmation_armed: ui.run_confirmation_armed,
            feedback: ui.feedback.clone(),
        }
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(HostAction::plugin_message(PLUGIN_ID, msg), window, cx);
    }
}

/// Renders the centered Z5 AI Terminal Assistant overlay modal.
pub fn render_ai_overlay(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 48.0).clamp(320.0, 760.0)
    } else {
        680.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 64.0).clamp(320.0, 680.0)
    } else {
        620.0
    };

    let mode_idx = match snap.mode {
        AiOverlayMode::GenerateCommand => 0,
        AiOverlayMode::ExplainFailed => 1,
        AiOverlayMode::SummarizeOutput => 2,
    };
    let sink_mode = Rc::clone(sink);

    let mode_bar = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            SegmentedControl::new(
                "ai-overlay-mode-seg",
                vec![
                    SegmentedItem::new(view.t("ai.mode.generate").into_owned()),
                    SegmentedItem::new(view.t("ai.mode.explain").into_owned()),
                    SegmentedItem::new(view.t("ai.mode.summarize").into_owned()),
                ],
                mode_idx,
                ct,
            )
            .compact()
            .motion(motion)
            .on_change(move |idx, window, cx| {
                let mode = match idx {
                    1 => AiOverlayMode::ExplainFailed,
                    2 => AiOverlayMode::SummarizeOutput,
                    _ => AiOverlayMode::GenerateCommand,
                };
                sink_mode(
                    HostAction::plugin_message(PLUGIN_ID, AiMessage::SetMode(mode)),
                    window,
                    cx,
                );
            }),
        )
        .child(
            Badge::new(format!("{} · {}", snap.provider.slug(), snap.model), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );

    // Context pills (Shell, OS, CWD, Environment Tier)
    let env_tone = match ElevatedWarningBanner::for_tier(snap.context.env_tier) {
        ElevatedWarningBanner::ProductionRed => Tone::Danger,
        ElevatedWarningBanner::StagingAmber => Tone::Warning,
        ElevatedWarningBanner::None => Tone::Neutral,
    };
    let mut ctx_bar = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Badge::new(
                view.t_args(
                    "ai.context.shell",
                    &[("shell", snap.context.shell.as_prompt_str())],
                ),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.t_args("ai.context.os", &[("os", snap.context.os.as_prompt_str())]),
                ct,
            )
            .tone(Tone::Neutral)
            .size(ControlSize::Xs),
        )
        .child(
            Badge::new(
                view.t_args("ai.context.env", &[("env", snap.context.env_tier.label())]),
                ct,
            )
            .tone(env_tone)
            .size(ControlSize::Xs),
        );
    if let Some(cwd) = snap.context.cwd.as_deref().filter(|s| !s.is_empty()) {
        ctx_bar = ctx_bar.child(
            Badge::new(view.t_args("ai.context.cwd", &[("cwd", cwd)]), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    let mut body = div()
        .w_full()
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(mode_bar)
        .child(ctx_bar);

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

    match snap.mode {
        AiOverlayMode::GenerateCommand => {
            body = body.child(render_generate_section(snap, view, ct, motion, sink));
            if let Some(proposal) = &snap.proposal {
                body = body.child(render_command_preview_card(
                    proposal,
                    snap.elevated_confirmed,
                    snap.run_confirmation_armed,
                    view,
                    ct,
                    motion,
                    sink,
                ));
            }
        }
        AiOverlayMode::ExplainFailed => {
            body = body.child(render_explain_failed_section(snap, view, ct, motion, sink));
            if let Some(diag) = &snap.diagnosis {
                body = body.child(
                    Card::new(ct)
                        .gap(6.0)
                        .motion(motion)
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(view.t("ai.preview.diagnosis").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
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
            if let Some(summary) = &snap.summary {
                body = body.child(render_summary_card(summary, view, ct, motion));
            }
        }
    }

    Modal::new("ai-assistant-modal", ct)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.t("ai.overlay.title").into_owned())
        .icon(IconName::Sparkles)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("ai.action.close").into_owned())
        .motion(motion)
        .on_dismiss(dispatch(sink, AiMessage::CloseOverlay))
        .child(body)
        .into_any_element()
}

fn render_generate_section(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sink_sel = Rc::clone(sink);
    let btn_label = if snap.busy {
        view.t("ai.status.busy").into_owned()
    } else {
        view.t("ai.action.generate").into_owned()
    };
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                TextInput::new("ai-prompt-input", snap.prompt_text.clone(), ct)
                    .placeholder(view.t("ai.placeholder.prompt").into_owned())
                    .focused(snap.prompt_focused)
                    .selection(snap.prompt_anchor, snap.prompt_cursor)
                    .size(ControlSize::Md)
                    .motion(motion)
                    .on_focus(dispatch(
                        sink,
                        AiMessage::FocusInput(Some(AiInputFocus::Prompt)),
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sink_sel(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                AiMessage::SetSelection {
                                    focus: AiInputFocus::Prompt,
                                    anchor,
                                    cursor,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(
            Button::new("ai-btn-generate", btn_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Md)
                .icon(IconName::Sparkles)
                .disabled(snap.busy)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::SubmitGenerate)),
        )
        .into_any_element()
}

fn render_explain_failed_section(
    snap: &AiOverlaySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let btn_label = if snap.busy {
        view.t("ai.status.busy").into_owned()
    } else {
        view.t("ai.action.explain_fix").into_owned()
    };

    if let Some(rec) = &snap.last_failed {
        Card::new(ct)
            .gap(8.0)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.0))
                            .font_family("monospace")
                            .text_color(ct.text)
                            .truncate()
                            .child(view.t_args(
                                "ai.failed.last_command",
                                &[("code", &rec.exit_code.to_string()), ("cmd", &rec.command)],
                            )),
                    )
                    .child(
                        Button::new("ai-btn-explain-failed", btn_label, ct)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Zap)
                            .disabled(snap.busy)
                            .motion(motion)
                            .on_click(dispatch(sink, AiMessage::SubmitExplainFailed)),
                    ),
            )
            .into_any_element()
    } else {
        Banner::new(
            "ai-no-failed-cmd",
            view.t("ai.failed.none").into_owned(),
            ct,
        )
        .tone(Tone::Neutral)
        .motion(motion)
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
    let btn_label = if snap.busy {
        view.t("ai.status.busy").into_owned()
    } else {
        view.t("ai.action.summarize").into_owned()
    };
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                TextInput::new("ai-output-input", snap.output_text.clone(), ct)
                    .placeholder(view.t("ai.placeholder.output").into_owned())
                    .focused(snap.output_focused)
                    .selection(snap.output_anchor, snap.output_cursor)
                    .size(ControlSize::Md)
                    .motion(motion)
                    .on_focus(dispatch(
                        sink,
                        AiMessage::FocusInput(Some(AiInputFocus::OutputText)),
                    ))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sink_sel(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                AiMessage::SetSelection {
                                    focus: AiInputFocus::OutputText,
                                    anchor,
                                    cursor,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
            ),
        )
        .child(
            Button::new("ai-btn-summarize", btn_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Md)
                .icon(IconName::Sparkles)
                .disabled(snap.busy)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::SubmitSummarize)),
        )
        .into_any_element()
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
                    view.t("ai.safety.prod_body").into_owned(),
                    ct,
                )
                .title(view.t("ai.safety.prod_title").into_owned())
                .tone(Tone::Danger)
                .motion(motion),
            );
        }
        ElevatedWarningBanner::StagingAmber => {
            card = card.child(
                Banner::new(
                    "ai-staging-warning-banner",
                    view.t("ai.safety.staging_body").into_owned(),
                    ct,
                )
                .title(view.t("ai.safety.staging_title").into_owned())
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
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(view.t("ai.preview.heading").into_owned()),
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
                .p(px(10.0))
                .rounded(px(ct.radius_sm))
                .bg(view.theme.term_bg)
                .border_1()
                .border_color(ct.border_subtle)
                .overflow_x_scroll()
                .font_family("monospace")
                .text_size(px(12.5))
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
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(view.t("ai.preview.explanation").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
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
            .label(view.t("ai.safety.confirm_elevated").into_owned())
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleElevatedConfirmed)),
        );
    }

    card = card.child(Divider::horizontal(ct));

    // Action row: Insert into Prompt (no Enter), Copy, or two-step Run (Requires Explicit Confirmation)
    let mut actions = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Button::new(
                "ai-btn-insert-prompt",
                view.t("ai.action.insert_prompt").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Terminal)
            .disabled(action_blocked)
            .motion(motion)
            .on_click(dispatch(
                sink,
                AiMessage::ExecuteIntent(UserCommandIntent::InsertIntoPrompt {
                    elevated_confirmed,
                }),
            )),
        )
        .child(
            Button::new("ai-btn-copy-cmd", view.t("ai.action.copy").into_owned(), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Copy)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    AiMessage::ExecuteIntent(UserCommandIntent::CopyToClipboard),
                )),
        );

    if run_confirmation_armed {
        actions = actions
            .child(
                Button::new(
                    "ai-btn-run-confirm",
                    view.t("ai.action.run_confirm").into_owned(),
                    ct,
                )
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
                Button::new(
                    "ai-btn-run-cancel",
                    view.t("ai.action.cancel").into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, AiMessage::CancelRunConfirmation)),
            );
    } else {
        actions = actions.child(
            Button::new(
                "ai-btn-run-arm",
                view.t("ai.action.run_arm").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Zap)
            .disabled(action_blocked)
            .motion(motion)
            .on_click(dispatch(sink, AiMessage::ArmRunConfirmation)),
        );
    }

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
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text)
                .child(view.t("ai.summary.heading").into_owned()),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(ct.text)
                .child(summary.summary.clone()),
        );

    if !summary.root_causes.is_empty() {
        card = card.child(render_bullet_section(
            "root-causes",
            &view.t("ai.summary.root_causes"),
            &summary.root_causes,
            Tone::Danger,
            ct,
        ));
    }
    if !summary.key_metrics.is_empty() {
        card = card.child(render_bullet_section(
            "metrics",
            &view.t("ai.summary.metrics"),
            &summary.key_metrics,
            Tone::Accent,
            ct,
        ));
    }
    if !summary.next_steps.is_empty() {
        card = card.child(render_bullet_section(
            "next-steps",
            &view.t("ai.summary.next_steps"),
            &summary.next_steps,
            Tone::Success,
            ct,
        ));
    }

    card.into_any_element()
}

fn render_bullet_section(
    section_id: &'static str,
    heading: &str,
    items: &[String],
    tone: Tone,
    ct: &ComponentTheme,
) -> AnyElement {
    let (_, fg, _) = ct.tone_colors(tone);
    let mut col = div().w_full().flex().flex_col().gap(px(3.0)).child(
        div()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(fg)
            .child(heading.to_string()),
    );
    for (idx, item) in items.iter().enumerate() {
        col = col.child(
            div()
                .id(SharedString::from(format!(
                    "ai-sum-item-{section_id}-{idx}"
                )))
                .text_size(px(11.5))
                .text_color(ct.text)
                .child(format!("• {item}")),
        );
    }
    col.into_any_element()
}
