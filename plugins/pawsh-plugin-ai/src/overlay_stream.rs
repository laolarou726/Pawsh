//! GPUI 0.3 streaming response card, Stop button, and collapsible `<think>` / reasoning
//! disclosure components for `pawsh.ai`.
//!
//! All dimensions use `ui_rem(...)` and `DensityMetrics` and respect High-Contrast borders/text
//! across Dark, Light, and all 4 High-Contrast themes at 1.0x and 1.5x scale in `en` and `zh-CN`.

use crate::PLUGIN_ID;
use crate::i18n::AiKey;
use crate::pricing::{
    MessageUsageRecord, SessionUsageTracker, format_token_count, format_usd_cost,
};
use crate::retry::RetryStatus;
use crate::state::AiMessage;
use crate::streaming::{AiStreamPhase, AiStreamViewState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, CollapsibleSection, ComponentTheme, ControlSize,
    IconButton, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    DensityMetrics, HostActionSink, ICON_SM, IconName, MotionPolicy, WorkspaceRenderView,
    render_icon, ui_rem,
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

/// Parameters for rendering an individual collapsible `<think>` / reasoning disclosure card.
pub struct ReasoningDisclosureProps<'a> {
    pub id_prefix: &'a str,
    pub reasoning_text: &'a str,
    pub is_thinking_live: bool,
    pub expanded: bool,
    pub toggle_msg: AiMessage,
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
    let is_thinking_live = stream.phase == AiStreamPhase::Streaming && stream.is_thinking_active;
    render_reasoning_disclosure_for(
        ReasoningDisclosureProps {
            id_prefix: "ai-reasoning",
            reasoning_text: &stream.reasoning_text,
            is_thinking_live,
            expanded: stream.reasoning_expanded,
            toggle_msg: AiMessage::ToggleReasoningExpanded,
        },
        view,
        ct,
        motion,
        sink,
    )
}

/// Pre-extracted labels allowing [`render_reasoning_disclosure_owned`] inside `'static`
/// virtual-list closures without borrowing [`WorkspaceRenderView`].
#[derive(Clone)]
pub(crate) struct ReasoningStaticLabels {
    pub density: DensityMetrics,
    pub thinking_title: SharedString,
    pub reasoning_title: SharedString,
    pub status_busy: SharedString,
    pub waiting_tokens: SharedString,
    pub locale: pawsh_core::Locale,
}

impl ReasoningStaticLabels {
    pub(crate) fn from_view(view: &WorkspaceRenderView<'_>) -> Self {
        Self {
            density: *view.density(),
            thinking_title: view.msg(AiKey::ReasoningThinkingTitle),
            reasoning_title: view.msg(AiKey::ReasoningTitle),
            status_busy: view.msg(AiKey::StatusBusy),
            waiting_tokens: view.msg(AiKey::StatusWaitingTokens),
            locale: view.i18n.locale(),
        }
    }

    fn format_chars(&self, count: usize) -> SharedString {
        match self.locale {
            pawsh_core::Locale::ZhCn => SharedString::from(format!("{count} 字符")),
            _ => SharedString::from(format!("{count} chars")),
        }
    }
}

/// Reusable collapsible reasoning disclosure keyed by `props.id_prefix`, enabling per-message
/// `<think>` blocks inside multi-turn Chat alongside single-turn modes.
pub fn render_reasoning_disclosure_for(
    props: ReasoningDisclosureProps<'_>,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let labels = ReasoningStaticLabels::from_view(view);
    render_reasoning_disclosure_owned(props, &labels, ct, motion, sink)
}

pub(crate) fn render_reasoning_disclosure_owned(
    props: ReasoningDisclosureProps<'_>,
    labels: &ReasoningStaticLabels,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let m = &labels.density;
    let title = if props.is_thinking_live {
        labels.thinking_title.clone()
    } else {
        labels.reasoning_title.clone()
    };

    let char_count = props.reasoning_text.chars().count();
    let trailing = if char_count > 0 {
        labels.format_chars(char_count)
    } else {
        labels.status_busy.clone()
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

    let display_text = if props.reasoning_text.trim().is_empty() {
        labels.waiting_tokens.to_string()
    } else if props.is_thinking_live {
        format!("{}▍", props.reasoning_text.trim_start())
    } else {
        props.reasoning_text.trim().to_string()
    };

    let scroll_id = SharedString::from(format!("{}-scroll", props.id_prefix));
    let disclosure_id = SharedString::from(format!("{}-disclosure", props.id_prefix));

    let content = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pt(ui_rem(m.form_field_gap))
        .child(
            div()
                .id(scroll_id)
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
                disclosure_id,
                title,
                props.expanded,
                IconName::ChevronRight,
                ct,
            )
            .trailing(trailing)
            .motion(motion)
            .on_toggle(dispatch(sink, props.toggle_msg))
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
        if stream.retry_status.is_some() {
            (view.msg(AiKey::StatusBusy), Tone::Warning)
        } else if stream.is_thinking_active && stream.visible_text.trim().is_empty() {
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
                    if is_streaming {
                        IconName::Activity
                    } else {
                        IconName::Square
                    },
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

    let mut card = Card::new(ct)
        .padding(m.card_pad.min(12.0))
        .gap(m.form_field_gap + 2.0)
        .tone(if is_streaming && stream.retry_status.is_none() {
            Tone::Neutral
        } else {
            Tone::Warning
        })
        .motion(motion)
        .child(header);

    if let Some(retry) = &stream.retry_status {
        card = card.child(render_retry_status_row(retry, view, ct));
    }

    card.child(body).into_any_element()
}

/// Formats a bilingual retry countdown string (`"Rate limited — retrying in 3s (1/3)…"`).
pub fn format_retry_status(retry: &RetryStatus, view: &WorkspaceRenderView<'_>) -> SharedString {
    let secs = retry.display_secs();
    match retry.status_code {
        Some(429) => view.fmt(AiKey::retry_rate_limited(
            secs,
            retry.attempt,
            retry.max_retries,
        )),
        Some(code) => view.fmt(AiKey::retry_server_error(
            code,
            secs,
            retry.attempt,
            retry.max_retries,
        )),
        None => view.fmt(AiKey::retry_network_error(
            secs,
            retry.attempt,
            retry.max_retries,
        )),
    }
}

pub(crate) fn render_retry_status_row(
    retry: &RetryStatus,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
) -> AnyElement {
    render_retry_status_row_owned(format_retry_status(retry, view), view.density(), ct)
}

pub(crate) fn render_retry_status_row_owned(
    status_text: SharedString,
    m: &DensityMetrics,
    ct: &ComponentTheme,
) -> AnyElement {
    let (bg, fg, border) = ct.tone_colors(Tone::Warning);
    let text_col = if ct.high_contrast { ct.text } else { fg };
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        border
    };

    div()
        .id("ai-stream-retry-status")
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(m.list_row_px))
        .py(ui_rem(m.list_row_py))
        .rounded(ui_rem(m.radius_sm))
        .bg(bg)
        .border_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .gap(ui_rem(6.0))
        .child(render_icon(IconName::RefreshCw, ICON_SM, text_col))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_col)
                .child(status_text),
        )
        .into_any_element()
}

/// Formats a compact per-message token usage & optional estimated USD cost badge label.
pub fn format_message_usage_label(
    rec: &MessageUsageRecord,
    view: &WorkspaceRenderView<'_>,
) -> SharedString {
    let u = &rec.usage;
    let cost_str = rec.estimated_cost_usd.map(format_usd_cost);
    if u.input.is_some() || u.output.is_some() {
        let in_s = format_token_count(u.input.unwrap_or(0));
        let out_s = format_token_count(u.output.unwrap_or(0));
        match cost_str {
            Some(c) => view.fmt(AiKey::usage_msg_in_out_cost(&in_s, &out_s, &c)),
            None => view.fmt(AiKey::usage_msg_in_out(&in_s, &out_s)),
        }
    } else {
        let tot_s = format_token_count(u.total.unwrap_or(0));
        match cost_str {
            Some(c) => view.fmt(AiKey::usage_msg_total_cost(&tot_s, &c)),
            None => view.fmt(AiKey::usage_msg_total(&tot_s)),
        }
    }
}

/// Formats a compact per-session cumulative token usage & optional estimated USD cost label.
pub fn format_session_usage_label(
    session: &SessionUsageTracker,
    view: &WorkspaceRenderView<'_>,
) -> SharedString {
    let tot_s = format_token_count(session.total_tokens);
    match session.display_cost_usd() {
        Some(usd) => {
            let mut c = format_usd_cost(usd);
            if session.has_partial_pricing() {
                c.push('+');
            }
            view.fmt(AiKey::usage_session_total_cost(&tot_s, &c))
        }
        None => view.fmt(AiKey::usage_session_total(&tot_s)),
    }
}

/// Renders the compact per-message + per-session token usage and estimated USD cost strip in the
/// AI drawer/overlay. Returns `None` until at least one response reports usage.
pub fn render_usage_cost_strip(
    last_msg: Option<&MessageUsageRecord>,
    session: &SessionUsageTracker,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if last_msg.is_none() && !session.has_usage() {
        return None;
    }
    let m = view.density();
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };

    let mut badges = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));

    if let Some(rec) = last_msg {
        badges = badges.child(
            Badge::new(format_message_usage_label(rec, view), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );
    }

    if session.has_usage() {
        badges = badges.child(
            Badge::new(format_session_usage_label(session, view), ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    let mut row = div()
        .id("ai-usage-cost-strip")
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(m.list_row_px))
        .py(ui_rem(m.list_row_py))
        .rounded(ui_rem(m.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(m.input_gap))
        .child(badges);

    if session.has_usage() {
        row = row.child(
            div().flex_shrink_0().child(
                IconButton::new("ai-btn-reset-session-usage", IconName::RotateCcw, ct)
                    .variant(ButtonVariant::Ghost)
                    .icon_size(ICON_SM)
                    .box_size(20.0)
                    .tooltip(view.msg(AiKey::TooltipResetSessionUsage))
                    .motion(motion)
                    .on_click(dispatch(sink, AiMessage::ResetSessionUsage)),
            ),
        );
    }

    Some(row.into_any_element())
}
