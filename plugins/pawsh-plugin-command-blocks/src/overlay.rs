//! Non-obtrusive per-pane OSC 133 command block gutter stripes and floating action pills.

use crate::state::{
    CommandBlocksConfig, current_unix_ms, format_duration_ms, format_exit_code, format_hms_in_tz,
    format_running_duration_ms,
};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement,
    Pixels, SharedString, Styled, Task, Window, div, px,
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
use std::time::{Duration, Instant};

/// Computes the delay until 15ms past the next whole-second boundary of `elapsed_ms`.
///
/// Landing slightly after the boundary guarantees `SystemTime::now()` has crossed into
/// the next displayed second while self-correcting back to ~`.015s` on subsequent ticks.
#[inline]
pub(crate) fn next_elapsed_tick_delay(elapsed_ms: u64) -> Duration {
    let ms_until_next_sec = 1_000 - (elapsed_ms % 1_000);
    Duration::from_millis(ms_until_next_sec.saturating_add(15))
}

struct LiveElapsedState {
    started_at_unix_ms: u64,
    wake_due: Instant,
    _wake_task: Task<()>,
}

/// Self-updating elapsed runtime label for an actively running OSC 133 command block.
///
/// Uses GPUI `window.with_element_state` so finished, scrolled-out, background-tab, or
/// disabled blocks drop their timer automatically (zero idle wakeups) while visible running
/// commands tick once per second even when reduced motion is enabled.
struct LiveElapsedDuration {
    id: ElementId,
    started_at_unix_ms: u64,
    color: Hsla,
}

impl LiveElapsedDuration {
    fn new(id: impl Into<ElementId>, started_at_unix_ms: u64, color: Hsla) -> Self {
        Self {
            id: id.into(),
            started_at_unix_ms,
            color,
        }
    }
}

impl Element for LiveElapsedDuration {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("LiveElapsedDuration always has an ElementId");
        window.with_element_state(global_id, |state: Option<LiveElapsedState>, window| {
            let elapsed_ms = current_unix_ms().saturating_sub(self.started_at_unix_ms);
            let now_mono = cx.background_executor().now();

            let next_state = match state {
                Some(existing)
                    if existing.started_at_unix_ms == self.started_at_unix_ms
                        && now_mono < existing.wake_due =>
                {
                    existing
                }
                _ => {
                    let delay = next_elapsed_tick_delay(elapsed_ms);
                    let due = now_mono + delay;
                    let view = window.current_view();
                    let task = window.spawn(cx, async move |cx| {
                        loop {
                            let remaining =
                                due.saturating_duration_since(cx.background_executor().now());
                            if remaining.is_zero() {
                                break;
                            }
                            cx.background_executor().timer(remaining).await;
                        }
                        let _ = cx.update(move |_, cx| cx.notify(view));
                    });
                    LiveElapsedState {
                        started_at_unix_ms: self.started_at_unix_ms,
                        wake_due: due,
                        _wake_task: task,
                    }
                }
            };

            let mut rendered = div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(self.color)
                .child(format_running_duration_ms(elapsed_ms))
                .into_any_element();

            ((rendered.request_layout(window, cx), rendered), next_state)
        })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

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

/// Computes a single-row-safe floating pill height (`16..=22px`) that fits inside one
/// terminal row without spilling onto the next row or colliding with adjacent 1-line blocks.
#[inline]
pub(crate) fn compute_pill_height(line_height: f32) -> f32 {
    (line_height - 2.0).clamp(16.0, 22.0)
}

/// Computes `(top_px, height_px)` in grid-local coordinates (`0.0 == grid_top`) for a block's
/// left gutter accent stripe, returning `None` if completely clipped out of `[0, grid_h]`.
#[inline]
pub(crate) fn resolve_gutter_stripe(
    block: &CommandBlockVisualSpan,
    line_height: f32,
    scroll_offset_y: f32,
    grid_h: Option<f32>,
) -> Option<(f32, f32)> {
    let stripe_top = if block.clipped_top {
        // Block continues above row 0 (including into `overscan_top_row`): stay flush with top clip.
        0.0
    } else {
        scroll_offset_y + block.start_row as f32 * line_height + 2.0
    };

    let raw_bottom = scroll_offset_y + (block.end_row as f32 + 1.0) * line_height;
    let stripe_bottom = if block.clipped_bottom {
        grid_h.map_or(raw_bottom, |h| h.max(raw_bottom))
    } else {
        raw_bottom - 2.0
    };

    if grid_h.is_some_and(|h| stripe_top >= h) {
        return None;
    }
    let stripe_h = (stripe_bottom - stripe_top).max(4.0);
    Some((stripe_top, stripe_h))
}

/// Computes the grid-local `top_px` (`0.0 == grid_top`) for a block's floating action pill,
/// returning `None` whenever the pill should be hidden to avoid covering scrolled output or
/// colliding vertically with an earlier pill.
pub(crate) fn resolve_block_pill_top(
    block: &CommandBlockVisualSpan,
    config: &CommandBlocksConfig,
    line_height: f32,
    scroll_offset_y: f32,
    pill_h: f32,
    grid_h: Option<f32>,
    last_pill_bottom: f32,
) -> Option<f32> {
    let show_pill = match block.state {
        CommandBlockState::Prompting => false,
        CommandBlockState::Running => config.show_running_indicator,
        CommandBlockState::Finished { .. } => true,
    };
    if !show_pill {
        return None;
    }

    let center_offset = ((line_height - pill_h) * 0.5).max(0.0);
    let pill_top = if block.clipped_top {
        if block.collapsed {
            // Collapsed block whose prompt scrolled off still shows its summary row at `end_row`;
            // keep the Expand pill anchored to that summary row.
            scroll_offset_y + block.end_row as f32 * line_height + center_offset
        } else if block.header_in_overscan_top && scroll_offset_y > 0.001 {
            // Smoothly glide the header pill off the top edge along with `overscan_top_row`.
            let top = (scroll_offset_y - line_height) + center_offset;
            if top + pill_h <= 0.5 {
                return None;
            }
            top
        } else {
            // Uncollapsed header has scrolled above the viewport: never pin the pill onto row 0!
            return None;
        }
    } else {
        scroll_offset_y + block.start_row as f32 * line_height + center_offset
    };

    if grid_h.is_some_and(|h| pill_top >= h - 1.0) {
        return None;
    }
    if pill_top < last_pill_bottom + 1.0 {
        return None;
    }

    Some(pill_top)
}

/// Renders all visible OSC 133 command block decorations for a single terminal pane.
///
/// Zero-cost bailout when disabled or when `ctx.visible_blocks` is empty. All decorations are
/// wrapped inside a single grid-aligned `overflow_hidden` layer matching `TerminalCanvas`'s
/// vertical `[padding .. pane_h - padding]` clip region so scrolling never bleeds or covers rows.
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
    let pane_h = f32::from(ctx.pane_bounds.size.height);
    let grid_h = (pane_h > padding * 2.0 + 1.0).then_some(pane_h - padding * 2.0);
    let pill_h = compute_pill_height(line_height);
    let local_tz = config.show_timestamp.then(jiff::tz::TimeZone::system);

    let mut layer = div()
        .absolute()
        .top(px(padding))
        .bottom(px(padding))
        .left_0()
        .right_0()
        .overflow_hidden();
    let mut last_pill_bottom = f32::NEG_INFINITY;
    let mut has_children = false;

    for block in ctx.visible_blocks {
        let accent = block_accent_color(block.state, theme);

        // 1. Left gutter accent stripe (non-interactive)
        if config.show_gutter
            && let Some((stripe_top, stripe_h)) =
                resolve_gutter_stripe(block, line_height, ctx.scroll_offset_y, grid_h)
        {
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
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(4.0))
                    .top(px(stripe_top))
                    .w(px(3.0))
                    .h(px(stripe_h))
                    .rounded_full()
                    .bg(rgb_to_hsla(stripe_rgb, stripe_alpha)),
            );
            has_children = true;
        }

        // 2. Floating action pill (strictly anchored to visible header / collapsed summary row)
        let Some(pill_top) = resolve_block_pill_top(
            block,
            config,
            line_height,
            ctx.scroll_offset_y,
            pill_h,
            grid_h,
            last_pill_bottom,
        ) else {
            continue;
        };
        last_pill_bottom = pill_top + pill_h;

        layer = layer.child(render_block_action_pill(
            block,
            pill_top,
            pill_h,
            accent,
            config,
            local_tz.as_ref(),
            ctx,
            view,
            sink,
        ));
        has_children = true;
    }

    if has_children {
        vec![layer.into_any_element()]
    } else {
        Vec::new()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_block_action_pill(
    block: &CommandBlockVisualSpan,
    pill_top: f32,
    pill_h: f32,
    accent: Hsla,
    config: &CommandBlocksConfig,
    local_tz: Option<&jiff::tz::TimeZone>,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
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
    let show_action_labels = pill_h >= 21.0 && (pane_w <= 1.0 || pane_w >= 620.0);
    let show_timestamp_compact = config.show_timestamp && (pane_w <= 1.0 || pane_w >= 460.0);
    let max_pill_w = if pane_w > 1.0 {
        (pane_w - 40.0).max(96.0)
    } else {
        420.0
    };
    let icon_btn_box = (pill_h - 2.0).clamp(14.0, 18.0);
    let icon_glyph_sz = (icon_btn_box - 5.0).clamp(10.0, ICON_SM - 2.0);
    let pill_font_px = if pill_h < 19.0 { 10.0 } else { 10.5 };

    let mut pill = div()
        .id(SharedString::from(format!(
            "cmd-block-pill-{pane_id_u64}-{}",
            block.id.0
        )))
        .max_w(px(max_pill_w))
        .h(px(pill_h))
        .px(px(5.0))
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
        .text_size(px(pill_font_px))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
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
                Some(code) => (format!("✗ {}", format_exit_code(code)), Tone::Danger),
                None => ("✓".to_string(), Tone::Success),
            };
            pill = pill.child(Badge::new(badge_text, ct).tone(tone).size(ControlSize::Xs));
        }
        _ => {}
    }

    // Execution duration: live elapsed runtime while Running, final runtime once Finished
    let mut showed_duration = false;
    if config.show_duration {
        if let Some(ms) = block.duration_ms {
            pill = pill.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(muted_color)
                    .child(format_duration_ms(ms)),
            );
            showed_duration = true;
        } else if block.state == CommandBlockState::Running && block.started_at_unix_ms > 0 {
            pill = pill.child(LiveElapsedDuration::new(
                SharedString::from(format!("cmd-block-live-dur-{pane_id_u64}-{}", block.id.0)),
                block.started_at_unix_ms,
                muted_color,
            ));
            showed_duration = true;
        }
    }

    // Start timestamp (local HH:MM:SS) — auto-hidden on narrow panes to avoid obscuring terminal text
    if show_timestamp_compact
        && block.started_at_unix_ms > 0
        && let Some(tz) = local_tz
    {
        if showed_duration {
            pill = pill.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.45))
                    .child("·"),
            );
        }
        pill = pill.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(rgb_to_hsla(theme.palette.colors.text_muted, 0.78))
                .child(format_hms_in_tz(block.started_at_unix_ms, tz)),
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
            .h(px((pill_h - 6.0).clamp(8.0, 12.0)))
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
    let on_toggle = move |window: &mut Window, cx: &mut App| {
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
                .box_size(icon_btn_box)
                .icon_size(icon_glyph_sz)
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
        let on_copy_cmd = move |window: &mut Window, cx: &mut App| {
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
                    .box_size(icon_btn_box)
                    .icon_size((icon_glyph_sz - 1.0).max(9.0))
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
        let on_copy_out = move |window: &mut Window, cx: &mut App| {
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
                    .box_size(icon_btn_box)
                    .icon_size((icon_glyph_sz - 1.0).max(9.0))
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
        .top(px(pill_top))
        .right(px((padding + 10.0).max(18.0)))
        .child(pill.motion_enter(enter_id, &motion, TransitionPreset::Fade))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, size};
    use pawsh_core::CommandBlockId;
    use std::cell::Cell;
    use std::sync::Arc;

    fn make_span(
        id: u64,
        start_row: u16,
        end_row: u16,
        clipped_top: bool,
        header_in_overscan_top: bool,
        clipped_bottom: bool,
        collapsed: bool,
    ) -> CommandBlockVisualSpan {
        CommandBlockVisualSpan {
            id: CommandBlockId(id),
            start_row,
            end_row,
            clipped_top,
            header_in_overscan_top,
            clipped_bottom,
            state: CommandBlockState::Finished { exit_code: Some(0) },
            duration_ms: Some(42),
            started_at_unix_ms: 0,
            collapsed,
            hidden_lines: if collapsed { 4 } else { 0 },
            command_preview: Arc::from("cargo check"),
        }
    }

    #[test]
    fn pill_placement_hides_clipped_top_glides_overscan_keeps_collapsed_and_prevents_overlap() {
        let cfg = CommandBlocksConfig::default();
        let line_h = 19.0;
        let pill_h = compute_pill_height(line_h);
        assert_eq!(pill_h, 17.0);
        assert!(pill_h <= line_h - 2.0);

        // 1. Uncollapsed block whose header scrolled above viewport must NOT render a sticky pill.
        let clipped = make_span(1, 0, 5, true, false, false, false);
        assert_eq!(
            resolve_block_pill_top(
                &clipped,
                &cfg,
                line_h,
                0.0,
                pill_h,
                Some(200.0),
                f32::NEG_INFINITY
            ),
            None
        );
        // Its left gutter stripe stays flush at y = 0.0 (covering overscan row cleanly).
        let (stripe_top, stripe_h) =
            resolve_gutter_stripe(&clipped, line_h, 8.0, Some(200.0)).unwrap();
        assert_eq!(stripe_top, 0.0);
        assert!((stripe_h - (8.0 + 6.0 * line_h - 2.0)).abs() < 1e-3);

        // 2. Header sitting on overscan top row smoothly glides out while scroll_offset_y > 0.
        let overscan = make_span(2, 0, 5, true, true, false, false);
        assert_eq!(
            resolve_block_pill_top(
                &overscan,
                &cfg,
                line_h,
                0.0,
                pill_h,
                Some(200.0),
                f32::NEG_INFINITY
            ),
            None
        );
        let gliding = resolve_block_pill_top(
            &overscan,
            &cfg,
            line_h,
            10.0,
            pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .expect("overscan header should glide smoothly");
        assert!(gliding < 0.0 && gliding + pill_h > 0.5);

        // 3. Collapsed block whose prompt scrolled off still anchors Expand pill to its summary row.
        let collapsed_clipped = make_span(3, 0, 0, true, false, false, true);
        let collapsed_top = resolve_block_pill_top(
            &collapsed_clipped,
            &cfg,
            line_h,
            0.0,
            pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .expect("collapsed summary row must keep its Expand pill");
        assert!((collapsed_top - 1.0).abs() < 1e-3);

        // 4. Consecutive 1-line blocks at rows 0 and 1 never overlap vertically.
        let row0 = make_span(4, 0, 0, false, false, false, false);
        let row1 = make_span(5, 1, 1, false, false, false, false);
        let top0 = resolve_block_pill_top(
            &row0,
            &cfg,
            line_h,
            0.0,
            pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .unwrap();
        let top1 =
            resolve_block_pill_top(&row1, &cfg, line_h, 0.0, pill_h, Some(200.0), top0 + pill_h)
                .unwrap();
        assert!(top1 >= top0 + pill_h + 1.0);

        // 5. Explicit overlap guard drops a colliding pill on tight line heights (e.g. line_h = 14).
        let tight_line_h = 14.0;
        let tight_pill_h = compute_pill_height(tight_line_h);
        assert_eq!(tight_pill_h, 16.0);
        let t0 = resolve_block_pill_top(
            &row0,
            &cfg,
            tight_line_h,
            0.0,
            tight_pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .unwrap();
        assert_eq!(
            resolve_block_pill_top(
                &row1,
                &cfg,
                tight_line_h,
                0.0,
                tight_pill_h,
                Some(200.0),
                t0 + tight_pill_h,
            ),
            None
        );

        // 6. Clipped bottom gutter extends cleanly through grid bottom.
        let clipped_bottom = make_span(6, 8, 9, false, false, true, false);
        let (_, cb_h) = resolve_gutter_stripe(&clipped_bottom, line_h, 0.0, Some(190.0)).unwrap();
        assert!((cb_h - (190.0 - (8.0 * line_h + 2.0))).abs() < 1e-3);
    }

    struct LiveDurationHarness {
        running: bool,
        started_at_unix_ms: u64,
        render_count: Rc<Cell<usize>>,
    }

    impl Render for LiveDurationHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.render_count.set(self.render_count.get() + 1);
            let mut root = div().size_full();
            if self.running {
                root = root.child(LiveElapsedDuration::new(
                    "test-live-elapsed",
                    self.started_at_unix_ms,
                    gpui::white(),
                ));
            }
            root
        }
    }

    #[gpui::test]
    fn live_elapsed_duration_ticks_while_running_and_stops_when_finished(cx: &mut TestAppContext) {
        let renders = Rc::new(Cell::new(0));
        let started = current_unix_ms().saturating_sub(2_500);
        let win = cx.open_window(size(px(320.0), px(80.0)), {
            let renders = Rc::clone(&renders);
            move |_, _| LiveDurationHarness {
                running: true,
                started_at_unix_ms: started,
                render_count: renders,
            }
        });
        cx.run_until_parked();
        let after_mount = renders.get();
        assert!(after_mount >= 1, "initial mount should render");

        // Advancing past one second boundary triggers an automatic view notify + re-render.
        cx.executor().advance_clock(Duration::from_millis(1_100));
        cx.run_until_parked();
        let after_first_tick = renders.get();
        assert!(
            after_first_tick > after_mount,
            "expected live timer wakeup after 1s (before={after_mount}, after={after_first_tick})"
        );

        // Advancing another second triggers a second automatic tick.
        cx.executor().advance_clock(Duration::from_millis(1_100));
        cx.run_until_parked();
        let after_second_tick = renders.get();
        assert!(
            after_second_tick > after_first_tick,
            "expected subsequent 1s wakeup (before={after_first_tick}, after={after_second_tick})"
        );

        // Transitioning out of Running drops element state and cancels the timer (0 idle wakes).
        win.update(cx, |view, _, cx| {
            view.running = false;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
        let after_finish = renders.get();

        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(
            renders.get(),
            after_finish,
            "finished command must schedule zero idle wakeups"
        );
    }
}
