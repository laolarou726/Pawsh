use gpui_kit::{App, Bounds, Pixels, PlatformDisplay, Window, point, px, size};
use pawsh_config::{QuakeEdge, QuakeMonitor, QuakeSettings, WindowBoundsState};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

/// Minimum logical visor width/height so titlebar and terminal viewport stay usable even at
/// small `height_percent` settings (e.g. 15–30% on compact laptop screens).
pub(super) const QUAKE_MIN_LOGICAL_WIDTH: f32 = 320.0;
pub(super) const QUAKE_MIN_LOGICAL_HEIGHT: f32 = 180.0;

/// Grace window immediately after summoning a Quake visor during which transient OS focus
/// flickers (`WM_ACTIVATE`, Space transitions, `makeKeyAndOrderFront:`) will not trigger
/// `hide_on_blur`.
pub const QUAKE_SHOW_BLUR_GRACE: Duration = Duration::from_millis(400);

/// Coalescing window preventing double-toggles when OS global hotkey and in-window keybinding
/// events race within the same keypress.
pub const QUAKE_TOGGLE_DEBOUNCE: Duration = Duration::from_millis(80);

/// Sentinel value indicating no original macOS `NSWindow.collectionBehavior` has been recorded yet.
pub const MACOS_COLLECTION_BEHAVIOR_UNSET: usize = usize::MAX;

/// Reason why a Quake drop-down visor is being evaluated for automatic blur-hide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuakeBlurReason {
    /// GPUI's window activation observer reported `!window.is_window_active()`.
    WindowDeactivated,
    /// Native OS reported application deactivation (`NSApplicationDidResignActiveNotification` /
    /// `NSWorkspaceDidActivateApplicationNotification` for another process).
    AppDeactivated,
    /// Native OS reported a macOS Space transition (`NSWorkspaceActiveSpaceDidChangeNotification`).
    SpaceChanged,
    /// Deferred re-check triggered right after [`QUAKE_SHOW_BLUR_GRACE`] elapsed.
    PostGraceRecheck,
}

/// Per-window Quake / drop-down visor state.
#[derive(Clone, Debug)]
pub struct QuakeWindowController {
    pub visor_active: bool,
    pub visible: bool,
    /// Temporary per-window toggle that pauses `hide_on_blur` without mutating `config.toml`.
    pub keep_open_pinned: bool,
    /// Layout snapshot saved when entering Zen mode via `core.quake_toggle_zen`.
    pub saved_pre_zen_layout: Option<pawsh_config::QuakeLayoutSettings>,
    pub saved_normal_bounds: Option<WindowBoundsState>,
    pub last_shown_at: Option<Instant>,
    pub last_toggle_at: Option<Instant>,
    pub saved_macos_collection_behavior: Arc<AtomicUsize>,
}

impl Default for QuakeWindowController {
    fn default() -> Self {
        Self::new(false)
    }
}

impl QuakeWindowController {
    pub fn new(enabled: bool) -> Self {
        Self {
            visor_active: enabled,
            visible: true,
            keep_open_pinned: false,
            saved_pre_zen_layout: None,
            saved_normal_bounds: None,
            last_shown_at: None,
            last_toggle_at: None,
            saved_macos_collection_behavior: Arc::new(AtomicUsize::new(
                MACOS_COLLECTION_BEHAVIOR_UNSET,
            )),
        }
    }

    /// Records that the Quake visor was just summoned/focused at `now`.
    pub fn mark_shown(&mut self, now: Instant) {
        self.visible = true;
        self.last_shown_at = Some(now);
    }

    /// Returns the remaining duration inside [`QUAKE_SHOW_BLUR_GRACE`] after the last summon,
    /// or `None` once the grace window has elapsed (or when never summoned).
    #[must_use]
    pub fn remaining_show_grace(&self, now: Instant) -> Option<Duration> {
        let shown = self.last_shown_at?;
        let elapsed = now.saturating_duration_since(shown);
        QUAKE_SHOW_BLUR_GRACE
            .checked_sub(elapsed)
            .filter(|rem| !rem.is_zero())
    }

    /// Returns `true` when `now` falls inside [`QUAKE_SHOW_BLUR_GRACE`] after the last summon.
    #[must_use]
    pub fn is_within_show_grace(&self, now: Instant) -> bool {
        self.remaining_show_grace(now).is_some()
    }

    /// Returns `true` when a duplicate toggle arrived within [`QUAKE_TOGGLE_DEBOUNCE`], otherwise
    /// stamps `last_toggle_at` and returns `false`.
    pub fn should_debounce_toggle(&mut self, now: Instant) -> bool {
        if let Some(prev) = self.last_toggle_at
            && now.saturating_duration_since(prev) < QUAKE_TOGGLE_DEBOUNCE
        {
            return true;
        }
        self.last_toggle_at = Some(now);
        false
    }
}

/// Computes the exact GPUI logical window rectangle for a Quake visor docked to `config.edge`
/// covering `config.height_percent` of `display_bounds` along the drop-down axis and
/// `config.width_percent` centered along the cross-axis, inset by `config.edge_margin_px`.
#[must_use]
pub fn compute_quake_bounds(
    display_bounds: Bounds<Pixels>,
    config: &QuakeSettings,
) -> Bounds<Pixels> {
    let clamped = config.clamped();
    let frac = f32::from(clamped.height_percent) / 100.0;
    let cross_frac = f32::from(clamped.width_percent) / 100.0;
    let raw_dx = f32::from(display_bounds.origin.x);
    let raw_dy = f32::from(display_bounds.origin.y);
    let raw_dw = f32::from(display_bounds.size.width).max(QUAKE_MIN_LOGICAL_WIDTH);
    let raw_dh = f32::from(display_bounds.size.height).max(QUAKE_MIN_LOGICAL_HEIGHT);
    let margin = f32::from(clamped.edge_margin_px);
    let mx = margin.min(((raw_dw - QUAKE_MIN_LOGICAL_WIDTH) * 0.5).max(0.0));
    let my = margin.min(((raw_dh - QUAKE_MIN_LOGICAL_HEIGHT) * 0.5).max(0.0));
    let dx = raw_dx + mx;
    let dy = raw_dy + my;
    let dw = (raw_dw - mx * 2.0).max(QUAKE_MIN_LOGICAL_WIDTH.min(raw_dw));
    let dh = (raw_dh - my * 2.0).max(QUAKE_MIN_LOGICAL_HEIGHT.min(raw_dh));

    match clamped.edge {
        QuakeEdge::Top => {
            let w = (dw * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let x = dx + ((dw - w) * 0.5).round();
            Bounds::new(point(px(x), px(dy)), size(px(w), px(h)))
        }
        QuakeEdge::Bottom => {
            let w = (dw * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let x = dx + ((dw - w) * 0.5).round();
            Bounds::new(point(px(x), px(dy + dh - h)), size(px(w), px(h)))
        }
        QuakeEdge::Left => {
            let w = (dw * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let y = dy + ((dh - h) * 0.5).round();
            Bounds::new(point(px(dx), px(y)), size(px(w), px(h)))
        }
        QuakeEdge::Right => {
            let w = (dw * frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_WIDTH.min(dw), dw);
            let h = (dh * cross_frac)
                .round()
                .clamp(QUAKE_MIN_LOGICAL_HEIGHT.min(dh), dh);
            let y = dy + ((dh - h) * 0.5).round();
            Bounds::new(point(px(dx + dw - w), px(y)), size(px(w), px(h)))
        }
    }
}

/// Computes exact physical `(x, y, width, height)` in top-left screen coordinates directly from
/// an OS monitor work-area rectangle (`left, top, right, bottom`), avoiding mixed-DPI rounding
/// errors on multi-monitor Windows and X11 setups.
#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos")), test))]
#[allow(
    dead_code,
    reason = "pure physical-pixel Quake rect helper is compiled on all targets for unit tests"
)]
#[must_use]
pub fn compute_physical_quake_rect(
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    config: &QuakeSettings,
    scale_factor: f32,
) -> (i32, i32, i32, i32) {
    let clamped = config.clamped();
    let frac = f64::from(clamped.height_percent) / 100.0;
    let cross_frac = f64::from(clamped.width_percent) / 100.0;
    let scale = if scale_factor.is_finite() && scale_factor > 0.25 {
        f64::from(scale_factor)
    } else {
        1.0
    };
    let work_w = i64::from(work_right) - i64::from(work_left);
    let work_h = i64::from(work_bottom) - i64::from(work_top);
    let min_w = f64_to_i32((f64::from(QUAKE_MIN_LOGICAL_WIDTH) * scale).round());
    let min_h = f64_to_i32((f64::from(QUAKE_MIN_LOGICAL_HEIGHT) * scale).round());

    let raw_dw = i32::try_from(work_w.max(1)).unwrap_or(i32::MAX);
    let raw_dh = i32::try_from(work_h.max(1)).unwrap_or(i32::MAX);
    let margin_px = f64_to_i32((f64::from(clamped.edge_margin_px) * scale).round()).max(0);
    let mx = margin_px.min(raw_dw.saturating_sub(min_w).max(0) / 2);
    let my = margin_px.min(raw_dh.saturating_sub(min_h).max(0) / 2);
    let left = work_left.saturating_add(mx);
    let top = work_top.saturating_add(my);
    let right = work_right.saturating_sub(mx);
    let bottom = work_bottom.saturating_sub(my);
    let dw = raw_dw.saturating_sub(mx.saturating_mul(2)).max(1);
    let dh = raw_dh.saturating_sub(my.saturating_mul(2)).max(1);

    match clamped.edge {
        QuakeEdge::Top => {
            let w = f64_to_i32((f64::from(dw) * cross_frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * frac).round()).clamp(min_h.min(dh), dh);
            let x = left.saturating_add(dw.saturating_sub(w) / 2);
            (x, top, w, h)
        }
        QuakeEdge::Bottom => {
            let w = f64_to_i32((f64::from(dw) * cross_frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * frac).round()).clamp(min_h.min(dh), dh);
            let x = left.saturating_add(dw.saturating_sub(w) / 2);
            (x, bottom.saturating_sub(h), w, h)
        }
        QuakeEdge::Left => {
            let w = f64_to_i32((f64::from(dw) * frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * cross_frac).round()).clamp(min_h.min(dh), dh);
            let y = top.saturating_add(dh.saturating_sub(h) / 2);
            (left, y, w, h)
        }
        QuakeEdge::Right => {
            let w = f64_to_i32((f64::from(dw) * frac).round()).clamp(min_w.min(dw), dw);
            let h = f64_to_i32((f64::from(dh) * cross_frac).round()).clamp(min_h.min(dh), dh);
            let y = top.saturating_add(dh.saturating_sub(h) / 2);
            (right.saturating_sub(w), y, w, h)
        }
    }
}

/// Computes exact AppKit bottom-left-origin `(x, y, width, height)` for a Quake visor inside a
/// macOS `NSScreen.visibleFrame`.
///
/// Remember: AppKit's vertical axis increases upward, so `QuakeEdge::Top` anchors at
/// `vf_y + vf_h - h` while `QuakeEdge::Bottom` anchors at `vf_y`.
#[cfg(any(target_os = "macos", test))]
#[allow(
    dead_code,
    reason = "pure AppKit bottom-left coordinate helper is compiled on all targets for unit tests"
)]
#[must_use]
pub fn compute_macos_quake_nsrect(
    vf_x: f64,
    vf_y: f64,
    vf_w: f64,
    vf_h: f64,
    config: &QuakeSettings,
) -> (f64, f64, f64, f64) {
    let clamped = config.clamped();
    let frac = f64::from(clamped.height_percent) / 100.0;
    let cross_frac = f64::from(clamped.width_percent) / 100.0;
    let raw_dw = vf_w.max(f64::from(QUAKE_MIN_LOGICAL_WIDTH));
    let raw_dh = vf_h.max(f64::from(QUAKE_MIN_LOGICAL_HEIGHT));
    let margin = f64::from(clamped.edge_margin_px);
    let mx = margin.min(((raw_dw - f64::from(QUAKE_MIN_LOGICAL_WIDTH)) * 0.5).max(0.0));
    let my = margin.min(((raw_dh - f64::from(QUAKE_MIN_LOGICAL_HEIGHT)) * 0.5).max(0.0));
    let x0 = vf_x + mx;
    let y0 = vf_y + my;
    let dw = (raw_dw - mx * 2.0).max(f64::from(QUAKE_MIN_LOGICAL_WIDTH).min(raw_dw));
    let dh = (raw_dh - my * 2.0).max(f64::from(QUAKE_MIN_LOGICAL_HEIGHT).min(raw_dh));
    let min_w = f64::from(QUAKE_MIN_LOGICAL_WIDTH).min(dw);
    let min_h = f64::from(QUAKE_MIN_LOGICAL_HEIGHT).min(dh);

    match clamped.edge {
        QuakeEdge::Top => {
            let w = (dw * cross_frac).round().clamp(min_w, dw);
            let h = (dh * frac).round().clamp(min_h, dh);
            let x = x0 + ((dw - w) * 0.5).round();
            (x, y0 + dh - h, w, h)
        }
        QuakeEdge::Bottom => {
            let w = (dw * cross_frac).round().clamp(min_w, dw);
            let h = (dh * frac).round().clamp(min_h, dh);
            let x = x0 + ((dw - w) * 0.5).round();
            (x, y0, w, h)
        }
        QuakeEdge::Left => {
            let w = (dw * frac).round().clamp(min_w, dw);
            let h = (dh * cross_frac).round().clamp(min_h, dh);
            let y = y0 + ((dh - h) * 0.5).round();
            (x0, y, w, h)
        }
        QuakeEdge::Right => {
            let w = (dw * frac).round().clamp(min_w, dw);
            let h = (dh * cross_frac).round().clamp(min_h, dh);
            let y = y0 + ((dh - h) * 0.5).round();
            (x0 + dw - w, y, w, h)
        }
    }
}

#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos")), test))]
#[inline]
pub(super) fn f64_to_i32(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = v.clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "finite f64 value is clamped strictly within [i32::MIN, i32::MAX]"
    )]
    {
        clamped as i32
    }
}

/// Selects the GPUI display matching `monitor` for fallback/Wayland/test work-area calculation.
pub fn resolve_quake_display(
    window: &Window,
    monitor: &QuakeMonitor,
    cx: &App,
) -> Option<Rc<dyn PlatformDisplay>> {
    match monitor.sanitized() {
        QuakeMonitor::Primary => cx.primary_display().or_else(|| window.display(cx)),
        QuakeMonitor::Index(idx) => cx
            .displays()
            .into_iter()
            .nth(idx)
            .or_else(|| cx.primary_display())
            .or_else(|| window.display(cx)),
        QuakeMonitor::Active | QuakeMonitor::Named(_) => {
            window.display(cx).or_else(|| cx.primary_display())
        }
    }
}
