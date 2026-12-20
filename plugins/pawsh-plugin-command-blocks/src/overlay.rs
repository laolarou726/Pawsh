//! Non-obtrusive per-pane OSC 133 command block gutter stripes and floating action pills.

use crate::state::{CommandBlocksConfig, format_duration_ms, format_utc_hms};
use gpui::{
    AnyElement, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, div, px,
};
use pawsh_core::{CommandBlockState, CommandBlockVisualSpan};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ControlSize, Divider, IconButton, StatusDot, Tone,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, PaneOverlayContext, ResolvedTheme, WorkspaceRenderView,
    rgb_to_hsla,
};
use std::rc::Rc;

/// Resolves the semantic accent color for an OSC 133 block's current lifecycle state.
pub fn block_accent_color(state: CommandBlockState, theme: &ResolvedTheme) -> Hsla {
    match state {
        CommandBlockState::Prompting => rgb_to_hsla(theme.palette.colors.text_muted, 0.35),
        CommandBlockState::Running => theme.accent,
        CommandBlockState::Finished {
            exit_code: Some(code),
        } if code != 0 => theme.danger,
        CommandBlockState::Finished { .. } => theme.success,
    }
}

/// Renders all visible OSC 133 command block decorations for a single terminal pane.
///
/// Zero-cost bailout when disabled or when `ctx.visible_blocks` is empty.
pub fn render_command_blocks_overlay(
    config: &CommandBlocksConfig,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !config.enabled || ctx.visible_blocks.is_empty() {
        return Vec::new();
    }

    let theme = view.theme.as_ref();
    let line_height = ctx.line_height.max(10.0);
    let padding = ctx.padding.max(0.0);
    let mut elements = Vec::with_capacity(ctx.visible_blocks.len() * 2);

    for block in ctx.visible_blocks {
        let row_span = block
            .end_row
            .saturating_sub(block.start_row)
            .saturating_add(1) as f32;
        let top_px = padding + ctx.scroll_offset_y + block.start_row as f32 * line_height;
        let height_px = (row_span * line_height).max(line_height);
        let accent = block_accent_color(block.state, theme);

        // 1. Left gutter accent stripe (non-interactive)
        if config.show_gutter {
            let stripe_alpha = match block.state {
                CommandBlockState::Prompting => 0.28,
                CommandBlockState::Running => 0.90,
                CommandBlockState::Finished { .. } => {
                    if block.collapsed {
                        0.88
                    } else {
                        0.68
                    }
                }
            };
            let stripe_rgb = match block.state {
                CommandBlockState::Prompting => theme.palette.colors.text_muted,
                CommandBlockState::Running => theme.palette.colors.accent,
                CommandBlockState::Finished {
                    exit_code: Some(code),
                } if code != 0 => theme.palette.colors.danger,
                CommandBlockState::Finished { .. } => theme.palette.colors.success,
            };
            elements.push(
                div()
                    .absolute()
                    .left(px(4.0))
                    .top(px(top_px + 2.0))
                    .w(px(3.0))
                    .h(px((height_px - 4.0).max(4.0)))
                    .rounded_full()
                    .bg(rgb_to_hsla(stripe_rgb, stripe_alpha))
                    .into_any_element(),
            );
        }

        // Skip floating action pill for idle Prompting rows (avoid cluttering empty prompts)
        let show_pill = match block.state {
            CommandBlockState::Prompting => false,
            CommandBlockState::Running => config.show_running_indicator,
            CommandBlockState::Finished { .. } => true,
        };
        if !show_pill {
            continue;
        }

        elements.push(render_block_action_pill(
            block, top_px, accent, config, ctx, view, sink,
        ));
    }

    elements
}

fn render_block_action_pill(
    block: &CommandBlockVisualSpan,
    top_px: f32,
    accent: Hsla,
    config: &CommandBlocksConfig,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = *view.motion;
    let pane_id_u64 = ctx.pane_id.as_u64();
    let padding = ctx.padding.max(0.0);

    let pill_bg = rgb_to_hsla(
        theme.palette.colors.elevated,
        if theme.palette.is_light { 0.94 } else { 0.90 },
    );
    let pill_border = if block.collapsed {
        accent
    } else {
        ct.border_subtle
    };
    let muted_color = ct.text_muted;

    let pane_w = f32::from(ctx.pane_bounds.size.width);
    let show_action_labels = pane_w <= 1.0 || pane_w >= 560.0;
    let show_timestamp_compact = config.show_timestamp && (pane_w <= 1.0 || pane_w >= 460.0);
    let max_pill_w = if pane_w > 1.0 {
        (pane_w - 40.0).max(96.0)
    } else {
        420.0
    };

    let mut pill = div()
        .id(SharedString::from(format!(
            "cmd-block-pill-{pane_id_u64}-{}",
            block.id.0
        )))
        .max_w(px(max_pill_w))
        .h(px(if show_action_labels { 24.0 } else { 22.0 }))
        .px(px(6.0))
        .rounded(px(ct.radius_sm))
        .overflow_hidden()
        .whitespace_nowrap()
        .bg(pill_bg)
        .border_1()
        .border_color(pill_border)
        .shadow(ct.control_shadow())
        .flex()
        .items_center()
        .gap(px(4.0))
        .text_size(px(10.5))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll(|_, _, cx| {
            cx.stop_propagation();
        });

    // Status / Exit code badge
    match block.state {
        CommandBlockState::Running if config.show_running_indicator => {
            pill = pill.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(ct.accent)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        StatusDot::from_tone(Tone::Accent, ct)
                            .size(6.0)
                            .pulsing(
                                SharedString::from(format!(
                                    "cmd-block-run-dot-{pane_id_u64}-{}",
                                    block.id.0
                                )),
                                true,
                            )
                            .motion(motion),
                    )
                    .child(view.t("command_blocks.badge.running").into_owned()),
            );
        }
        CommandBlockState::Finished { exit_code } if config.show_exit_code => {
            let (badge_text, tone) = match exit_code {
                Some(0) => ("✓ 0".to_string(), Tone::Success),
                Some(code) => (format!("✗ {code}"), Tone::Danger),
                None => ("✓".to_string(), Tone::Success),
            };
            pill = pill.child(Badge::new(badge_text, ct).tone(tone).size(ControlSize::Xs));
        }
        _ => {}
    }

    // Execution duration
    if config.show_duration
        && let Some(ms) = block.duration_ms
    {
        pill = pill.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(muted_color)
                .child(format_duration_ms(ms)),
        );
    }

    // Start timestamp (HH:MM:SS) — auto-hidden on narrow panes to avoid obscuring terminal text
    if show_timestamp_compact && block.started_at_unix_ms > 0 {
        pill = pill.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.78))
                .child(format_utc_hms(block.started_at_unix_ms)),
        );
    }

    // Collapsed hidden-lines count badge
    if block.collapsed && block.hidden_lines > 0 {
        let count_str = block.hidden_lines.to_string();
        let collapsed_label = view.t_args(
            "command_blocks.badge.collapsed_lines",
            &[("count", &count_str)],
        );
        pill = pill.child(
            Badge::new(collapsed_label, ct)
                .tone(Tone::Neutral)
                .size(ControlSize::Xs),
        );
    }

    // Subtle divider before interactive buttons
    pill = pill.child(
        div()
            .h(px(11.0))
            .flex_shrink_0()
            .child(Divider::vertical(ct).margin(0.0)),
    );

    // Collapse / Expand toggle button
    let session_id = ctx.session_id;
    let block_id = block.id;
    let collapse_label = if block.collapsed {
        view.t("command_blocks.action.expand").into_owned()
    } else {
        view.t("command_blocks.action.collapse").into_owned()
    };
    let toggle_id = SharedString::from(format!("cmd-block-toggle-{pane_id_u64}-{}", block_id.0));
    let sink_toggle = Rc::clone(sink);
    let on_toggle = move |window: &mut gpui::Window, cx: &mut gpui::App| {
        cx.stop_propagation();
        sink_toggle(
            HostAction::ToggleCommandBlock {
                session_id,
                block_id,
            },
            window,
            cx,
        );
    };
    if show_action_labels {
        let collapse_icon = if block.collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        pill = pill.child(
            Button::new(toggle_id, collapse_label, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(collapse_icon)
                .motion(motion)
                .on_click(on_toggle),
        );
    } else {
        pill = pill.child(
            IconButton::new(toggle_id, IconName::ChevronRight, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(18.0)
                .icon_size(ICON_SM - 2.0)
                .radius(ct.radius_xs)
                .rotate_deg(if block.collapsed { 0.0 } else { 90.0 })
                .animate_rotation(true)
                .tooltip(collapse_label)
                .motion(motion)
                .on_click(on_toggle),
        );
    }

    // Copy Cmd & Copy Output buttons
    if config.show_copy_actions {
        let copy_cmd_label = view.t("command_blocks.action.copy_cmd").into_owned();
        let copy_cmd_id =
            SharedString::from(format!("cmd-block-copy-cmd-{pane_id_u64}-{}", block_id.0));
        let sink_cmd = Rc::clone(sink);
        let on_copy_cmd = move |window: &mut gpui::Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            sink_cmd(
                HostAction::CopyCommandBlock {
                    session_id,
                    block_id,
                    copy_output: false,
                },
                window,
                cx,
            );
        };
        if show_action_labels {
            pill = pill.child(
                Button::new(copy_cmd_id, copy_cmd_label, ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Terminal)
                    .motion(motion)
                    .on_click(on_copy_cmd),
            );
        } else {
            pill = pill.child(
                IconButton::new(copy_cmd_id, IconName::Terminal, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(18.0)
                    .icon_size(ICON_SM - 3.0)
                    .radius(ct.radius_xs)
                    .tooltip(copy_cmd_label)
                    .motion(motion)
                    .on_click(on_copy_cmd),
            );
        }

        let copy_out_label = view.t("command_blocks.action.copy_output").into_owned();
        let copy_out_id =
            SharedString::from(format!("cmd-block-copy-out-{pane_id_u64}-{}", block_id.0));
        let sink_out = Rc::clone(sink);
        let on_copy_out = move |window: &mut gpui::Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            sink_out(
                HostAction::CopyCommandBlock {
                    session_id,
                    block_id,
                    copy_output: true,
                },
                window,
                cx,
            );
        };
        if show_action_labels {
            pill = pill.child(
                Button::new(copy_out_id, copy_out_label, ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Copy)
                    .motion(motion)
                    .on_click(on_copy_out),
            );
        } else {
            pill = pill.child(
                IconButton::new(copy_out_id, IconName::Copy, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(18.0)
                    .icon_size(ICON_SM - 3.0)
                    .radius(ct.radius_xs)
                    .tooltip(copy_out_label)
                    .motion(motion)
                    .on_click(on_copy_out),
            );
        }
    }

    let enter_id = SharedString::from(format!("cmd-block-pill-enter-{pane_id_u64}-{}", block.id.0));
    div()
        .absolute()
        .top(px((top_px + 1.0).max(2.0)))
        .right(px((padding + 10.0).max(18.0)))
        .child(pill.motion_enter(enter_id, &motion, TransitionPreset::Fade))
        .into_any_element()
}
