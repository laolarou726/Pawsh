//! Non-obtrusive per-pane OSC 133 command block gutter stripes and floating action pills.

use crate::i18n::CommandBlocksKey;
use crate::state::{
    CommandBlocksConfig, format_exit_code, format_hms_in_tz, format_running_duration_ms,
};
use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, MouseButton, ParentElement,
    Pixels, SharedString, Styled, Task, Window, div, px, size,
};
use pawsh_core::{CommandBlockState, CommandBlockVisualSpan};
use pawsh_plugin_api::{CommandId, CommandRegistry, HostAction};
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, Divider, IconButton, StatusDot, Tone,
};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, PaneOverlayContext, ResolvedTheme, UiScale,
    ViewportScaleMetrics, WorkspaceRenderView, rgb_to_hsla,
};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Cached host local timezone so OSC 133 block rendering never re-queries
/// `jiff::tz::TimeZone::system()` on every workbench render frame.
#[inline]
fn cached_system_tz() -> &'static jiff::tz::TimeZone {
    static SYSTEM_TZ: OnceLock<jiff::tz::TimeZone> = OnceLock::new();
    SYSTEM_TZ.get_or_init(jiff::tz::TimeZone::system)
}

/// Packs `(pane_id, block_id)` into a deterministic 64-bit key for allocation-free
/// `ElementId::from((&'static str, u64))` tuple element identifiers.
#[inline]
const fn block_element_key(pane_id: u64, block_id: u64) -> u64 {
    pane_id.wrapping_shl(32) ^ (block_id & 0xFFFF_FFFF) ^ (block_id >> 32)
}

/// Command ID exposed by the optional `pawsh.ai` plugin for diagnosing failed OSC 133 blocks.
pub const CMD_AI_EXPLAIN_FAILED_COMMAND: &str = "pawsh.ai.explain_failed_command";

/// Returns `true` when an OSC 133 command block finished with a non-empty command line
/// and can be re-executed safely via [`HostAction::RerunCommandBlock`] (always routed
/// through Core's active `ON_COMMAND_INTERCEPT` / `env_isolation` command guard).
#[inline]
#[must_use]
pub fn should_show_rerun_button(state: CommandBlockState, command_preview: &str) -> bool {
    matches!(state, CommandBlockState::Finished { .. }) && !command_preview.trim().is_empty()
}

/// Returns `true` when an OSC 133 command block finished with a non-zero exit code AND the
/// optional `pawsh.ai` plugin is actively registered in [`CommandRegistry`].
///
/// Strictly decoupled at Layer 3: returns `false` when `pawsh.ai` is disabled by default or
/// omitted from the build, guaranteeing zero UI clutter and zero compile-time coupling.
#[inline]
#[must_use]
pub fn should_show_explain_fix_button(
    state: CommandBlockState,
    commands: &CommandRegistry,
) -> bool {
    matches!(
        state,
        CommandBlockState::Finished {
            exit_code: Some(code)
        } if code != 0
    ) && commands
        .get(&CommandId::from(CMD_AI_EXPLAIN_FAILED_COMMAND))
        .is_some()
}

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
            let elapsed_ms =
                pawsh_core::time::unix_epoch_ms().saturating_sub(self.started_at_unix_ms);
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
#[cfg(test)]
#[inline]
pub(crate) fn compute_pill_height(line_height: f32) -> f32 {
    compute_pill_height_scaled(line_height, UiScale::default())
}

/// Computes a floating pill height scaled by [`UiScale`] (`0.75..=2.0`) while preferring to stay
/// readable when the user zooms the overall UI independently of the terminal font size.
#[inline]
pub(crate) fn compute_pill_height_scaled(line_height: f32, scale: UiScale) -> f32 {
    let min_h = scale.to_px_f32(16.0);
    let max_h = scale.to_px_f32(24.0);
    (line_height - 2.0).clamp(min_h, max_h)
}

/// Computes the right-edge offset in logical pixels for a floating command block action pill,
/// keeping a clean margin beside either the standard overlay scrollbar or an active custom
/// scrollbar/minimap rail (`scrollbar_inset_px > 0`).
#[inline]
pub(crate) fn resolve_pill_right_px(padding: f32, scrollbar_inset_px: f32) -> f32 {
    let pad = if padding.is_finite() {
        padding.max(0.0)
    } else {
        0.0
    };
    let sb = if scrollbar_inset_px.is_finite() {
        scrollbar_inset_px.max(0.0)
    } else {
        0.0
    };
    if sb > 0.0 {
        sb + pad.max(12.0)
    } else {
        (pad + 10.0).max(18.0)
    }
}

/// Computes `(pill_right, max_pill_w, show_action_labels, show_timestamp_compact)` for a
/// floating command block pill, accounting for any active minimap/scrollbar inset.
#[cfg(test)]
#[inline]
pub(crate) fn resolve_pill_horizontal_budget(
    pane_w: f32,
    padding: f32,
    scrollbar_inset_px: f32,
    pill_h: f32,
    show_timestamp: bool,
) -> (f32, f32, bool, bool) {
    resolve_pill_horizontal_budget_scaled(
        pane_w,
        padding,
        scrollbar_inset_px,
        pill_h,
        show_timestamp,
        UiScale::default(),
    )
}

#[inline]
pub(crate) fn resolve_pill_horizontal_budget_scaled(
    pane_w: f32,
    padding: f32,
    scrollbar_inset_px: f32,
    pill_h: f32,
    show_timestamp: bool,
    scale: UiScale,
) -> (f32, f32, bool, bool) {
    let sb = if scrollbar_inset_px.is_finite() {
        scrollbar_inset_px.max(0.0)
    } else {
        0.0
    };
    let pill_right = resolve_pill_right_px(padding, sb);
    let has_pane_w = pane_w > 1.0;
    let effective_pane_w = if has_pane_w {
        (pane_w - sb).max(0.0)
    } else {
        0.0
    };
    let pane_metrics = ViewportScaleMetrics::new(size(px(effective_pane_w), px(0.0)), scale);
    let show_action_labels =
        scale.to_design(pill_h) >= 21.0 && (!has_pane_w || pane_metrics.design_width() >= 620.0);
    let show_timestamp_compact =
        show_timestamp && (!has_pane_w || pane_metrics.design_width() >= 460.0);
    let max_pill_w = if has_pane_w {
        let preferred = (pane_w - pill_right - 22.0).max(scale.to_px_f32(96.0));
        preferred.min((pane_w - pill_right - 12.0).max(32.0))
    } else {
        scale.to_px_f32(420.0)
    };
    (
        pill_right,
        max_pill_w,
        show_action_labels,
        show_timestamp_compact,
    )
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
    let lh = if line_height.is_finite() {
        line_height.max(10.0)
    } else {
        10.0
    };
    let scroll_y = if scroll_offset_y.is_finite() {
        scroll_offset_y
    } else {
        0.0
    };
    let stripe_top = if block.clipped_top {
        // Block continues above row 0 (including into `overscan_top_row`): stay flush with top clip.
        0.0
    } else {
        scroll_y + f32::from(block.start_row) * lh + 2.0
    };

    let raw_bottom = scroll_y + (f32::from(block.end_row) + 1.0) * lh;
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
/// pinning uncollapsed `clipped_top` blocks sticky to row 0 (without sub-pixel jitter) and
/// returning `None` whenever the pill should be hidden to avoid colliding vertically with an
/// earlier pill or falling outside the grid height.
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

    let lh = if line_height.is_finite() {
        line_height.max(10.0)
    } else {
        10.0
    };
    let scroll_y = if scroll_offset_y.is_finite() {
        scroll_offset_y
    } else {
        0.0
    };
    let center_offset = ((lh - pill_h) * 0.5).max(0.0);
    let pill_top = if block.clipped_top {
        if block.collapsed {
            // Collapsed block whose prompt scrolled off still shows its summary row at `end_row`;
            // keep the Expand pill anchored to that summary row.
            scroll_y + f32::from(block.end_row) * lh + center_offset
        } else {
            // Uncollapsed header scrolled above the viewport: pin the pill sticky at the top row
            // without adding `scroll_offset_y` so it stays steady during sub-pixel smooth scrolling
            // and hands off cleanly with 0.0px delta at `start_row == 0, scroll_offset_y == 0.0`.
            center_offset
        }
    } else {
        scroll_y + f32::from(block.start_row) * lh + center_offset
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
    let line_height = if ctx.line_height.is_finite() {
        ctx.line_height.max(10.0)
    } else {
        10.0
    };
    let scroll_offset_y = if ctx.scroll_offset_y.is_finite() {
        ctx.scroll_offset_y
    } else {
        0.0
    };
    let padding = if ctx.padding.is_finite() {
        ctx.padding.max(0.0)
    } else {
        0.0
    };
    let pane_h = f32::from(ctx.pane_bounds.size.height);
    let grid_h = (pane_h > padding * 2.0 + 1.0).then_some(pane_h - padding * 2.0);
    let scale = view.scale();
    let pill_h = compute_pill_height_scaled(line_height, scale);
    let local_tz = config.show_timestamp.then(cached_system_tz);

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
                resolve_gutter_stripe(block, line_height, scroll_offset_y, grid_h)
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

        // 2. Floating action pill (sticks to top for clipped_top blocks; anchors to summary row when collapsed)
        let Some(pill_top) = resolve_block_pill_top(
            block,
            config,
            line_height,
            scroll_offset_y,
            pill_h,
            grid_h,
            last_pill_bottom,
        ) else {
            continue;
        };
        last_pill_bottom = pill_top + pill_h;

        layer = layer.child(render_block_action_pill(
            block, pill_top, pill_h, accent, config, local_tz, ctx, view, sink,
        ));
        has_children = true;
    }

    if has_children {
        vec![layer.into_any_element()]
    } else {
        Vec::new()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "action pill renderer takes block span, layout geometry, accent, config, timezone, overlay context, view, and sink"
)]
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
    let block_key = block_element_key(pane_id_u64, block.id.0);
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

    let scale = view.scale();
    let density = view.density();
    let pane_w = f32::from(ctx.pane_bounds.size.width);
    let (pill_right, max_pill_w, show_action_labels, show_timestamp_compact) =
        resolve_pill_horizontal_budget_scaled(
            pane_w,
            padding,
            ctx.scrollbar_inset_px,
            pill_h,
            config.show_timestamp,
            scale,
        );
    let unscaled_pill_h = scale.to_design(pill_h);
    let icon_btn_box = (unscaled_pill_h - 2.0).clamp(14.0, 18.0);
    let icon_glyph_sz = (icon_btn_box - 5.0).clamp(10.0, ICON_SM - 2.0);
    let pill_font_px = if unscaled_pill_h < 19.0 { 10.0 } else { 10.5 };
    let xs_metrics = density.control(ControlSize::Xs);
    let pill_gap_px = density.input_gap.clamp(3.0, 4.0);
    let pill_pad_x = xs_metrics.padding_x.clamp(4.0, 5.0);

    let mut pill = div()
        .id(ElementId::from(("cmd-block-pill", block_key)))
        .max_w(px(max_pill_w))
        .h(px(pill_h))
        .px(ui_rem(pill_pad_x))
        .rounded(ui_rem(ct.radius_sm))
        .overflow_hidden()
        .whitespace_nowrap()
        .bg(pill_bg)
        .border_1()
        .border_color(pill_border)
        .shadow(ct.control_shadow())
        .flex()
        .items_center()
        .gap(ui_rem(pill_gap_px))
        .text_size(ui_rem(pill_font_px))
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| {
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
                    .gap(ui_rem(4.0))
                    .text_color(ct.accent)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        StatusDot::from_tone(Tone::Accent, ct)
                            .size(6.0)
                            .pulsing(ElementId::from(("cmd-block-run-dot", block_key)), true)
                            .motion(motion),
                    )
                    .child(view.msg(CommandBlocksKey::BadgeRunning)),
            );
        }
        CommandBlockState::Finished { exit_code } if config.show_exit_code => {
            let (badge_text, fg) = match exit_code {
                Some(0) => (SharedString::new_static("✓ 0"), ct.success),
                Some(code) => (
                    SharedString::from(format!("✗ {}", format_exit_code(code))),
                    ct.danger,
                ),
                None => (SharedString::new_static("✓"), ct.success),
            };
            pill = pill.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(badge_text),
            );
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
                    .child(pawsh_core::format_duration_ms(ms)),
            );
            showed_duration = true;
        } else if block.state == CommandBlockState::Running && block.started_at_unix_ms > 0 {
            pill = pill.child(LiveElapsedDuration::new(
                ElementId::from(("cmd-block-live-dur", block_key)),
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

    // Collapsed hidden-lines count
    if block.collapsed && block.hidden_lines > 0 {
        let collapsed_label = view.fmt(CommandBlocksKey::badge_collapsed_lines(block.hidden_lines));
        pill = pill.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(muted_color)
                .child(collapsed_label),
        );
    }

    // Subtle divider before interactive buttons
    pill = pill.child(
        div()
            .h(ui_rem((unscaled_pill_h - 6.0).clamp(8.0, 12.0)))
            .flex_shrink_0()
            .child(Divider::vertical(ct).margin(0.0)),
    );

    // Collapse / Expand toggle button
    let session_id = ctx.session_id;
    let block_id = block.id;
    let collapse_label = if block.collapsed {
        view.msg(CommandBlocksKey::ActionExpand)
    } else {
        view.msg(CommandBlocksKey::ActionCollapse)
    };
    let toggle_id = ElementId::from(("cmd-block-toggle", block_key));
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
        let copy_cmd_label = view.msg(CommandBlocksKey::ActionCopyCmd);
        let copy_cmd_id = ElementId::from(("cmd-block-copy-cmd", block_key));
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

        let copy_out_label = view.msg(CommandBlocksKey::ActionCopyOutput);
        let copy_out_id = ElementId::from(("cmd-block-copy-out", block_key));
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

    // Rerun command button on finished blocks (ALWAYS routed through Core's env-isolation guard)
    if should_show_rerun_button(block.state, &block.command_preview) {
        let rerun_label = view.msg(CommandBlocksKey::ActionRerun);
        let rerun_id = ElementId::from(("cmd-block-rerun", block_key));
        let sink_rerun = Rc::clone(sink);
        let on_rerun = move |window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            sink_rerun(
                HostAction::RerunCommandBlock {
                    session_id,
                    block_id,
                },
                window,
                cx,
            );
        };
        if show_action_labels {
            pill = pill.child(
                Button::new(rerun_id, rerun_label.clone(), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Play)
                    .a11y_label(rerun_label.clone())
                    .tooltip(rerun_label)
                    .motion(motion)
                    .on_click(on_rerun),
            );
        } else {
            pill = pill.child(
                IconButton::new(rerun_id, IconName::Play, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(icon_btn_box)
                    .icon_size((icon_glyph_sz - 1.0).max(9.0))
                    .radius(ct.radius_xs)
                    .a11y_label(rerun_label.clone())
                    .tooltip(rerun_label)
                    .motion(motion)
                    .on_click(on_rerun),
            );
        }
    }

    // Optional AI "Explain & Fix" trigger on failed blocks (ONLY visible when `pawsh.ai` is enabled!)
    if should_show_explain_fix_button(block.state, view.commands) {
        let explain_label = view.msg(CommandBlocksKey::ActionExplainFix);
        let explain_id = ElementId::from(("cmd-block-ai-explain", block_key));
        let sink_explain = Rc::clone(sink);
        let on_explain = move |window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let cmd_id = CommandId::from(format!(
                "{CMD_AI_EXPLAIN_FAILED_COMMAND}:{session_id}:{}",
                block_id.0
            ));
            sink_explain(HostAction::invoke_command(cmd_id), window, cx);
        };
        if show_action_labels {
            pill = pill.child(
                Button::new(explain_id, explain_label, ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Bug)
                    .motion(motion)
                    .on_click(on_explain),
            );
        } else {
            pill = pill.child(
                IconButton::new(explain_id, IconName::Bug, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(icon_btn_box)
                    .icon_size((icon_glyph_sz - 1.0).max(9.0))
                    .radius(ct.radius_xs)
                    .tooltip(explain_label)
                    .motion(motion)
                    .on_click(on_explain),
            );
        }
    }

    let enter_id = ElementId::from(("cmd-block-pill-enter", block_key));
    div()
        .absolute()
        .top(px(pill_top))
        .right(px(pill_right))
        .child(pill.motion_enter(enter_id, &motion, TransitionPreset::Fade))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Context, Render, TestAppContext};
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
    fn pill_placement_sticks_clipped_top_keeps_collapsed_and_prevents_overlap() {
        let cfg = CommandBlocksConfig::default();
        let line_h = 19.0;
        let pill_h = compute_pill_height(line_h);
        assert_eq!(pill_h, 17.0);
        assert!(pill_h <= line_h - 2.0);
        let center_offset = (line_h - pill_h) * 0.5;

        // 1. Uncollapsed block whose header scrolled above viewport sticks steadily to row 0.
        let clipped = make_span(1, 0, 5, true, false, false, false);
        let unclipped_row0 = make_span(1, 0, 5, false, false, false, false);
        let handoff_top = resolve_block_pill_top(
            &unclipped_row0,
            &cfg,
            line_h,
            0.0,
            pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .expect("unclipped row 0 should render");
        assert!((handoff_top - center_offset).abs() < 1e-3);

        for (header_in_overscan_top, scroll_offset_y) in
            [(false, 0.0), (false, 10.0), (true, 0.0), (true, 10.0)]
        {
            let span = make_span(1, 0, 5, true, header_in_overscan_top, false, false);
            let sticky_top = resolve_block_pill_top(
                &span,
                &cfg,
                line_h,
                scroll_offset_y,
                pill_h,
                Some(200.0),
                f32::NEG_INFINITY,
            )
            .expect("clipped_top uncollapsed block should stick to top");
            assert!((sticky_top - center_offset).abs() < 1e-3);
            assert!((sticky_top - handoff_top).abs() < 1e-3);
        }
        // Its left gutter stripe stays flush at y = 0.0 (covering overscan row cleanly).
        let (stripe_top, stripe_h) =
            resolve_gutter_stripe(&clipped, line_h, 8.0, Some(200.0)).unwrap();
        assert_eq!(stripe_top, 0.0);
        assert!((stripe_h - (8.0 + 6.0 * line_h - 2.0)).abs() < 1e-3);

        // 2. Running clipped_top block respects show_running_indicator.
        let mut running_clipped = make_span(2, 0, 5, true, false, true, false);
        running_clipped.state = CommandBlockState::Running;
        assert!(
            (resolve_block_pill_top(
                &running_clipped,
                &cfg,
                line_h,
                0.0,
                pill_h,
                Some(200.0),
                f32::NEG_INFINITY,
            )
            .expect("running clipped block should stick when indicator enabled")
                - center_offset)
                .abs()
                < 1e-3
        );
        let cfg_no_running = CommandBlocksConfig {
            show_running_indicator: false,
            ..cfg
        };
        assert_eq!(
            resolve_block_pill_top(
                &running_clipped,
                &cfg_no_running,
                line_h,
                0.0,
                pill_h,
                Some(200.0),
                f32::NEG_INFINITY,
            ),
            None
        );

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

        // 4. Subsequent block at row 1 below a sticky clipped_top block (end_row = 0) does not overlap.
        let clipped_end0 = make_span(4, 0, 0, true, false, false, false);
        let row1 = make_span(5, 1, 1, false, false, false, false);
        let sticky_top0 = resolve_block_pill_top(
            &clipped_end0,
            &cfg,
            line_h,
            0.0,
            pill_h,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .unwrap();
        let next_top1 = resolve_block_pill_top(
            &row1,
            &cfg,
            line_h,
            0.0,
            pill_h,
            Some(200.0),
            sticky_top0 + pill_h,
        )
        .expect("row 1 should render below sticky row 0 pill on normal line height");
        assert!(next_top1 >= sticky_top0 + pill_h + 1.0);

        // 5. Consecutive 1-line blocks at rows 0 and 1 never overlap vertically.
        let row0 = make_span(6, 0, 0, false, false, false, false);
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

        // 6. Explicit overlap guard drops a colliding pill on tight line heights (e.g. line_h = 14).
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
        let t0_sticky = resolve_block_pill_top(
            &clipped_end0,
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
                t0_sticky + tight_pill_h,
            ),
            None
        );

        // 7. Clipped bottom gutter extends cleanly through grid bottom.
        let clipped_bottom = make_span(7, 8, 9, false, false, true, false);
        let (_, cb_h) = resolve_gutter_stripe(&clipped_bottom, line_h, 0.0, Some(190.0)).unwrap();
        assert!((cb_h - (190.0 - (8.0 * line_h + 2.0))).abs() < 1e-3);
    }

    #[test]
    fn pill_horizontal_layout_clears_minimap_scrollbar_and_adapts_budget() {
        // Standard scrollbar: preserves existing `(padding + 10).max(18)` clearance and budget.
        let (right_std, max_w_std, labels_std, ts_std) =
            resolve_pill_horizontal_budget(640.0, 8.0, 0.0, 22.0, true);
        assert!((right_std - 18.0).abs() < 1e-3);
        assert!((max_w_std - (640.0 - 40.0)).abs() < 1e-3);
        assert!(labels_std);
        assert!(ts_std);

        // Default minimap (72px) with 8px padding: clears rail with a 12px gap (72 + 12 = 84px).
        let (right_mm, max_w_mm, labels_mm, ts_mm) =
            resolve_pill_horizontal_budget(640.0, 8.0, 72.0, 22.0, true);
        assert!((right_mm - 84.0).abs() < 1e-3);
        assert!((max_w_mm - (640.0 - 84.0 - 22.0)).abs() < 1e-3);
        // Effective width is 640 - 72 = 568 (< 620), so action labels collapse to icon buttons.
        assert!(!labels_mm);
        assert!(ts_mm);

        // Wide minimap (112px) with 8px padding and 16px padding cases.
        assert!((resolve_pill_right_px(8.0, 112.0) - 124.0).abs() < 1e-3);
        assert!((resolve_pill_right_px(16.0, 72.0) - 88.0).abs() < 1e-3);

        // Timestamp hides when effective width drops below 460px due to minimap width.
        let (_, _, labels_tight, ts_tight) =
            resolve_pill_horizontal_budget(500.0, 8.0, 72.0, 22.0, true);
        assert!(!labels_tight);
        assert!(!ts_tight);

        // Narrow pane with minimap caps max_pill_w so pill never collides with left gutter.
        let (right_narrow, max_w_narrow, _, _) =
            resolve_pill_horizontal_budget(180.0, 8.0, 72.0, 22.0, true);
        assert!((right_narrow - 84.0).abs() < 1e-3);
        assert!(right_narrow + max_w_narrow <= 180.0 - 12.0 + 1e-3);

        // Non-finite and negative inputs degrade safely without NaN propagation.
        let (right_nan, max_w_nan, _, _) =
            resolve_pill_horizontal_budget(500.0, f32::NAN, -10.0, 22.0, true);
        assert!(right_nan.is_finite() && (right_nan - 18.0).abs() < 1e-3);
        assert!(max_w_nan.is_finite() && max_w_nan > 0.0);
        assert!((resolve_pill_right_px(-4.0, f32::NAN) - 18.0).abs() < 1e-3);
    }

    #[test]
    fn explain_fix_button_visibility_requires_failed_block_and_active_ai_command() {
        let mut reg = CommandRegistry::new();
        let failed = CommandBlockState::Finished { exit_code: Some(1) };
        let ok = CommandBlockState::Finished { exit_code: Some(0) };

        // Hidden by default when `pawsh.ai` is inactive / not registered.
        assert!(!should_show_explain_fix_button(failed, &reg));
        assert!(!should_show_explain_fix_button(ok, &reg));
        assert!(!should_show_explain_fix_button(
            CommandBlockState::Running,
            &reg
        ));

        // Appears ONLY on failed blocks once `pawsh.ai` registers `pawsh.ai.explain_failed_command`.
        reg.register(pawsh_plugin_api::CommandSpec::new(
            CMD_AI_EXPLAIN_FAILED_COMMAND,
            "pawsh.ai",
            "Explain Failed Command",
        ));
        assert!(should_show_explain_fix_button(failed, &reg));
        assert!(should_show_explain_fix_button(
            CommandBlockState::Finished {
                exit_code: Some(127)
            },
            &reg
        ));
        assert!(!should_show_explain_fix_button(ok, &reg));
        assert!(!should_show_explain_fix_button(
            CommandBlockState::Finished { exit_code: None },
            &reg
        ));
        assert!(!should_show_explain_fix_button(
            CommandBlockState::Running,
            &reg
        ));
        assert!(!should_show_explain_fix_button(
            CommandBlockState::Prompting,
            &reg
        ));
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
                    gpui_kit::white(),
                ));
            }
            root
        }
    }

    #[gpui_kit::test]
    fn live_elapsed_duration_ticks_while_running_and_stops_when_finished(cx: &mut TestAppContext) {
        let renders = Rc::new(Cell::new(0));
        let started = pawsh_core::time::unix_epoch_ms().saturating_sub(2_500);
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

    #[test]
    fn scaled_pill_height_and_horizontal_budget_scale_cleanly() {
        assert_eq!(compute_pill_height_scaled(18.0, UiScale::default()), 16.0);
        assert_eq!(compute_pill_height_scaled(30.0, UiScale::default()), 24.0);
        assert_eq!(compute_pill_height_scaled(18.0, UiScale::new(1.5)), 24.0);
        assert_eq!(compute_pill_height_scaled(40.0, UiScale::new(1.5)), 36.0);

        let (_, _, labels_at_100, ts_at_100) =
            resolve_pill_horizontal_budget_scaled(700.0, 8.0, 0.0, 22.0, true, UiScale::default());
        assert!(labels_at_100);
        assert!(ts_at_100);

        // At 150% UI scale inside a 700px pane, text labels collapse cleanly to icons.
        let (_, _, labels_at_150, ts_at_150) =
            resolve_pill_horizontal_budget_scaled(700.0, 8.0, 0.0, 33.0, true, UiScale::new(1.5));
        assert!(!labels_at_150);
        assert!(ts_at_150);
    }

    #[test]
    fn cached_system_tz_returns_stable_pointer_and_block_element_keys_are_distinct() {
        let tz1 = cached_system_tz();
        let tz2 = cached_system_tz();
        assert!(std::ptr::eq(tz1, tz2));

        let k11 = block_element_key(1, 1);
        let k12 = block_element_key(1, 2);
        let k21 = block_element_key(2, 1);
        assert_ne!(k11, k12);
        assert_ne!(k11, k21);
        assert_ne!(k12, k21);
    }

    #[test]
    fn rerun_button_visibility_requires_finished_non_empty_command() {
        assert!(!should_show_rerun_button(
            CommandBlockState::Prompting,
            "cargo test"
        ));
        assert!(!should_show_rerun_button(
            CommandBlockState::Running,
            "cargo test"
        ));
        assert!(!should_show_rerun_button(
            CommandBlockState::Finished { exit_code: Some(0) },
            "   "
        ));
        assert!(should_show_rerun_button(
            CommandBlockState::Finished { exit_code: Some(0) },
            "cargo test"
        ));
        assert!(should_show_rerun_button(
            CommandBlockState::Finished { exit_code: Some(1) },
            "rm -rf /tmp/foo"
        ));
        assert!(should_show_rerun_button(
            CommandBlockState::Finished { exit_code: None },
            "echo ok"
        ));
    }

    #[test]
    fn gutter_and_pill_geometry_sanitize_non_finite_scroll_and_line_height() {
        let span = CommandBlockVisualSpan {
            id: CommandBlockId(7),
            start_row: 2,
            end_row: 3,
            clipped_top: false,
            header_in_overscan_top: false,
            clipped_bottom: false,
            state: CommandBlockState::Finished { exit_code: Some(0) },
            duration_ms: Some(120),
            started_at_unix_ms: 1_700_000_000_000,
            collapsed: false,
            hidden_lines: 0,
            command_preview: Arc::from("echo ok"),
        };
        let cfg = CommandBlocksConfig::default();

        let (top, height) = resolve_gutter_stripe(&span, f32::NAN, f32::INFINITY, Some(200.0))
            .expect("finite stripe geometry");
        assert!(top.is_finite() && height.is_finite() && height >= 4.0);
        assert!((top - 22.0).abs() < 1e-3);

        let pill_top = resolve_block_pill_top(
            &span,
            &cfg,
            f32::INFINITY,
            f32::NAN,
            16.0,
            Some(200.0),
            f32::NEG_INFINITY,
        )
        .expect("finite pill top");
        assert!(pill_top.is_finite() && (pill_top - 20.0).abs() < 1e-3);
    }
}
