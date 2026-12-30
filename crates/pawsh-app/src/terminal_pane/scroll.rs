//! Smooth-scroll physics, scrollback navigation, overlay scrollbar geometry/auto-fade,
//! wheel input routing, and selection drag autoscroll for [`TerminalPaneView`].

use super::TerminalPaneView;
use super::a11y_sync::snapshot_minimap_signature;
use gpui_kit::{Context, Pixels, Point, ScrollDelta, ScrollEvent, TouchPhase, Window};
use pawsh_core::{
    MouseButton as TermMouseButton, MouseEventKind, TerminalInputEvent, TerminalModeFlags,
    f32_to_usize_clamped,
};
use pawsh_motion::schedule_frame_wake;
use pawsh_term::PromptJumpOutcome;
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::MotionPolicy;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Delay before the overlay scrollbar auto-fades when idle at the bottom of scrollback.
const SCROLLBAR_IDLE_FADE_DELAY: Duration = Duration::from_millis(900);

/// Hit-strip width (px) along the right edge of the terminal canvas for scrollbar hover/drag.
const SCROLLBAR_HIT_WIDTH_PX: f32 = 14.0;

/// Computes target `(alpha, width_px)` for the terminal overlay scrollbar respecting [`MotionPolicy`].
///
/// - No history (`history_size == 0 && display_offset == 0`) -> `(0.0, 4.0)` (hidden).
/// - Low-End / Minimal / Off / `reduce_motion` (`!motion.should_animate_control()`) -> static
///   crisp `5px` bar `(1.0, 5.0)` with zero animation frames or idle fade timers.
/// - Balanced / Ultra -> auto-fades to `0.0` after ~900ms idle at bottom, stays visible when
///   `display_offset > 0` or hovered/dragging, and smoothly widens `4px -> 7px` on hover/drag.
#[inline]
#[must_use]
pub fn compute_scrollbar_target(
    history_size: usize,
    display_offset: usize,
    hovered: bool,
    dragging: bool,
    recently_scrolled: bool,
    motion: &MotionPolicy,
    reduce_motion: bool,
) -> (f32, f32) {
    if history_size == 0 && display_offset == 0 {
        return (0.0, 4.0);
    }
    if !motion.should_animate_control() || reduce_motion {
        return (1.0, 5.0);
    }
    let visible = display_offset > 0 || hovered || dragging || recently_scrolled;
    let alpha = if visible { 1.0 } else { 0.0 };
    let width = if hovered || dragging { 7.0 } else { 4.0 };
    (alpha, width)
}

#[inline]
pub(super) fn scroll_line_delta(target: usize, current: usize) -> i32 {
    if target >= current {
        i32::try_from(target - current).unwrap_or(i32::MAX)
    } else {
        let mag = i32::try_from(current - target).unwrap_or(i32::MAX);
        -mag
    }
}

/// Returns `true` when a full-screen primary-buffer TUI (such as Linux `procps-ng top`, which
/// omits `smcup`/`?1049h`) is active: DECCKM application cursor keys enabled (`?1h`) and cursor
/// hidden (`?25l`), without mouse reporting or alternate screen.
#[inline]
#[must_use]
pub(super) fn is_fullscreen_tui_app_cursor_scroll(mode: TerminalModeFlags) -> bool {
    !mode.contains(TerminalModeFlags::ALT_SCREEN)
        && !mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        )
        && mode.contains(TerminalModeFlags::APP_CURSOR)
        && !mode.contains(TerminalModeFlags::SHOW_CURSOR)
}

/// Repeats an encoded mouse/alternate-scroll sequence `steps` times into a single contiguous
/// PTY write payload so bursts stay atomic across local PTY / ConPTY / SSH transports.
#[inline]
fn repeat_encoded_bytes(encoded: Vec<u8>, steps: usize) -> Vec<u8> {
    if steps <= 1 || encoded.is_empty() {
        return encoded;
    }
    let mut out = Vec::with_capacity(encoded.len().saturating_mul(steps));
    for _ in 0..steps {
        out.extend_from_slice(&encoded);
    }
    out
}

impl TerminalPaneView {
    /// Current sub-pixel vertical smooth-scroll offset in logical pixels (`0.0..line_height`).
    #[inline]
    pub fn scroll_offset_y(&self) -> f32 {
        if self.in_alt_screen() || self.snapshot.history_size == 0 {
            return 0.0;
        }
        let frac = (self.scroll_axis.current - self.snapshot.display_offset as f32).clamp(0.0, 1.0);
        if frac <= 0.001 {
            return 0.0;
        }
        if let Some((snap_gen, disp, hist, ref row)) = self.overscan_top_cache
            && snap_gen == self.snapshot.generation
            && disp == self.snapshot.display_offset
            && hist == self.snapshot.history_size
            && row.is_none()
        {
            return 0.0;
        }
        frac * self.current_metrics().line_height
    }

    /// Configures whether a plugin scrollbar/minimap replaces Core's standard overlay scrollbar,
    /// along with any right-edge column-wrap inset in logical pixels.
    pub fn set_custom_scrollbar(&mut self, active: bool, inset_px: f32, cx: &mut Context<Self>) {
        let visual_width_px = if active { inset_px } else { 0.0 };
        self.set_custom_scrollbar_metrics(active, inset_px, visual_width_px, cx);
    }

    /// Configures whether a plugin scrollbar/minimap replaces Core's standard overlay scrollbar,
    /// distinguishing between column-wrap reservation (`inset_px`, zero in translucent overlay
    /// minimap mode) and the rail's visual width (`visual_width_px`, used by in-pane edge
    /// overlays, visual bell, drag borders, and Vi/Hints status bars so they never collide with
    /// the minimap).
    pub fn set_custom_scrollbar_metrics(
        &mut self,
        active: bool,
        inset_px: f32,
        visual_width_px: f32,
        cx: &mut Context<Self>,
    ) {
        let clamped_inset = if inset_px.is_finite() {
            inset_px.max(0.0)
        } else {
            0.0
        };
        let clamped_visual = if active && visual_width_px.is_finite() {
            visual_width_px.max(clamped_inset)
        } else {
            0.0
        };
        if self.custom_scrollbar_active != active
            || (self.custom_scrollbar_inset_px - clamped_inset).abs() > 0.05
            || (self.custom_scrollbar_visual_width_px - clamped_visual).abs() > 0.05
        {
            self.custom_scrollbar_active = active;
            self.custom_scrollbar_inset_px = clamped_inset;
            self.custom_scrollbar_visual_width_px = clamped_visual;
            self.last_minimap_sig = snapshot_minimap_signature(&self.snapshot);
            self.last_overlay_scroll_pos = self.scroll_pos_lines();
            if active {
                self.scrollbar_hovered = false;
                self.scrollbar_dragging = false;
                self.scrollbar_active = false;
                self.scrollbar_idle_task = None;
            } else {
                self.minimap_sync_task = None;
                if let Some(worker) = &self.worker {
                    worker.set_minimap_buckets(0);
                }
            }
            cx.notify();
        }
    }

    /// Effective right-edge visual clearance (in logical pixels) reserved for an active custom
    /// scrollbar/minimap rail, clamped safely against current pane bounds.
    #[inline]
    #[must_use]
    pub(crate) fn minimap_right_inset_px(&self) -> f32 {
        if !self.custom_scrollbar_active {
            return 0.0;
        }
        let raw = self.custom_scrollbar_visual_width_px.max(0.0);
        let pane_w = f32::from(self.bounds_cell.get().size.width);
        if pane_w.is_finite() && pane_w > 24.0 {
            raw.min((pane_w - 24.0).max(0.0))
        } else {
            raw
        }
    }

    /// Returns `true` while smooth wheel/inertia scrolling is actively animating.
    #[inline]
    pub fn is_scroll_animating(&self) -> bool {
        self.scroll_axis.animating
    }

    /// Returns the continuous smooth-scroll position in lines above bottom (`>= 0.0`).
    #[inline]
    pub fn scroll_pos_lines(&self) -> f32 {
        if self.in_alt_screen() || self.snapshot.history_size == 0 {
            0.0
        } else {
            self.scroll_axis.current
        }
    }

    /// Idempotently advances the smooth-scroll axis for the current render frame so parent
    /// pane overlays (e.g. Command Blocks) read the exact same `snapshot` and `scroll_offset_y`
    /// that `TerminalCanvas` will paint on this frame.
    pub fn advance_scroll_for_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.scroll_advanced_this_frame {
            return false;
        }
        self.scroll_advanced_this_frame = true;
        self.step_scroll_axis_inner(window, cx)
    }

    pub(super) fn step_scroll_axis_inner(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.in_alt_screen() {
            if self.scroll_axis.animating || self.scroll_axis.current != 0.0 {
                self.snap_scroll_to_snapshot();
            }
            return false;
        }
        let mut overlay_dirty = false;
        if self.scroll_axis.animating {
            if self.smooth_scrolling_active() {
                let now = cx.background_executor().now();
                let dt = self.scroll_last_step_at.map_or(0.0, |prev| {
                    now.saturating_duration_since(prev).as_secs_f32()
                });
                self.scroll_last_step_at = Some(now);
                let max_history = self.snapshot.history_size as f32;
                let (pos_eps, vel_eps) = self.scroll_line_epsilons();
                let still_moving =
                    self.scroll_axis
                        .step(dt, &self.motion, 0.0, max_history, pos_eps, vel_eps);
                overlay_dirty |= self.sync_engine_to_scroll_floor_inner();
                if still_moving {
                    schedule_frame_wake(&mut self.scroll_wake_task, &self.motion, now, window, cx);
                } else {
                    self.scroll_wake_task = None;
                    self.scroll_last_step_at = None;
                }
            } else {
                let max_history = self.snapshot.history_size as f32;
                self.scroll_axis
                    .snap(self.scroll_axis.target.round().clamp(0.0, max_history));
                self.scroll_wake_task = None;
                self.scroll_last_step_at = None;
                overlay_dirty |= self.sync_engine_to_scroll_floor_inner();
            }
        }
        overlay_dirty
    }

    /// Scrolls the viewport so monotonic `abs_line` is visible (centering it when off-screen).
    pub fn scroll_to_abs_line(&mut self, abs_line: u64, cx: &mut Context<Self>) {
        if self.in_alt_screen() {
            return;
        }
        if let Some(worker) = &self.worker {
            let scrolled = worker.scroll_to_abs_line(abs_line);
            if scrolled {
                self.snapshot = worker.latest_snapshot();
                self.snap_scroll_to_snapshot();
                self.wake_scrollbar(cx);
                self.sync_workbench_overlays_if_changed(cx);
                cx.notify();
            }
        }
    }

    /// Jumps the terminal viewport up to the previous retained OSC 133 prompt mark.
    pub fn jump_to_prev_prompt(&mut self, cx: &mut Context<Self>) -> PromptJumpOutcome {
        let Some(worker) = &self.worker else {
            return PromptJumpOutcome::NoMarks;
        };
        let outcome = worker.jump_to_prev_prompt();
        if matches!(outcome, PromptJumpOutcome::Jumped { .. }) {
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
            cx.notify();
        }
        outcome
    }

    /// Jumps the terminal viewport down to the next retained OSC 133 prompt mark (or live bottom).
    pub fn jump_to_next_prompt(&mut self, cx: &mut Context<Self>) -> PromptJumpOutcome {
        let Some(worker) = &self.worker else {
            return PromptJumpOutcome::NoMarks;
        };
        let outcome = worker.jump_to_next_prompt();
        if matches!(
            outcome,
            PromptJumpOutcome::Jumped { .. } | PromptJumpOutcome::JumpedToBottom
        ) {
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
            cx.notify();
        }
        outcome
    }

    /// Jumps directly to scrollback `display_offset` (`0` = live bottom; used by minimap scrubbing).
    pub fn set_scroll_offset(&mut self, display_offset: usize, cx: &mut Context<Self>) {
        if self.in_alt_screen() {
            return;
        }
        if let Some(worker) = &self.worker {
            let scrolled = worker.set_scroll_offset(display_offset);
            let had_smooth = self.scroll_axis.animating
                || (self.scroll_axis.current - self.snapshot.display_offset as f32).abs() > 0.01;
            if scrolled || had_smooth {
                self.snapshot = worker.latest_snapshot();
                self.snap_scroll_to_snapshot();
                self.wake_scrollbar(cx);
                self.sync_workbench_overlays_if_changed(cx);
                cx.notify();
            }
        }
    }

    #[inline]
    pub(super) fn smooth_scrolling_active(&self) -> bool {
        !self.in_alt_screen() && !self.reduce_motion && self.motion.allows_smooth_scrolling()
    }

    #[inline]
    pub(super) fn scroll_line_epsilons(&self) -> (f32, f32) {
        let lh = self.current_metrics().line_height.max(12.0);
        (
            (0.25 / lh).clamp(0.005, 0.025),
            (2.0 / lh).clamp(0.05, 0.25),
        )
    }

    pub(super) fn snap_scroll_to_snapshot(&mut self) {
        let offset = if self.in_alt_screen() {
            0
        } else {
            self.snapshot.display_offset
        };
        self.scroll_axis.snap(offset as f32);
        self.last_synced_display_offset = offset;
        self.scroll_last_step_at = None;
        self.scroll_wake_task = None;
        self.overscan_top_cache = None;
        self.last_overlay_scroll_y = 0.0;
        self.last_overlay_scroll_pos = offset as f32;
    }

    pub(super) fn reconcile_external_snapshot_scroll(&mut self) {
        if self.in_alt_screen() || self.snapshot.history_size == 0 {
            self.snap_scroll_to_snapshot();
            return;
        }
        let max_history = self.snapshot.history_size as f32;
        if self.snapshot.display_offset == self.last_synced_display_offset {
            let (pos_eps, vel_eps) = self.scroll_line_epsilons();
            self.scroll_axis
                .clamp_range(0.0, max_history, pos_eps, vel_eps);
        } else {
            let ext_delta = if self.snapshot.display_offset >= self.last_synced_display_offset {
                (self.snapshot.display_offset - self.last_synced_display_offset) as f32
            } else {
                -((self.last_synced_display_offset - self.snapshot.display_offset) as f32)
            };
            self.scroll_axis.shift(ext_delta, 0.0, max_history);
            self.last_synced_display_offset = self.snapshot.display_offset;
            self.overscan_top_cache = None;
        }
    }

    /// Synchronizes the terminal engine's integer `display_offset` to `scroll_axis.current.floor()`.
    ///
    /// Returns `true` when visible OSC 133 command blocks or focused IntelliSense cursor state
    /// changed so callers inside `render` can defer `on_overlay_sync` safely.
    pub(super) fn sync_engine_to_scroll_floor_inner(&mut self) -> bool {
        let Some(worker) = self.worker.clone() else {
            return false;
        };
        let max_history = self.snapshot.history_size;
        let base = f32_to_usize_clamped(self.scroll_axis.current.floor(), 0, max_history);
        let current_offset = self.snapshot.display_offset;
        if base == current_offset {
            return false;
        }
        let delta = scroll_line_delta(base, current_offset);
        let (overscan_gen, overscan) = worker.with_engine(|engine| {
            engine.scroll_lines(delta);
            (engine.generation(), engine.overscan_top_row())
        });
        self.snapshot = worker.latest_snapshot();
        self.last_synced_display_offset = self.snapshot.display_offset;
        self.overscan_top_cache = if self.snapshot.generation == overscan_gen {
            Some((
                self.snapshot.generation,
                self.snapshot.display_offset,
                self.snapshot.history_size,
                overscan,
            ))
        } else {
            None
        };
        if self.snapshot.display_offset != base {
            self.scroll_axis.snap(self.snapshot.display_offset as f32);
        }
        if self.is_vi_mode() {
            self.refresh_vi_state_from_worker();
        }

        self.evaluate_overlay_sync_dirty()
    }

    pub(super) fn sync_engine_to_scroll_floor(&mut self, cx: &mut Context<Self>) {
        if self.sync_engine_to_scroll_floor_inner()
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
    }

    pub(super) fn ensure_overscan_top_row(&mut self) -> Option<Arc<pawsh_core::TerminalRow>> {
        if self.in_alt_screen() || self.snapshot.display_offset >= self.snapshot.history_size {
            return None;
        }
        let key = (
            self.snapshot.generation,
            self.snapshot.display_offset,
            self.snapshot.history_size,
        );
        if let Some((snap_gen, disp, hist, ref row)) = self.overscan_top_cache
            && (snap_gen, disp, hist) == key
        {
            return row.clone();
        }
        let fetched = self
            .worker
            .as_ref()
            .and_then(SessionWorkerHandle::overscan_top_row);
        self.overscan_top_cache = Some((key.0, key.1, key.2, fetched.clone()));
        fetched
    }

    pub fn clear_scrollback(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.with_engine(pawsh_term::TerminalEngine::clear_scrollback);
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    pub fn scroll_page_up(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_none() || self.in_alt_screen() {
            return;
        }
        if self.smooth_scrolling_active() {
            let page = f32::from(self.snapshot.size.rows.max(1));
            let max_history = self.snapshot.history_size as f32;
            let (pos_eps, vel_eps) = self.scroll_line_epsilons();
            if !self.scroll_axis.animating {
                self.scroll_last_step_at = Some(cx.background_executor().now());
            }
            if self
                .scroll_axis
                .add_wheel_delta(page, 0.0, max_history, pos_eps, vel_eps)
            {
                self.wake_scrollbar(cx);
                cx.notify();
            }
            return;
        }
        if let Some(worker) = &self.worker {
            worker.with_engine(pawsh_term::TerminalEngine::scroll_page_up);
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    pub fn scroll_page_down(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_none() || self.in_alt_screen() {
            return;
        }
        if self.smooth_scrolling_active() {
            let page = f32::from(self.snapshot.size.rows.max(1));
            let max_history = self.snapshot.history_size as f32;
            let (pos_eps, vel_eps) = self.scroll_line_epsilons();
            if !self.scroll_axis.animating {
                self.scroll_last_step_at = Some(cx.background_executor().now());
            }
            if self
                .scroll_axis
                .add_wheel_delta(-page, 0.0, max_history, pos_eps, vel_eps)
            {
                self.wake_scrollbar(cx);
                cx.notify();
            }
            return;
        }
        if let Some(worker) = &self.worker {
            worker.with_engine(pawsh_term::TerminalEngine::scroll_page_down);
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_none() {
            return;
        }
        if self.smooth_scrolling_active() && self.scroll_axis.current > 0.0 {
            let page = f32::from(self.snapshot.size.rows.max(1));
            let max_history = self.snapshot.history_size as f32;
            let (pos_eps, vel_eps) = self.scroll_line_epsilons();
            if self.scroll_axis.current > page * 2.0 {
                self.scroll_axis.current = (page * 1.5).min(max_history);
                self.scroll_axis.velocity = 0.0;
                self.sync_engine_to_scroll_floor(cx);
            }
            if !self.scroll_axis.animating {
                self.scroll_last_step_at = Some(cx.background_executor().now());
            }
            self.scroll_axis
                .set_target(0.0, 0.0, max_history, pos_eps, vel_eps);
            self.wake_scrollbar(cx);
            cx.notify();
            return;
        }
        if let Some(worker) = &self.worker {
            worker.with_engine(pawsh_term::TerminalEngine::scroll_to_bottom);
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    #[inline]
    pub(super) fn scrollbar_right_inset(&self) -> f32 {
        self.active_env_style
            .as_ref()
            .filter(|s| s.border_color.is_some() && s.border_width_px > 0.1)
            .map_or(0.0, |s| s.border_width_px.clamp(1.0, 4.0) + 1.0)
    }

    pub(super) fn is_in_scrollbar_zone(&self, window_pos: Point<Pixels>) -> bool {
        if self.custom_scrollbar_active {
            return false;
        }
        if self.snapshot.history_size == 0 && self.snapshot.display_offset == 0 {
            return false;
        }
        let bounds = self.bounds_cell.get();
        let bounds_w: f32 = bounds.size.width.into();
        let bounds_h: f32 = bounds.size.height.into();
        if bounds_w < 24.0 || bounds_h < 24.0 {
            return false;
        }
        let origin_x: f32 = bounds.origin.x.into();
        let origin_y: f32 = bounds.origin.y.into();
        let right_edge = origin_x + bounds_w - self.scrollbar_right_inset();
        let x: f32 = window_pos.x.into();
        let y: f32 = window_pos.y.into();
        x >= right_edge - SCROLLBAR_HIT_WIDTH_PX
            && x <= right_edge + 2.0
            && y >= origin_y
            && y <= origin_y + bounds_h
    }

    pub(super) fn sync_scrollbar_targets(&mut self, cx: &Context<Self>) {
        let effective_display_offset = self
            .snapshot
            .display_offset
            .max(usize::from(self.scroll_axis.current > 0.001));
        let (alpha, width) = compute_scrollbar_target(
            self.snapshot.history_size,
            effective_display_offset,
            self.scrollbar_hovered,
            self.scrollbar_dragging,
            self.scrollbar_active,
            &self.motion,
            self.reduce_motion,
        );
        let now = cx.background_executor().now();
        self.scrollbar_opacity.set_target(alpha, &self.motion, now);
        self.scrollbar_width.set_target(width, &self.motion, now);
    }

    pub(super) fn wake_scrollbar(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.history_size == 0 && self.snapshot.display_offset == 0 {
            self.scrollbar_active = false;
            self.scrollbar_idle_task = None;
            return;
        }
        if !self.motion.should_animate_control() || self.reduce_motion {
            self.scrollbar_idle_task = None;
            self.scrollbar_active = false;
            return;
        }
        self.scrollbar_active = true;
        self.sync_scrollbar_targets(cx);
        self.scrollbar_idle_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SCROLLBAR_IDLE_FADE_DELAY)
                .await;
            let _ = this.update(cx, |pane, cx| {
                pane.scrollbar_active = false;
                pane.scrollbar_idle_task = None;
                pane.sync_scrollbar_targets(cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn scroll_to_scrollbar_y(&mut self, window_y: Pixels, cx: &mut Context<Self>) {
        if self.in_alt_screen() {
            return;
        }
        let max_offset = self.snapshot.history_size;
        if max_offset == 0 {
            return;
        }
        let bounds = self.bounds_cell.get();
        let bounds_h: f32 = bounds.size.height.into();
        let track_pad = 6.0;
        let track_h = (bounds_h - track_pad * 2.0).max(24.0);
        let rel_y = f32::from(window_y) - f32::from(bounds.origin.y) - track_pad;
        let frac = (rel_y / track_h).clamp(0.0, 1.0);
        if self.smooth_scrolling_active() {
            let target_pos = (1.0 - frac) * max_offset as f32;
            self.scroll_axis.snap(target_pos);
            self.scroll_wake_task = None;
            self.scroll_last_step_at = None;
            self.sync_engine_to_scroll_floor(cx);
            cx.notify();
            return;
        }
        let target_offset =
            f32_to_usize_clamped(((1.0 - frac) * max_offset as f32).round(), 0, max_offset);
        let current_offset = self.snapshot.display_offset;
        let delta = scroll_line_delta(target_offset, current_offset);
        if delta == 0 {
            return;
        }
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.scroll_lines(delta));
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            if self.is_vi_mode() {
                self.refresh_vi_state_from_worker();
            }
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    pub(super) fn set_drag_autoscroll(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.drag_autoscroll_dir == dir {
            return;
        }
        self.drag_autoscroll_dir = dir;
        if dir == 0 {
            self.drag_autoscroll_task = None;
            return;
        }
        self.drag_autoscroll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let keep_going = this
                    .update(cx, |pane, cx| {
                        let d = pane.drag_autoscroll_dir;
                        if !pane.dragging_selection || d == 0 {
                            pane.drag_autoscroll_dir = 0;
                            pane.drag_autoscroll_task = None;
                            return false;
                        }
                        let Some(worker) = pane.worker.clone() else {
                            return false;
                        };
                        let col = pane.last_drag_cell.map_or(0, |c| c.0);
                        let row = if d > 0 {
                            0
                        } else {
                            pane.snapshot.size.rows.saturating_sub(1)
                        };
                        worker.with_engine(|engine| {
                            engine.scroll_lines(d * 2);
                            engine.update_selection_at(col as usize, row as usize);
                        });
                        pane.snapshot = worker.latest_snapshot();
                        pane.snap_scroll_to_snapshot();
                        pane.sync_workbench_overlays_if_changed(cx);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub(super) fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
        if self.suppress_scroll {
            return;
        }
        if self.pending_paste.is_some() || self.hint_session.is_some() {
            cx.stop_propagation();
            return;
        }

        let Some(worker) = self.worker.clone() else {
            return;
        };
        cx.stop_propagation();

        let mode = worker.mode_flags();
        let metrics = self.current_metrics();
        let in_vi = self.is_vi_mode();
        let in_alt_screen = mode.contains(TerminalModeFlags::ALT_SCREEN);
        let mouse_reporting = mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        );

        if in_vi && in_alt_screen {
            return;
        }

        // 1. Application mouse-tracking mode (`?9h`/`?1000h`/`?1002h`/`?1003h`, e.g. `htop`,
        //    `vim`, `tmux`): send bounded wheel notches as a single atomic PTY write.
        //    Never fall through to primary scrollback while in alternate screen.
        if !in_vi && mouse_reporting && (in_alt_screen || !event.modifiers.shift) {
            if in_alt_screen && (self.scroll_axis.animating || self.scroll_axis.current > 0.0) {
                self.scroll_axis.snap(0.0);
                self.scroll_last_step_at = None;
                self.scroll_wake_task = None;
            }
            let delta_notches = self.scroll_acc.consume_mouse_wheel_notches(
                event.delta,
                event.touch_phase,
                metrics.line_height,
                Instant::now(),
            );
            if delta_notches == 0 {
                return;
            }
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let pixel = self.local_pixel_for_window_pos(event.position);
            let button = if delta_notches > 0 {
                TermMouseButton::WheelUp
            } else {
                TermMouseButton::WheelDown
            };
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(button),
                col,
                row,
                modifiers: super::gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            let encoded = worker.encode_input(&input);
            if !encoded.is_empty() {
                let steps = usize::try_from(delta_notches.unsigned_abs()).unwrap_or(1);
                worker.write_bytes(repeat_encoded_bytes(encoded, steps));
            }
            return;
        }

        // 2. Alternate screen without mouse reporting (`less`, `man`, `vim`, `?1049h`/`?1047h`/`?47h`)
        //    OR full-screen primary-buffer TUIs with DECCKM + hidden cursor (`procps-ng top`):
        //    translate wheel scroll into Up/Down cursor keys (respecting DECSET 1007) and never
        //    expose primary scrollback history.
        let fullscreen_tui_app_cursor = is_fullscreen_tui_app_cursor_scroll(mode)
            && self.snapshot.display_offset == 0
            && !event.modifiers.shift;
        if !in_vi && (in_alt_screen || fullscreen_tui_app_cursor) {
            if self.scroll_axis.animating || self.scroll_axis.current > 0.0 {
                self.scroll_axis.snap(0.0);
                self.scroll_last_step_at = None;
                self.scroll_wake_task = None;
            }
            let delta_lines = self.scroll_acc.consume_alt_scroll_lines(
                event.delta,
                event.touch_phase,
                metrics.line_height,
                Instant::now(),
            );
            if delta_lines == 0 {
                return;
            }
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let pixel = self.local_pixel_for_window_pos(event.position);
            let button = if delta_lines > 0 {
                TermMouseButton::WheelUp
            } else {
                TermMouseButton::WheelDown
            };
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(button),
                col,
                row,
                modifiers: super::gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            let encoded = worker.encode_input(&input);
            if !encoded.is_empty() {
                let steps = usize::try_from(delta_lines.unsigned_abs()).unwrap_or(1);
                worker.write_bytes(repeat_encoded_bytes(encoded, steps));
            }
            return;
        }

        if !self.smooth_scrolling_active() {
            let delta_lines = self.scroll_acc.consume(
                event.delta,
                event.touch_phase,
                metrics.line_height,
                Instant::now(),
            );
            if delta_lines == 0 {
                return;
            }
            worker.with_engine(|engine| engine.scroll_lines(delta_lines));
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            if in_vi {
                self.refresh_vi_state_from_worker();
            }
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
            return;
        }

        let max_history = self.snapshot.history_size as f32;
        if max_history <= 0.0 {
            return;
        }
        let (pos_eps, vel_eps) = self.scroll_line_epsilons();
        let now = cx.background_executor().now();

        match event.delta {
            ScrollDelta::Lines(_) => {
                let delta_lines = self.scroll_acc.consume(
                    event.delta,
                    event.touch_phase,
                    metrics.line_height,
                    Instant::now(),
                );
                if delta_lines == 0 {
                    return;
                }
                if !self.scroll_axis.animating {
                    self.scroll_last_step_at = Some(now);
                }
                let active = self.scroll_axis.add_wheel_delta(
                    delta_lines as f32,
                    0.0,
                    max_history,
                    pos_eps,
                    vel_eps,
                );
                if active {
                    self.wake_scrollbar(cx);
                    cx.notify();
                }
            }
            ScrollDelta::Pixels(p) => {
                let py = f32::from(p.y);
                if py.abs() <= f32::EPSILON && !matches!(event.touch_phase, TouchPhase::Ended) {
                    return;
                }
                let lh = metrics.line_height.max(12.0);
                let delta_lines = py / lh;
                let next = (self.scroll_axis.current + delta_lines).clamp(0.0, max_history);
                self.scroll_axis.snap(next);
                if matches!(event.touch_phase, TouchPhase::Ended) {
                    self.scroll_axis
                        .set_target(next.round(), 0.0, max_history, pos_eps, vel_eps);
                    if self.scroll_axis.animating {
                        self.scroll_last_step_at = Some(now);
                    }
                } else {
                    self.scroll_wake_task = None;
                    self.scroll_last_step_at = None;
                }
                let mut notify_overlay = self.sync_engine_to_scroll_floor_inner();
                let next_scroll_y = self.scroll_offset_y();
                if self.is_visible
                    && self.on_overlay_sync.is_some()
                    && ((self.command_blocks_overlay_active && self.last_blocks_fp != 0)
                        || self.custom_scrollbar_active)
                    && (next_scroll_y - self.last_overlay_scroll_y).abs() > 0.05
                {
                    self.last_overlay_scroll_y = next_scroll_y;
                    notify_overlay = true;
                }
                if notify_overlay && let Some(cb) = &self.on_overlay_sync {
                    cb(cx);
                }
                self.wake_scrollbar(cx);
                cx.notify();
            }
        }
    }
}
