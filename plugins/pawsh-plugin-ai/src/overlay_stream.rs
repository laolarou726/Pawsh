//! GPUI 0.3 streaming response card, Stop button, and collapsible `<think>` / reasoning
//! disclosure components for `pawsh.ai`.
//!
//! All dimensions use `ui_rem(...)` and `DensityMetrics` and respect High-Contrast borders/text
//! across Dark, Light, and all 4 High-Contrast themes at 1.0x and 1.5x scale in `en` and `zh-CN`.

use crate::PLUGIN_ID;
use crate::i18n::AiKey;
use crate::state::AiMessage;
use crate::streaming::{AiStreamPhase, AiStreamViewState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, CollapsibleSection, ComponentTheme, ControlSize, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, MotionPolicy, WorkspaceRenderView, render_icon, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Prominent, accessible Stop button rendered while an AI stream is actively running.
pub fn render_stop_button(
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    Button::new("ai-btn-stop-stream", view.msg(AiKey::ActionStop), ct)
        .variant(ButtonVariant::Danger)
        .size(ControlSize::Sm)
        .icon(IconName::Square)
        .tooltip_with_shortcut(view.msg(AiKey::TooltipStopStreaming), "Esc")
        .motion(motion)
        .on_click(dispatch(sink, AiMessage::StopStreaming))
        .into_any_element()
}

/// Collapsible `<think>` / structured reasoning disclosure section (collapsed by default).
///
/// Displays "Thinking…" while reasoning tokens are actively streaming and switches to
/// "Reasoning" with character count once complete or stopped.
pub fn render_reasoning_disclosure(
    stream: &AiStreamViewState,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = view.density();
    let is_thinking_live = stream.phase == AiStreamPhase::Streaming && stream.is_thinking_active;
    let title = if is_thinking_live {
        view.msg(AiKey::ReasoningThinkingTitle)
    } else {
        view.msg(AiKey::ReasoningTitle)
    };

    let char_count = stream.reasoning_char_count();
    let trailing = if char_count > 0 {
        view.fmt(AiKey::reasoning_chars(char_count))
    } else {
        view.msg(AiKey::StatusBusy)
    };

    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let text_col = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let display_text = if stream.reasoning_text.trim().is_empty() {
        view.msg(AiKey::StatusWaitingTokens).to_string()
    } else if is_thinking_live {
        format!("{}▍", stream.reasoning_text.trim_start())
    } else {
        stream.reasoning_text.trim().to_string()
    };

    let content = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pt(ui_rem(m.form_field_gap))
        .child(
            div()
                .id("ai-reasoning-scroll")
                .w_full()
                .min_w(ui_rem(0.0))
                .max_h(ui_rem(180.0))
                .p(ui_rem(m.card_pad.min(10.0)))
                .rounded(ui_rem(m.radius_sm))
                .bg(ct.control_bg)
                .border_1()
                .border_color(border_col)
                .overflow_y_scroll()
                .text_size(ui_rem(11.0))
                .text_color(text_col)
                .child(display_text)
                .smooth_scroll(),
        );

    Card::new(ct)
        .padding(m.card_pad.min(10.0))
        .gap(m.form_field_gap)
        .motion(motion)
        .child(
            CollapsibleSection::new(
                "ai-reasoning-disclosure",
                title,
                stream.reasoning_expanded,
                IconName::ChevronRight,
                ct,
            )
            .trailing(trailing)
            .motion(motion)
            .on_toggle(dispatch(sink, AiMessage::ToggleReasoningExpanded))
            .child(content),
        )
        .into_any_element()
}

/// Live incremental response card shown while streaming OR preserving partial text after Stop.
pub fn render_streaming_response_card(
    stream: &AiStreamViewState,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let m = view.density();
    let is_streaming = stream.phase == AiStreamPhase::Streaming;
    let heading = if is_streaming {
        view.msg(AiKey::StreamLiveHeading)
    } else {
        view.msg(AiKey::StreamPartialHeading)
    };

    let (badge_label, badge_tone) = if is_streaming {
        if stream.is_thinking_active && stream.visible_text.trim().is_empty() {
            (view.msg(AiKey::ReasoningThinkingTitle), Tone::Accent)
        } else {
            (view.msg(AiKey::StatusStreaming), Tone::Accent)
        }
    } else {
        (view.msg(AiKey::StatusStopped), Tone::Warning)
    };

    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let muted_col = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let header = div()
        .w_full()
        .min_w(ui_rem(0.0))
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
                    IconName::Sparkles,
                    ICON_SM,
                    if is_streaming { ct.accent } else { ct.warning },
                ))
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(heading),
                ),
        )
        .child(
            Badge::new(badge_label, ct)
                .tone(badge_tone)
                .size(ControlSize::Xs),
        );

    let trimmed_visible = stream.visible_text.trim_start();
    let body = if !trimmed_visible.is_empty() {
        let content = if is_streaming {
            format!("{trimmed_visible}▍")
        } else {
            trimmed_visible.trim_end().to_string()
        };
        div()
            .id("ai-stream-output-scroll")
            .w_full()
            .min_w(ui_rem(0.0))
            .max_h(ui_rem(220.0))
            .p(ui_rem(m.card_pad.min(10.0)))
            .rounded(ui_rem(m.radius_sm))
            .bg(view.theme.term_bg)
            .border_1()
            .border_color(border_col)
            .overflow_y_scroll()
            .font_family("monospace")
            .text_size(ui_rem(11.5))
            .text_color(view.theme.term_fg)
            .child(content)
            .smooth_scroll()
            .into_any_element()
    } else if is_streaming {
        div()
            .text_size(ui_rem(11.5))
            .text_color(muted_col)
            .child(if stream.is_thinking_active {
                view.msg(AiKey::ReasoningThinkingTitle)
            } else {
                view.msg(AiKey::StatusWaitingTokens)
            })
            .into_any_element()
    } else {
        div()
            .text_size(ui_rem(11.5))
            .text_color(muted_col)
            .child(view.msg(AiKey::StatusStoppedEmpty))
            .into_any_element()
    };

    Card::new(ct)
        .padding(m.card_pad.min(12.0))
        .gap(m.form_field_gap + 2.0)
        .tone(if is_streaming {
            Tone::Neutral
        } else {
            Tone::Warning
        })
        .motion(motion)
        .child(header)
        .child(body)
        .into_any_element()
}
