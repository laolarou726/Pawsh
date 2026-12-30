//! Cross-window tab drag-and-drop hit-testing, drop-slot resolution, tear-off & cascade window
//! placement, and target window drop-overlay rendering.
//!
//! Why this module exists:
//! On Windows (`SetCapture(hwnd)`), macOS (AppKit mouse-drag routing to origin `NSWindow`),
//! and Linux (implicit X11/Wayland pointer grab), all `MouseMoveEvent` and `MouseUpEvent`
//! callbacks during a GPUI `on_drag` fire exclusively on the originating window. This module
//! bridges that gap cleanly by:
//! 1. Resolving the live OS window under the cursor (exact Win32 Z-order walk on Windows,
//!    with GPUI `window_stack()` / `last_window_bounds` fallback on macOS/Linux/tests).
//! 2. Mapping cursor coordinates into the target window's tab strip slots (`resolve_tab_drop_slot`).
//! 3. Anchoring torn-off windows under the cursor on the cursor's monitor, and cascading newly
//!    opened windows away from their parent window.

use crate::i18n::WorkbenchKey;
#[cfg(target_os = "windows")]
use crate::workbench::other_workbench_windows;
use crate::workspace_hub::CrossWindowDragPreview;
use gpui_kit::{
    AnyElement, App, Bounds, DisplayId, FontWeight, IntoElement, ParentElement, Pixels, Point,
    Size, Styled, Window, div, point, px, size,
};
use pawsh_core::{PaneId, SpatialDirection, TabId, WindowId};
use pawsh_motion::{MotionPolicy, SpringPreset, SpringValue};
use pawsh_plugin_api::{PaneSlotRect, TabDragPayload, TabSlotRect};
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::ui_rem;
use pawsh_ui::window_chrome::{MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, TITLEBAR_HEIGHT};

/// Default logical dimensions for newly opened or torn-off Pawsh windows.
pub const DEFAULT_NEW_WINDOW_WIDTH: f32 = 1240.0;
pub const DEFAULT_NEW_WINDOW_HEIGHT: f32 = 780.0;
const CASCADE_STEP_PX: f32 = 36.0;
const TITLEBAR_DROP_BAND_EXTRA_PX: f32 = 18.0;
const TEAR_OFF_OUTSIDE_MARGIN_PX: f32 = 6.0;
const TEAR_OFF_PULL_DOWN_PX: f32 = 72.0;
const SPLIT_ZONE_HYSTERESIS: f32 = 0.02;
const TITLEBAR_SPLIT_FORGIVENESS_PX: f32 = 14.0;
const SPLIT_PREVIEW_OUTER_INSET_PX: f32 = 6.0;
const SPLIT_PREVIEW_SEAM_INSET_PX: f32 = 3.0;

/// Hit-test result identifying another live Pawsh window directly under the pointer.
#[derive(Clone, Debug)]
#[allow(
    clippy::struct_field_names,
    reason = "target_ prefix distinguishes drop-target fields from source drag coordinates"
)]
pub struct CrossWindowHit {
    pub target_window_id: WindowId,
    pub target_handle: gpui_kit::AnyWindowHandle,
    pub target_local_pos: Point<Pixels>,
    pub target_viewport_size: Size<Pixels>,
}

/// Resolved tab-strip insertion slot within a target window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTabDropSlot {
    pub target_tab_id: Option<TabId>,
    pub place_after: bool,
    pub insertion_x: Option<f32>,
    pub over_titlebar: bool,
}

/// Active tab/group/pane drag tracked on the originating `PawshWorkbench` window.
#[derive(Clone, Debug)]
pub struct ActiveTabDragSession {
    pub payload: TabDragPayload,
    pub origin_pos: Point<Pixels>,
    pub last_pos: Point<Pixels>,
    pub last_target: Option<CrossWindowHit>,
    pub last_slot: Option<ResolvedTabDropSlot>,
    /// Original `(active_tab_id, zoomed_pane)` temporarily stashed while dragging the active tab
    /// into the pane area so the underlying fallback tab can be live-revealed for section drop.
    pub stashed_active_tab: Option<(TabId, Option<PaneId>)>,
}

/// Live split drop-zone target resolved when dragging a tab or split pane over a visible pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitDropPreview {
    pub target_pane_id: PaneId,
    pub side: SpatialDirection,
    pub pane_rect: PaneSlotRect,
}

/// Titlebar reorder forgiveness band preventing accidental split overlays while quickly
/// reordering tabs horizontally near the tab bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitlebarSplitGuard {
    pub origin_pos: Point<Pixels>,
    pub viewport_size: Size<Pixels>,
    pub titlebar_at_bottom: bool,
    pub titlebar_height: f32,
}

/// Computed logical rectangles for the Windows-Snap-style split preview overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitPreviewGeometry {
    /// Inset translucent preview card covering the target half of the hovered pane.
    pub card: Bounds<Pixels>,
    /// Crisp 2px accent seam along the exact future split boundary.
    pub seam: Bounds<Pixels>,
}

/// Smooth spring-driven rect & opacity state for Windows-11-Snap-style split preview morphing.
pub struct SplitPreviewMotion {
    active: bool,
    x: SpringValue,
    y: SpringValue,
    w: SpringValue,
    h: SpringValue,
    opacity: SpringValue,
}

impl Default for SplitPreviewMotion {
    fn default() -> Self {
        Self::new()
    }
}

impl SplitPreviewMotion {
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: false,
            x: SpringValue::new(0.0, SpringPreset::Snappy),
            y: SpringValue::new(0.0, SpringPreset::Snappy),
            w: SpringValue::new(0.0, SpringPreset::Snappy),
            h: SpringValue::new(0.0, SpringPreset::Snappy),
            opacity: SpringValue::new(0.0, SpringPreset::Snappy),
        }
    }

    /// Resets animation state when no split preview is shown so the next hover snaps directly
    /// to its initial target rect and fades in cleanly instead of flying in from `(0, 0)`.
    pub fn reset(&mut self) {
        if self.active {
            self.active = false;
            self.opacity.snap(0.0);
        }
    }

    /// Retargets and advances the animated preview card rectangle and opacity for this frame.
    pub fn tick(
        &mut self,
        target_card: Bounds<Pixels>,
        policy: &MotionPolicy,
        window: &Window,
        cx: &App,
    ) -> (Bounds<Pixels>, f32) {
        let tx = f32::from(target_card.origin.x);
        let ty = f32::from(target_card.origin.y);
        let tw = f32::from(target_card.size.width);
        let th = f32::from(target_card.size.height);
        let animate = policy.should_animate_overlay() && !cx.reduce_motion();

        if !animate {
            self.active = true;
            self.x.snap(tx);
            self.y.snap(ty);
            self.w.snap(tw);
            self.h.snap(th);
            self.opacity.snap(1.0);
            return (target_card, 1.0);
        }

        let now = cx.background_executor().now();
        if self.active {
            self.x.set_target(tx, policy, now);
            self.y.set_target(ty, policy, now);
            self.w.set_target(tw, policy, now);
            self.h.set_target(th, policy, now);
        } else {
            self.active = true;
            self.x.snap(tx);
            self.y.snap(ty);
            self.w.snap(tw);
            self.h.snap(th);
            self.opacity.snap(0.0);
        }
        self.opacity.set_target(1.0, policy, now);

        let cx_val = self.x.tick_with_cx(window, cx, policy);
        let cy_val = self.y.tick_with_cx(window, cx, policy);
        let cw_val = self.w.tick_with_cx(window, cx, policy).max(4.0);
        let ch_val = self.h.tick_with_cx(window, cx, policy).max(4.0);
        let op = self
            .opacity
            .tick_with_cx(window, cx, policy)
            .clamp(0.0, 1.0);
        (
            Bounds::new(point(px(cx_val), px(cy_val)), size(px(cw_val), px(ch_val))),
            op,
        )
    }
}

/// Returns `true` when `pos` lies inside the titlebar reorder forgiveness band for a drag that
/// started inside the titlebar.
#[must_use]
pub fn is_in_titlebar_split_guard(pos: Point<Pixels>, guard: TitlebarSplitGuard) -> bool {
    let my = f32::from(pos.y);
    let origin_y = f32::from(guard.origin_pos.y);
    let vh = f32::from(guard.viewport_size.height);
    let tb_h = guard.titlebar_height.max(1.0);
    if guard.titlebar_at_bottom {
        let started_in_bar = origin_y >= vh - tb_h - 12.0;
        started_in_bar && my >= vh - tb_h - TITLEBAR_SPLIT_FORGIVENESS_PX
    } else {
        let started_in_bar = origin_y <= tb_h + 12.0;
        started_in_bar && my <= tb_h + TITLEBAR_SPLIT_FORGIVENESS_PX
    }
}

/// Returns `true` when `pos` is outside the window viewport bounds (beyond tear-off margin).
#[must_use]
pub fn is_outside_window_bounds(pos: Point<Pixels>, viewport_size: Size<Pixels>) -> bool {
    let mx = f32::from(pos.x);
    let my = f32::from(pos.y);
    let vw = f32::from(viewport_size.width);
    let vh = f32::from(viewport_size.height);
    mx < -TEAR_OFF_OUTSIDE_MARGIN_PX
        || mx > vw + TEAR_OFF_OUTSIDE_MARGIN_PX
        || my < -TEAR_OFF_OUTSIDE_MARGIN_PX
        || my > vh + TEAR_OFF_OUTSIDE_MARGIN_PX
}

/// Computes the union bounding rect `(left, top, right, bottom)` across all valid pane slots.
#[must_use]
pub fn pane_slots_union_rect(panes: &[PaneSlotRect]) -> Option<(f32, f32, f32, f32)> {
    let mut union: Option<(f32, f32, f32, f32)> = None;
    for r in panes {
        if r.right <= r.left + 1.0 || r.bottom <= r.top + 1.0 {
            continue;
        }
        union = Some(match union {
            None => (r.left, r.top, r.right, r.bottom),
            Some((l, t, ri, b)) => (
                l.min(r.left),
                t.min(r.top),
                ri.max(r.right),
                b.max(r.bottom),
            ),
        });
    }
    union
}

/// Returns `true` when `pos` lies inside `(left, top, right, bottom)` (inclusive).
#[must_use]
pub fn point_in_rect(pos: Point<Pixels>, rect: (f32, f32, f32, f32)) -> bool {
    let mx = f32::from(pos.x);
    let my = f32::from(pos.y);
    let (l, t, r, b) = rect;
    mx >= l && mx <= r && my >= t && my <= b
}

/// Projects `layout`'s normalized `[0, 1] × [0, 1]` pane bounds onto `content_rect`.
#[must_use]
pub fn project_layout_pane_slots(
    layout: &pawsh_core::LayoutNode,
    content_rect: (f32, f32, f32, f32),
) -> Vec<PaneSlotRect> {
    let (left, top, right, bottom) = content_rect;
    let w = right - left;
    let h = bottom - top;
    if w <= 1.0 || h <= 1.0 {
        return Vec::new();
    }
    layout
        .compute_bounds()
        .into_iter()
        .map(|pb| PaneSlotRect {
            pane_id: pb.pane_id,
            left: left + pb.rect.x * w,
            top: top + pb.rect.y * h,
            right: left + (pb.rect.x + pb.rect.width) * w,
            bottom: top + (pb.rect.y + pb.rect.height) * h,
        })
        .collect()
}

/// Hit-tests `pos` against measured visible `panes` and resolves which cardinal split half
/// (`Left`, `Right`, `Up`, `Down`) of the hovered pane should receive the dropped session.
///
/// Uses X-diagonal nearest-edge partitioning in normalized `[0, 1] × [0, 1]` pane space with
/// `0.02` hysteresis on the same pane to prevent diagonal flicker, plus an optional titlebar
/// forgiveness band so quick horizontal tab reordering never flashes the split overlay.
#[must_use]
pub fn hit_test_pane_split_zone(
    pos: Point<Pixels>,
    panes: &[PaneSlotRect],
    excluded_pane: Option<PaneId>,
    previous: Option<SplitDropPreview>,
    titlebar_guard: Option<TitlebarSplitGuard>,
) -> Option<SplitDropPreview> {
    let mx = f32::from(pos.x);
    let my = f32::from(pos.y);

    if let Some(guard) = titlebar_guard
        && is_in_titlebar_split_guard(pos, guard)
    {
        return None;
    }

    let rect = panes.iter().copied().find(|r| {
        r.right > r.left + 1.0
            && r.bottom > r.top + 1.0
            && mx >= r.left
            && mx <= r.right
            && my >= r.top
            && my <= r.bottom
    })?;

    if excluded_pane == Some(rect.pane_id) {
        return None;
    }

    let w = (rect.right - rect.left).max(1.0);
    let h = (rect.bottom - rect.top).max(1.0);
    let u = ((mx - rect.left) / w).clamp(0.0, 1.0);
    let v = ((my - rect.top) / h).clamp(0.0, 1.0);

    let dist_for = |side: SpatialDirection| match side {
        SpatialDirection::Left => u,
        SpatialDirection::Right => 1.0 - u,
        SpatialDirection::Up => v,
        SpatialDirection::Down => 1.0 - v,
    };

    let candidates = [
        SpatialDirection::Left,
        SpatialDirection::Right,
        SpatialDirection::Up,
        SpatialDirection::Down,
    ];
    let mut best_side = SpatialDirection::Left;
    let mut best_dist = dist_for(best_side);
    for side in candidates.into_iter().skip(1) {
        let d = dist_for(side);
        if d < best_dist {
            best_dist = d;
            best_side = side;
        }
    }

    let side = if let Some(prev) = previous
        && prev.target_pane_id == rect.pane_id
        && prev.side != best_side
        && dist_for(prev.side) - best_dist < SPLIT_ZONE_HYSTERESIS
    {
        prev.side
    } else {
        best_side
    };

    Some(SplitDropPreview {
        target_pane_id: rect.pane_id,
        side,
        pane_rect: rect,
    })
}

/// Computes the inset preview card and future split-divider seam bounds for `side` inside
/// `pane_rect`.
#[must_use]
pub fn compute_split_preview_rects(
    pane_rect: PaneSlotRect,
    side: SpatialDirection,
) -> SplitPreviewGeometry {
    let w = (pane_rect.right - pane_rect.left).max(0.0);
    let h = (pane_rect.bottom - pane_rect.top).max(0.0);
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let outer = SPLIT_PREVIEW_OUTER_INSET_PX
        .min(half_w * 0.15)
        .min(half_h * 0.15);
    let seam_in = SPLIT_PREVIEW_SEAM_INSET_PX.min(outer);

    match side {
        SpatialDirection::Left => SplitPreviewGeometry {
            card: Bounds::new(
                point(px(pane_rect.left + outer), px(pane_rect.top + outer)),
                size(
                    px((half_w - outer - seam_in).max(4.0)),
                    px((h - 2.0 * outer).max(4.0)),
                ),
            ),
            seam: Bounds::new(
                point(px(pane_rect.left + half_w - 1.0), px(pane_rect.top + outer)),
                size(px(2.0), px((h - 2.0 * outer).max(4.0))),
            ),
        },
        SpatialDirection::Right => SplitPreviewGeometry {
            card: Bounds::new(
                point(
                    px(pane_rect.left + half_w + seam_in),
                    px(pane_rect.top + outer),
                ),
                size(
                    px((half_w - outer - seam_in).max(4.0)),
                    px((h - 2.0 * outer).max(4.0)),
                ),
            ),
            seam: Bounds::new(
                point(px(pane_rect.left + half_w - 1.0), px(pane_rect.top + outer)),
                size(px(2.0), px((h - 2.0 * outer).max(4.0))),
            ),
        },
        SpatialDirection::Up => SplitPreviewGeometry {
            card: Bounds::new(
                point(px(pane_rect.left + outer), px(pane_rect.top + outer)),
                size(
                    px((w - 2.0 * outer).max(4.0)),
                    px((half_h - outer - seam_in).max(4.0)),
                ),
            ),
            seam: Bounds::new(
                point(px(pane_rect.left + outer), px(pane_rect.top + half_h - 1.0)),
                size(px((w - 2.0 * outer).max(4.0)), px(2.0)),
            ),
        },
        SpatialDirection::Down => SplitPreviewGeometry {
            card: Bounds::new(
                point(
                    px(pane_rect.left + outer),
                    px(pane_rect.top + half_h + seam_in),
                ),
                size(
                    px((w - 2.0 * outer).max(4.0)),
                    px((half_h - outer - seam_in).max(4.0)),
                ),
            ),
            seam: Bounds::new(
                point(px(pane_rect.left + outer), px(pane_rect.top + half_h - 1.0)),
                size(px((w - 2.0 * outer).max(4.0)), px(2.0)),
            ),
        },
    }
}

/// Maps a target-window-local pointer position and its measured tab pill rectangles into a
/// concrete insertion target and visual vertical insertion-bar X coordinate, aware of swapped
/// bottom tab bars and scaled/compact titlebar heights.
#[must_use]
pub fn resolve_tab_drop_slot_for_bar(
    local_pos: Point<Pixels>,
    viewport_size: Size<Pixels>,
    slots: &[TabSlotRect],
    titlebar_at_bottom: bool,
    titlebar_height: f32,
) -> ResolvedTabDropSlot {
    let lx = f32::from(local_pos.x);
    let ly = f32::from(local_pos.y);
    let vp_w = f32::from(viewport_size.width).max(MIN_WINDOW_WIDTH);
    let vp_h = f32::from(viewport_size.height).max(MIN_WINDOW_HEIGHT);
    let tb_h = titlebar_height.max(1.0);
    let over_titlebar = if titlebar_at_bottom {
        ly >= vp_h - tb_h - TITLEBAR_DROP_BAND_EXTRA_PX
    } else {
        ly <= tb_h + TITLEBAR_DROP_BAND_EXTRA_PX
    };

    let mut ordered: Vec<TabSlotRect> = slots.to_vec();
    ordered.sort_by(|a, b| a.left.total_cmp(&b.left));

    if !over_titlebar {
        let insertion_x = ordered
            .last()
            .map(|last| (last.right + 2.0).min(vp_w - 8.0));
        return ResolvedTabDropSlot {
            target_tab_id: None,
            place_after: true,
            insertion_x,
            over_titlebar: false,
        };
    }

    let Some(first) = ordered.first() else {
        return ResolvedTabDropSlot {
            target_tab_id: None,
            place_after: true,
            insertion_x: None,
            over_titlebar: true,
        };
    };

    if lx < first.left {
        return ResolvedTabDropSlot {
            target_tab_id: Some(first.tab_id),
            place_after: false,
            insertion_x: Some((first.left - 1.5).max(4.0)),
            over_titlebar: true,
        };
    }

    for idx in 0..ordered.len() {
        let slot = ordered[idx];
        if lx >= slot.left && lx <= slot.right {
            let mid_x = f32::midpoint(slot.left, slot.right);
            let place_after = lx >= mid_x;
            let insertion_x = if place_after {
                (slot.right + 1.5).min(vp_w - 8.0)
            } else {
                (slot.left - 1.5).max(4.0)
            };
            return ResolvedTabDropSlot {
                target_tab_id: Some(slot.tab_id),
                place_after,
                insertion_x: Some(insertion_x),
                over_titlebar: true,
            };
        }

        if let Some(next) = ordered.get(idx + 1)
            && lx > slot.right
            && lx < next.left
        {
            return ResolvedTabDropSlot {
                target_tab_id: Some(slot.tab_id),
                place_after: true,
                insertion_x: Some(f32::midpoint(slot.right, next.left)),
                over_titlebar: true,
            };
        }
    }

    let last = ordered[ordered.len() - 1];
    ResolvedTabDropSlot {
        target_tab_id: None,
        place_after: true,
        insertion_x: Some((last.right + 2.0).min(vp_w - 8.0)),
        over_titlebar: true,
    }
}

/// Returns `true` when dragging from `origin_pos` to `current_pos` should tear the tab out into
/// a standalone Pawsh window, aware of swapped bottom tab bars and scaled/compact heights.
///
/// Crucially, drags that begin inside a docked left or right sidebar (`origin_pos.y > titlebar_height + 12.0`)
/// only tear off when dragged **outside** the window bounds — never when reordered vertically
/// inside the sidebar list.
#[must_use]
pub fn should_tear_off_tab_drag_for_bar(
    origin_pos: Point<Pixels>,
    current_pos: Point<Pixels>,
    viewport_size: Size<Pixels>,
    titlebar_at_bottom: bool,
    titlebar_height: f32,
) -> bool {
    let my = f32::from(current_pos.y);
    let vh = f32::from(viewport_size.height);
    let origin_y = f32::from(origin_pos.y);
    let tb_h = titlebar_height.max(1.0);

    let outside_window = is_outside_window_bounds(current_pos, viewport_size);
    let pulled_from_bar = if titlebar_at_bottom {
        let started_in_bar = origin_y >= vh - tb_h - 12.0;
        started_in_bar && my < vh - tb_h - TEAR_OFF_PULL_DOWN_PX
    } else {
        let started_in_titlebar = origin_y <= tb_h + 12.0;
        started_in_titlebar && my > tb_h + TEAR_OFF_PULL_DOWN_PX
    };

    outside_window || pulled_from_bar
}

/// Clamps `desired_size` and `origin` strictly inside `work_area` while honoring minimum window
/// dimensions.
#[must_use]
pub fn clamp_window_bounds_to_work_area(
    origin: Point<Pixels>,
    desired_size: Size<Pixels>,
    work_area: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let wx = f32::from(work_area.origin.x);
    let wy = f32::from(work_area.origin.y);
    let ww = f32::from(work_area.size.width).max(MIN_WINDOW_WIDTH);
    let wh = f32::from(work_area.size.height).max(MIN_WINDOW_HEIGHT);

    let w = f32::from(desired_size.width).clamp(MIN_WINDOW_WIDTH.min(ww), ww);
    let h = f32::from(desired_size.height).clamp(MIN_WINDOW_HEIGHT.min(wh), wh);

    let max_x = (wx + ww - w).max(wx);
    let max_y = (wy + wh - h).max(wy);
    let x = f32::from(origin.x).clamp(wx, max_x);
    let y = f32::from(origin.y).clamp(wy, max_y);

    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

/// Computes cascaded bounds offset by `(+36px, +36px)` from `source_bounds`, wrapping cleanly
/// back to the top-left of `work_area` when the bottom-right corner would overflow, using
/// `default_size` when the source window is maximized.
#[must_use]
pub fn compute_cascaded_bounds_with_default_size(
    source_bounds: Bounds<Pixels>,
    source_maximized: bool,
    work_area: Bounds<Pixels>,
    default_size: Size<Pixels>,
) -> Bounds<Pixels> {
    let desired_size = if source_maximized {
        default_size
    } else {
        source_bounds.size
    };

    let wx = f32::from(work_area.origin.x);
    let wy = f32::from(work_area.origin.y);
    let ww = f32::from(work_area.size.width).max(MIN_WINDOW_WIDTH);
    let wh = f32::from(work_area.size.height).max(MIN_WINDOW_HEIGHT);

    let w = f32::from(desired_size.width).clamp(MIN_WINDOW_WIDTH.min(ww), ww);
    let h = f32::from(desired_size.height).clamp(MIN_WINDOW_HEIGHT.min(wh), wh);

    let (raw_x, raw_y) = if source_maximized {
        (wx + CASCADE_STEP_PX, wy + CASCADE_STEP_PX)
    } else {
        (
            f32::from(source_bounds.origin.x) + CASCADE_STEP_PX,
            f32::from(source_bounds.origin.y) + CASCADE_STEP_PX,
        )
    };

    let origin = if raw_x + w > wx + ww || raw_y + h > wy + wh {
        point(px(wx + CASCADE_STEP_PX), px(wy + CASCADE_STEP_PX))
    } else {
        point(px(raw_x), px(raw_y))
    };

    clamp_window_bounds_to_work_area(origin, size(px(w), px(h)), work_area)
}

/// Extracts the live Win32 `HWND` for `window` on Windows (returns `None` on other platforms or
/// headless `TestWindow`s).
pub fn resolve_window_native_hwnd(window: &Window) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        match HasWindowHandle::window_handle(window) {
            Ok(handle) => match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                _ => None,
            },
            Err(_) => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}

/// Resolves another live `PawshWorkbench` window directly under the pointer, honoring real OS
/// Z-order occlusion on Windows and falling back to GPUI window bounds / stack order on macOS,
/// Linux, and headless tests.
pub fn hit_test_other_workbench_window(
    source_window_id: WindowId,
    source_local_pos: Point<Pixels>,
    source_window: &Window,
    cx: &App,
) -> Option<CrossWindowHit> {
    #[cfg(target_os = "windows")]
    if let Some(source_hwnd) = resolve_window_native_hwnd(source_window) {
        return win32_hit_test_other_workbench_window(
            source_window_id,
            source_window.window_handle(),
            source_hwnd,
            cx,
        );
    }

    fallback_hit_test_other_workbench_window(source_window_id, source_local_pos, source_window, cx)
}

fn fallback_hit_test_other_workbench_window(
    source_window_id: WindowId,
    source_local_pos: Point<Pixels>,
    source_window: &Window,
    cx: &App,
) -> Option<CrossWindowHit> {
    let source_vp = source_window.viewport_size();
    let lx = f32::from(source_local_pos.x);
    let ly = f32::from(source_local_pos.y);
    if lx >= 0.0
        && lx <= f32::from(source_vp.width)
        && ly >= 0.0
        && ly <= f32::from(source_vp.height)
    {
        return None;
    }

    let source_bounds = source_window.bounds();
    let screen_pos = point(
        source_bounds.origin.x + source_local_pos.x,
        source_bounds.origin.y + source_local_pos.y,
    );
    let source_handle = source_window.window_handle();

    let candidates = cx
        .window_stack()
        .unwrap_or_else(|| cx.windows().into_iter().rev().collect());

    for handle in candidates {
        if handle == source_handle {
            continue;
        }
        let Some(wb_entity) = crate::workbench::workbench_from_window(handle, cx) else {
            continue;
        };
        let wb = wb_entity.read(cx);
        if wb.state.window_id == source_window_id {
            continue;
        }
        let target_bounds = wb.layout.last_window_bounds;
        // Wayland reports (0, 0) for every window origin; avoid false cross-window matches there.
        #[cfg(all(unix, not(target_os = "macos"), not(test)))]
        if f32::from(source_bounds.origin.x).abs() < 0.5
            && f32::from(source_bounds.origin.y).abs() < 0.5
            && f32::from(target_bounds.origin.x).abs() < 0.5
            && f32::from(target_bounds.origin.y).abs() < 0.5
        {
            continue;
        }
        if target_bounds.contains(&screen_pos) {
            return Some(CrossWindowHit {
                target_window_id: wb.state.window_id,
                target_handle: handle,
                target_local_pos: point(
                    screen_pos.x - target_bounds.origin.x,
                    screen_pos.y - target_bounds.origin.y,
                ),
                target_viewport_size: wb.layout.last_viewport_size,
            });
        }
    }

    None
}

#[cfg(target_os = "windows")]
fn win32_hit_test_other_workbench_window(
    source_window_id: WindowId,
    source_handle: gpui_kit::AnyWindowHandle,
    source_hwnd: isize,
    cx: &App,
) -> Option<CrossWindowHit> {
    use std::collections::HashMap;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PointW {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RectW {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    const GW_HWNDNEXT: u32 = 2;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TRANSPARENT: isize = 0x0000_0020;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const DWMWA_CLOAKED: u32 = 14;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(lp_point: *mut PointW) -> i32;
        fn GetTopWindow(hwnd: isize) -> isize;
        fn GetWindow(hwnd: isize, u_cmd: u32) -> isize;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, lp_rect: *mut RectW) -> i32;
        fn GetClientRect(hwnd: isize, lp_rect: *mut RectW) -> i32;
        fn ScreenToClient(hwnd: isize, lp_point: *mut PointW) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *mut std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let mut targets: HashMap<isize, (WindowId, gpui_kit::AnyWindowHandle)> = HashMap::new();
    for (handle, wb_entity) in other_workbench_windows(source_handle, cx) {
        let wb = wb_entity.read(cx);
        if wb.state.window_id == source_window_id {
            continue;
        }
        if let Some(hwnd) = wb.chrome.native_hwnd
            && hwnd != source_hwnd
        {
            targets.insert(hwnd, (wb.state.window_id, handle));
        }
    }
    if targets.is_empty() {
        return None;
    }

    let mut cursor = PointW::default();
    // SAFETY: `cursor` is a valid stack-allocated `POINT`.
    if unsafe { GetCursorPos(&raw mut cursor) } == 0 {
        return None;
    }

    // SAFETY: Standard Win32 Z-order traversal with valid stack-local out-parameters.
    let mut cur = unsafe { GetTopWindow(0) };
    let cloaked_size = u32::try_from(size_of::<u32>()).unwrap_or(4);
    let mut steps = 0usize;
    while cur != 0 && steps < 4096 {
        steps += 1;
        // SAFETY: `cur` is a non-null HWND returned by Win32 Z-order traversal.
        let visible = unsafe { IsWindowVisible(cur) } != 0;
        // SAFETY: `cur` is a non-null HWND returned by Win32 Z-order traversal.
        let iconic = unsafe { IsIconic(cur) } != 0;
        if visible && !iconic {
            let is_pawsh_target = targets.contains_key(&cur);
            if cur == source_hwnd || is_pawsh_target {
                let mut cloaked = 0u32;
                // SAFETY: `cloaked` is a valid stack-local `u32` whose byte size equals `cloaked_size`.
                let dwm_hr = unsafe {
                    DwmGetWindowAttribute(
                        cur,
                        DWMWA_CLOAKED,
                        (&raw mut cloaked).cast(),
                        cloaked_size,
                    )
                };
                let is_cloaked = dwm_hr == 0 && cloaked != 0;
                if !is_cloaked {
                    let mut rc = RectW::default();
                    // SAFETY: `rc` is a valid stack-allocated `RECT` out-parameter.
                    let has_rect = unsafe { GetWindowRect(cur, &raw mut rc) } != 0;
                    if has_rect
                        && cursor.x >= rc.left
                        && cursor.x < rc.right
                        && cursor.y >= rc.top
                        && cursor.y < rc.bottom
                    {
                        if cur == source_hwnd {
                            return None;
                        }
                        let (target_window_id, target_handle) = targets.remove(&cur)?;
                        let mut client_pt = cursor;
                        // SAFETY: `client_pt` is a valid stack-allocated `POINT` out-parameter.
                        let _ = unsafe { ScreenToClient(cur, &raw mut client_pt) };
                        let mut client_rc = RectW::default();
                        // SAFETY: `client_rc` is a valid stack-allocated `RECT` out-parameter.
                        let _ = unsafe { GetClientRect(cur, &raw mut client_rc) };
                        // SAFETY: `cur` is a live top-level HWND returned by Win32 enumeration.
                        let dpi = unsafe { GetDpiForWindow(cur) };
                        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
                        let local_pos = point(
                            px(client_pt.x as f32 / scale),
                            px(client_pt.y as f32 / scale),
                        );
                        let vp_w = ((client_rc.right - client_rc.left).max(0) as f32) / scale;
                        let vp_h = ((client_rc.bottom - client_rc.top).max(0) as f32) / scale;
                        return Some(CrossWindowHit {
                            target_window_id,
                            target_handle,
                            target_local_pos: local_pos,
                            target_viewport_size: size(px(vp_w), px(vp_h)),
                        });
                    }
                }
            } else {
                // SAFETY: `cur` is a non-null HWND returned by Win32 Z-order traversal.
                let ex_style = unsafe { GetWindowLongPtrW(cur, GWL_EXSTYLE) };
                let skip_overlay =
                    (ex_style & WS_EX_TRANSPARENT) != 0 || (ex_style & WS_EX_TOOLWINDOW) != 0;
                if !skip_overlay {
                    let mut cloaked = 0u32;
                    // SAFETY: `cloaked` is a valid stack-local `u32` whose byte size equals `cloaked_size`.
                    let dwm_hr = unsafe {
                        DwmGetWindowAttribute(
                            cur,
                            DWMWA_CLOAKED,
                            (&raw mut cloaked).cast(),
                            cloaked_size,
                        )
                    };
                    let is_cloaked = dwm_hr == 0 && cloaked != 0;
                    if !is_cloaked {
                        let mut rc = RectW::default();
                        // SAFETY: `rc` is a valid stack-allocated `RECT` out-parameter.
                        let has_rect = unsafe { GetWindowRect(cur, &raw mut rc) } != 0;
                        if has_rect
                            && cursor.x >= rc.left
                            && cursor.x < rc.right
                            && cursor.y >= rc.top
                            && cursor.y < rc.bottom
                        {
                            // Another application window occludes this screen point.
                            return None;
                        }
                    }
                }
            }
        }
        // SAFETY: `cur` is a valid HWND handle from Win32 Z-order traversal.
        cur = unsafe { GetWindow(cur, GW_HWNDNEXT) };
    }

    None
}

/// Computes `(bounds, display_id)` for a freshly torn-off window anchored near the pointer on
/// the monitor containing the pointer, using `default_size` when the source window is maximized.
pub fn resolve_tear_off_window_placement_with_default_size(
    source_window: &Window,
    source_local_pos: Point<Pixels>,
    default_size: Size<Pixels>,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    let desired_size = if source_window.is_maximized() {
        default_size
    } else {
        source_window.bounds().size
    };

    let ui_scale = pawsh_ui::UiScale::from_window(source_window);
    let half_titlebar_px = ui_scale.to_px_f32(TITLEBAR_HEIGHT) * 0.5;
    #[cfg(target_os = "windows")]
    if resolve_window_native_hwnd(source_window).is_some()
        && let Some(placement) = win32_tear_off_placement(desired_size, half_titlebar_px, cx)
    {
        return placement;
    }

    let source_bounds = source_window.bounds();
    let screen_pos = point(
        source_bounds.origin.x + source_local_pos.x,
        source_bounds.origin.y + source_local_pos.y,
    );
    let displays = cx.displays();
    let target_display = displays
        .iter()
        .find(|d| d.bounds().contains(&screen_pos))
        .cloned()
        .or_else(|| source_window.display(cx))
        .or_else(|| cx.primary_display());

    if let Some(disp) = target_display {
        let origin = point(
            px(f32::from(screen_pos.x) - 140.0),
            px(f32::from(screen_pos.y) - half_titlebar_px),
        );
        let bounds = clamp_window_bounds_to_work_area(origin, desired_size, disp.visible_bounds());
        (bounds, Some(disp.id()))
    } else {
        (Bounds::centered(None, desired_size, cx), None)
    }
}

#[cfg(target_os = "windows")]
fn win32_tear_off_placement(
    desired_size: Size<Pixels>,
    half_titlebar_px: f32,
    cx: &App,
) -> Option<(Bounds<Pixels>, Option<DisplayId>)> {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PointW {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RectW {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MonitorInfoW {
        cb_size: u32,
        rc_monitor: RectW,
        rc_work: RectW,
        dw_flags: u32,
    }

    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const MDT_EFFECTIVE_DPI: i32 = 0;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(lp_point: *mut PointW) -> i32;
        fn MonitorFromPoint(pt: PointW, dw_flags: u32) -> isize;
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfoW) -> i32;
    }
    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(
            h_monitor: isize,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }

    let mut pt = PointW::default();
    // SAFETY: valid stack-allocated out-parameter.
    if unsafe { GetCursorPos(&raw mut pt) } == 0 {
        return None;
    }
    // SAFETY: `pt` is passed by value and `MONITOR_DEFAULTTONEAREST` always selects a monitor.
    let hmon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    if hmon == 0 {
        return None;
    }
    let mut info = MonitorInfoW {
        cb_size: u32::try_from(size_of::<MonitorInfoW>()).unwrap_or(u32::MAX),
        rc_monitor: RectW::default(),
        rc_work: RectW::default(),
        dw_flags: 0,
    };
    // SAFETY: `info.cb_size` is initialized properly.
    if unsafe { GetMonitorInfoW(hmon, &raw mut info) } == 0 {
        return None;
    }
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    // SAFETY: valid out-pointers for monitor effective DPI query.
    let dpi_hr =
        unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
    let scale = if dpi_hr == 0 && dpi_x > 0 {
        dpi_x as f32 / 96.0
    } else {
        1.0
    };

    let work_area = Bounds::new(
        point(
            px(info.rc_work.left as f32 / scale),
            px(info.rc_work.top as f32 / scale),
        ),
        size(
            px((info.rc_work.right - info.rc_work.left) as f32 / scale),
            px((info.rc_work.bottom - info.rc_work.top) as f32 / scale),
        ),
    );
    let origin = point(
        px(pt.x as f32 / scale - 140.0),
        px(pt.y as f32 / scale - half_titlebar_px),
    );
    let bounds = clamp_window_bounds_to_work_area(origin, desired_size, work_area);
    let target_id = DisplayId::new(hmon.cast_unsigned() as u64);
    let matched_display = cx
        .displays()
        .into_iter()
        .find(|d| d.id() == target_id)
        .map(|d| d.id());
    Some((bounds, matched_display))
}

/// Computes cascaded `(bounds, display_id)` for a new window opened relative to `source_window`,
/// using `default_size` as fallback when the source window is absent or maximized.
pub fn resolve_cascaded_window_placement_with_default_size(
    source_window: Option<&Window>,
    default_size: Size<Pixels>,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    if let Some(win) = source_window {
        let disp = win.display(cx).or_else(|| cx.primary_display());
        if let Some(disp) = disp {
            let bounds = compute_cascaded_bounds_with_default_size(
                win.bounds(),
                win.is_maximized(),
                disp.visible_bounds(),
                default_size,
            );
            return (bounds, Some(disp.id()));
        }
    }
    let disp = cx.primary_display();
    let display_id = disp.as_ref().map(|d| d.id());
    let bounds = Bounds::centered(display_id, default_size, cx);
    (bounds, display_id)
}

/// Renders the non-interactive Windows-Snap-style split drop-zone preview over a hovered pane
/// while dragging a session tab or split pane.
///
/// Painted as an `.absolute().inset_0()` layer so hovering causes zero layout shift / zero
/// terminal SIGWINCH resizes.
pub fn render_split_drop_overlay(
    pane_rect: PaneSlotRect,
    side: SpatialDirection,
    animated_card: Option<Bounds<Pixels>>,
    opacity: f32,
    dragged_title: Option<&str>,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let accent = theme.accent;
    let hc = theme.palette.high_contrast;
    let op = opacity.clamp(0.0, 1.0);
    let geom = compute_split_preview_rects(pane_rect, side);
    let card = animated_card.unwrap_or(geom.card);

    let pane_w = (pane_rect.right - pane_rect.left).max(0.0);
    let pane_h = (pane_rect.bottom - pane_rect.top).max(0.0);
    let card_w = f32::from(card.size.width);
    let card_h = f32::from(card.size.height);

    let (icon, label_key) = match side {
        SpatialDirection::Left => (IconName::PanelLeft, WorkbenchKey::SplitDropLeft),
        SpatialDirection::Right => (IconName::PanelRight, WorkbenchKey::SplitDropRight),
        SpatialDirection::Up => (IconName::PanelTop, WorkbenchKey::SplitDropTop),
        SpatialDirection::Down => (IconName::PanelBottom, WorkbenchKey::SplitDropBottom),
    };
    let label = view.msg(label_key);

    let card_fill_alpha = if hc {
        0.24
    } else if theme.palette.is_light {
        0.14
    } else {
        0.17
    };
    let card_border_alpha = if hc { 0.95 } else { 0.85 };
    let frame_border_alpha = if hc { 0.65 } else { 0.30 };
    let frame_wash_alpha = if hc { 0.06 } else { 0.03 };
    let seam_alpha = if hc { 0.95 } else { 0.78 };
    let show_subtitle =
        card_w >= 200.0 && card_h >= 120.0 && dragged_title.is_some_and(|t| !t.trim().is_empty());

    let mut badge_inner = div()
        .px(ui_rem(12.0))
        .py(ui_rem(7.0))
        .rounded(ui_rem(theme.components.radius_md))
        .bg(theme.components.popover_bg.alpha(0.94))
        .border_1()
        .border_color(accent.alpha(if hc { 0.85 } else { 0.55 }))
        .shadow(theme.components.control_shadow())
        .flex()
        .flex_col()
        .items_center()
        .gap(ui_rem(2.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(7.0))
                .child(render_icon(icon, ICON_INLINE, accent))
                .child(
                    div()
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .child(label),
                ),
        );

    if show_subtitle && let Some(title) = dragged_title {
        badge_inner = badge_inner.child(
            div()
                .max_w(px((card_w - 48.0).clamp(96.0, 260.0)))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(title.to_string()),
        );
    }

    let mut card_div = div()
        .absolute()
        .left(card.origin.x)
        .top(card.origin.y)
        .w(card.size.width)
        .h(card.size.height)
        .rounded(ui_rem(theme.components.radius_lg.max(8.0)))
        .bg(accent.alpha(card_fill_alpha))
        .border_2()
        .border_color(accent.alpha(card_border_alpha))
        .shadow(theme.components.control_shadow())
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center();
    if card_w >= 88.0 && card_h >= 44.0 {
        card_div = card_div.child(badge_inner);
    }

    div()
        .absolute()
        .inset_0()
        .opacity(op)
        // Subtle outline around the specific hovered pane so multi-split targets are unmistakable.
        .child(
            div()
                .absolute()
                .left(px(pane_rect.left))
                .top(px(pane_rect.top))
                .w(px(pane_w))
                .h(px(pane_h))
                .border_1()
                .border_color(accent.alpha(frame_border_alpha))
                .bg(accent.alpha(frame_wash_alpha)),
        )
        // Crisp 2px accent seam along the exact future split boundary.
        .child(
            div()
                .absolute()
                .left(geom.seam.origin.x)
                .top(geom.seam.origin.y)
                .w(geom.seam.size.width)
                .h(geom.seam.size.height)
                .rounded_full()
                .bg(accent.alpha(seam_alpha)),
        )
        // Translucent Windows-Snap half-pane drop preview card.
        .child(card_div)
        .into_any_element()
}

/// Renders the non-interactive visual drop-target overlay on a Pawsh window while a tab or group
/// dragged from another window hovers over it.
pub fn render_cross_window_drop_overlay(
    preview: &CrossWindowDragPreview,
    view: &WorkspaceRenderView<'_>,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let accent = theme.accent;
    let chrome = view.chrome_layout;
    let bar_bottom = chrome.titlebar_at_bottom();
    let tb_h = if chrome.show_tab_bar {
        chrome.titlebar_height()
    } else {
        view.chrome_metrics().titlebar_h
    };

    if !preview.over_titlebar
        && let Some((pane_rect, side)) = preview.split_target
    {
        return div()
            .absolute()
            .inset_0()
            .border_2()
            .border_color(accent.alpha(0.55))
            .child(render_split_drop_overlay(
                pane_rect,
                side,
                None,
                1.0,
                Some(preview.label.as_str()),
                view,
            ))
            .into_any_element();
    }

    let mut overlay = div()
        .absolute()
        .inset_0()
        .border_2()
        .border_color(accent.alpha(0.75));

    // Titlebar highlight wash so the user immediately sees the docking strip.
    let mut wash = div()
        .absolute()
        .left_0()
        .right_0()
        .h(ui_rem(tb_h))
        .bg(accent.alpha(0.08));
    wash = if bar_bottom {
        wash.bottom_0()
    } else {
        wash.top_0()
    };
    overlay = overlay.child(wash);

    if let Some(ix) = preview.insertion_x {
        let mut bar_line = div()
            .absolute()
            .left(px((ix - 1.5).max(0.0)))
            .w(px(3.0))
            .h(ui_rem((tb_h - 8.0).max(8.0)))
            .rounded_full()
            .bg(accent);
        let mut dot = div()
            .absolute()
            .left(px((ix - 3.5).max(0.0)))
            .w(ui_rem(7.0))
            .h(ui_rem(7.0))
            .rounded_full()
            .bg(accent);
        if bar_bottom {
            bar_line = bar_line.bottom(ui_rem(4.0));
            dot = dot.bottom(ui_rem(2.0));
        } else {
            bar_line = bar_line.top(ui_rem(4.0));
            dot = dot.top(ui_rem(2.0));
        }
        overlay = overlay.child(bar_line).child(dot);
    }

    if !preview.over_titlebar {
        let label = if preview.is_group {
            view.fmt(WorkbenchKey::drop_overlay_move_group(
                &preview.label,
                preview.tab_count,
            ))
        } else {
            view.fmt(WorkbenchKey::drop_overlay_move_tab(&preview.label))
        };
        let mut pill_anchor = div().absolute().left_0().right_0().flex().justify_center();
        pill_anchor = if bar_bottom {
            pill_anchor.bottom(ui_rem(tb_h + 16.0))
        } else {
            pill_anchor.top(ui_rem(tb_h + 16.0))
        };
        overlay = overlay.child(
            pill_anchor.child(
                div()
                    .px(ui_rem(14.0))
                    .py(ui_rem(8.0))
                    .rounded(ui_rem(theme.components.radius_md))
                    .bg(theme.components.popover_bg.alpha(0.94))
                    .border_1()
                    .border_color(accent.alpha(0.65))
                    .shadow(theme.components.control_shadow())
                    .flex()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .child(render_icon(IconName::AppWindow, ICON_INLINE, accent))
                    .child(
                        div()
                            .max_w(ui_rem(320.0))
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            ),
        );
    }

    overlay.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(left: f32, right: f32) -> (TabId, TabSlotRect) {
        let id = TabId::new();
        (
            id,
            TabSlotRect {
                tab_id: id,
                left,
                top: 5.0,
                right,
                bottom: 31.0,
            },
        )
    }

    #[test]
    fn resolve_tab_drop_slot_covers_before_halves_gaps_end_empty_and_body() {
        let vp = size(px(1200.0), px(760.0));
        let (t1, s1) = slot(50.0, 170.0);
        let (t2, s2) = slot(180.0, 300.0);
        let slots = [s2, s1]; // intentionally unsorted

        let before = resolve_tab_drop_slot_for_bar(
            point(px(20.0), px(18.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert!(before.over_titlebar);
        assert_eq!(before.target_tab_id, Some(t1));
        assert!(!before.place_after);
        assert_eq!(before.insertion_x, Some(48.5));

        let left_half = resolve_tab_drop_slot_for_bar(
            point(px(80.0), px(18.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert_eq!(left_half.target_tab_id, Some(t1));
        assert!(!left_half.place_after);
        assert_eq!(left_half.insertion_x, Some(48.5));

        let right_half = resolve_tab_drop_slot_for_bar(
            point(px(140.0), px(18.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert_eq!(right_half.target_tab_id, Some(t1));
        assert!(right_half.place_after);
        assert_eq!(right_half.insertion_x, Some(171.5));

        let gap = resolve_tab_drop_slot_for_bar(
            point(px(175.0), px(18.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert_eq!(gap.target_tab_id, Some(t1));
        assert!(gap.place_after);
        assert_eq!(gap.insertion_x, Some(175.0));

        let past_last = resolve_tab_drop_slot_for_bar(
            point(px(450.0), px(18.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert_eq!(past_last.target_tab_id, None);
        assert!(past_last.place_after);
        assert_eq!(past_last.insertion_x, Some(302.0));

        let empty = resolve_tab_drop_slot_for_bar(
            point(px(100.0), px(18.0)),
            vp,
            &[],
            false,
            TITLEBAR_HEIGHT,
        );
        assert!(empty.over_titlebar);
        assert_eq!(empty.target_tab_id, None);
        assert!(empty.place_after);
        assert_eq!(empty.insertion_x, None);

        let body = resolve_tab_drop_slot_for_bar(
            point(px(100.0), px(200.0)),
            vp,
            &slots,
            false,
            TITLEBAR_HEIGHT,
        );
        assert!(!body.over_titlebar);
        assert_eq!(body.target_tab_id, None);
        assert!(body.place_after);
        assert_eq!(body.insertion_x, Some(302.0));

        let _ = t2;
    }

    #[test]
    fn should_tear_off_distinguishes_titlebar_from_sidebar_and_outside_bounds() {
        let vp = size(px(1200.0), px(760.0));

        // Titlebar drag staying near bar does not tear off.
        assert!(!should_tear_off_tab_drag_for_bar(
            point(px(120.0), px(18.0)),
            point(px(260.0), px(30.0)),
            vp,
            false,
            TITLEBAR_HEIGHT,
        ));
        // Titlebar drag pulled down into workspace tears off.
        assert!(should_tear_off_tab_drag_for_bar(
            point(px(120.0), px(18.0)),
            point(px(180.0), px(140.0)),
            vp,
            false,
            TITLEBAR_HEIGHT,
        ));
        // Sidebar vertical drag staying inside window does NOT tear off.
        assert!(!should_tear_off_tab_drag_for_bar(
            point(px(100.0), px(180.0)),
            point(px(110.0), px(460.0)),
            vp,
            false,
            TITLEBAR_HEIGHT,
        ));
        // Dragging outside window tears off regardless of origin.
        assert!(should_tear_off_tab_drag_for_bar(
            point(px(100.0), px(180.0)),
            point(px(-20.0), px(220.0)),
            vp,
            false,
            TITLEBAR_HEIGHT,
        ));
        assert!(should_tear_off_tab_drag_for_bar(
            point(px(120.0), px(18.0)),
            point(px(1220.0), px(18.0)),
            vp,
            false,
            TITLEBAR_HEIGHT,
        ));
    }

    #[test]
    fn bottom_tab_bar_hit_test_and_upward_tear_off_work_accurately() {
        let vp = size(px(1200.0), px(760.0));
        let (_t1, s1) = slot(50.0, 170.0);
        let slots = [s1];

        let over_bottom =
            resolve_tab_drop_slot_for_bar(point(px(80.0), px(742.0)), vp, &slots, true, 30.0);
        assert!(over_bottom.over_titlebar);
        assert_eq!(over_bottom.target_tab_id, Some(s1.tab_id));

        let in_body =
            resolve_tab_drop_slot_for_bar(point(px(80.0), px(20.0)), vp, &slots, true, 30.0);
        assert!(!in_body.over_titlebar);

        // Dragging inside the bottom bar does not tear off.
        assert!(!should_tear_off_tab_drag_for_bar(
            point(px(120.0), px(745.0)),
            point(px(260.0), px(735.0)),
            vp,
            true,
            30.0,
        ));
        // Pulling upward from the bottom bar tears off.
        assert!(should_tear_off_tab_drag_for_bar(
            point(px(120.0), px(745.0)),
            point(px(140.0), px(620.0)),
            vp,
            true,
            30.0,
        ));
        // Sidebar vertical drag does not tear off even when tab bar is at bottom.
        assert!(!should_tear_off_tab_drag_for_bar(
            point(px(100.0), px(200.0)),
            point(px(100.0), px(40.0)),
            vp,
            true,
            30.0,
        ));
    }

    #[test]
    fn scaled_titlebar_hit_test_and_tear_off_track_2x_ui_scale() {
        let vp = size(px(1200.0), px(760.0));
        let chrome = pawsh_ui::ChromeLayoutState::default();
        let scaled_tb = pawsh_ui::UiScale::new(2.0).to_px_f32(chrome.titlebar_height());
        assert_eq!(scaled_tb, 76.0);
        let (_t1, s1) = slot(100.0, 340.0);
        let slots = [s1];

        // At 2.0x scale, y=64px is still inside the 76px titlebar (unscaled 38px would miss it).
        let over_scaled =
            resolve_tab_drop_slot_for_bar(point(px(150.0), px(64.0)), vp, &slots, false, scaled_tb);
        assert!(over_scaled.over_titlebar);
        assert_eq!(over_scaled.target_tab_id, Some(s1.tab_id));

        // Drag starting at y=60px inside the 2.0x titlebar tears off when pulled into the body.
        assert!(should_tear_off_tab_drag_for_bar(
            point(px(150.0), px(60.0)),
            point(px(180.0), px(220.0)),
            vp,
            false,
            scaled_tb,
        ));
        // Staying within the 2.0x titlebar band does not tear off.
        assert!(!should_tear_off_tab_drag_for_bar(
            point(px(150.0), px(60.0)),
            point(px(260.0), px(72.0)),
            vp,
            false,
            scaled_tb,
        ));
    }

    #[test]
    fn clamp_and_cascade_bounds_respect_work_area_and_wrap() {
        let work = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let clamped = clamp_window_bounds_to_work_area(
            point(px(1700.0), px(900.0)),
            size(px(1240.0), px(780.0)),
            work,
        );
        assert_eq!(f32::from(clamped.origin.x), 680.0);
        assert_eq!(f32::from(clamped.origin.y), 300.0);

        let def_size = size(px(DEFAULT_NEW_WINDOW_WIDTH), px(DEFAULT_NEW_WINDOW_HEIGHT));
        let src = Bounds::new(point(px(100.0), px(100.0)), size(px(1240.0), px(780.0)));
        let cascaded = compute_cascaded_bounds_with_default_size(src, false, work, def_size);
        assert_eq!(f32::from(cascaded.origin.x), 136.0);
        assert_eq!(f32::from(cascaded.origin.y), 136.0);

        let near_edge = Bounds::new(point(px(660.0), px(280.0)), size(px(1240.0), px(780.0)));
        let wrapped = compute_cascaded_bounds_with_default_size(near_edge, false, work, def_size);
        assert_eq!(f32::from(wrapped.origin.x), 36.0);
        assert_eq!(f32::from(wrapped.origin.y), 36.0);

        let from_max = compute_cascaded_bounds_with_default_size(work, true, work, def_size);
        assert_eq!(f32::from(from_max.size.width), DEFAULT_NEW_WINDOW_WIDTH);
        assert_eq!(f32::from(from_max.size.height), DEFAULT_NEW_WINDOW_HEIGHT);
        assert_eq!(f32::from(from_max.origin.x), 36.0);
        assert_eq!(f32::from(from_max.origin.y), 36.0);
    }

    #[test]
    fn hit_test_pane_split_zone_resolves_quadrants_multi_pane_hysteresis_and_guards() {
        let p_left = PaneId::new();
        let p_right = PaneId::new();
        let left_rect = PaneSlotRect {
            pane_id: p_left,
            left: 0.0,
            top: 40.0,
            right: 500.0,
            bottom: 640.0,
        };
        let right_rect = PaneSlotRect {
            pane_id: p_right,
            left: 506.0,
            top: 40.0,
            right: 1006.0,
            bottom: 640.0,
        };
        let panes = [left_rect, right_rect];

        // All 4 X-diagonal quadrants inside `left_rect` (w=500, h=600, center=(250, 340)):
        let left_hit =
            hit_test_pane_split_zone(point(px(60.0), px(340.0)), &panes, None, None, None)
                .expect("left zone");
        assert_eq!(left_hit.target_pane_id, p_left);
        assert_eq!(left_hit.side, SpatialDirection::Left);

        let right_hit =
            hit_test_pane_split_zone(point(px(440.0), px(340.0)), &panes, None, None, None)
                .expect("right zone");
        assert_eq!(right_hit.target_pane_id, p_left);
        assert_eq!(right_hit.side, SpatialDirection::Right);

        let top_hit =
            hit_test_pane_split_zone(point(px(250.0), px(90.0)), &panes, None, None, None)
                .expect("top zone");
        assert_eq!(top_hit.target_pane_id, p_left);
        assert_eq!(top_hit.side, SpatialDirection::Up);

        let bottom_hit =
            hit_test_pane_split_zone(point(px(250.0), px(590.0)), &panes, None, None, None)
                .expect("bottom zone");
        assert_eq!(bottom_hit.target_pane_id, p_left);
        assert_eq!(bottom_hit.side, SpatialDirection::Down);

        // Multi-pane disambiguation hits `right_rect`.
        let second_hit =
            hit_test_pane_split_zone(point(px(900.0), px(340.0)), &panes, None, None, None)
                .expect("right pane hit");
        assert_eq!(second_hit.target_pane_id, p_right);
        assert_eq!(second_hit.side, SpatialDirection::Right);

        // Excluded pane prevents self-split.
        assert_eq!(
            hit_test_pane_split_zone(point(px(60.0), px(340.0)), &panes, Some(p_left), None, None),
            None
        );

        // Out-of-bounds (titlebar or divider gap) returns None.
        assert_eq!(
            hit_test_pane_split_zone(point(px(250.0), px(18.0)), &panes, None, None, None),
            None
        );
        assert_eq!(
            hit_test_pane_split_zone(point(px(503.0), px(340.0)), &panes, None, None, None),
            None
        );

        // Diagonal hysteresis holds previous side within `0.02` margin near the 45° diagonal.
        // At u=0.205, v=0.200 -> d_top=0.200 vs d_left=0.205 (diff=0.005 < 0.02): stays Left.
        let near_diag = point(px(0.205 * 500.0), px(40.0 + 0.200 * 600.0));
        let held = hit_test_pane_split_zone(near_diag, &panes, None, Some(left_hit), None)
            .expect("hysteresis hit");
        assert_eq!(held.side, SpatialDirection::Left);

        // Moving decisively past hysteresis (`u=0.24, v=0.20`, diff=0.04 >= 0.02) switches to Up.
        let past_diag = point(px(0.24 * 500.0), px(40.0 + 0.20 * 600.0));
        let switched = hit_test_pane_split_zone(past_diag, &panes, None, Some(left_hit), None)
            .expect("switched hit");
        assert_eq!(switched.side, SpatialDirection::Up);

        // Titlebar forgiveness band suppresses split preview within 14px below top titlebar
        // when drag originated in titlebar, but allows drags originating in a sidebar.
        let vp = size(px(1200.0), px(700.0));
        let top_guard = TitlebarSplitGuard {
            origin_pos: point(px(120.0), px(18.0)),
            viewport_size: vp,
            titlebar_at_bottom: false,
            titlebar_height: 38.0,
        };
        assert_eq!(
            hit_test_pane_split_zone(
                point(px(250.0), px(48.0)),
                &panes,
                None,
                None,
                Some(top_guard)
            ),
            None
        );
        assert!(
            hit_test_pane_split_zone(
                point(px(250.0), px(60.0)),
                &panes,
                None,
                None,
                Some(top_guard)
            )
            .is_some()
        );

        let sidebar_guard = TitlebarSplitGuard {
            origin_pos: point(px(80.0), px(220.0)),
            viewport_size: vp,
            titlebar_at_bottom: false,
            titlebar_height: 38.0,
        };
        assert!(
            hit_test_pane_split_zone(
                point(px(250.0), px(44.0)),
                &panes,
                None,
                None,
                Some(sidebar_guard),
            )
            .is_some()
        );

        // Bottom titlebar forgiveness band suppresses split preview within 14px above bottom bar.
        let bottom_pane = [PaneSlotRect {
            pane_id: p_left,
            left: 0.0,
            top: 0.0,
            right: 1000.0,
            bottom: 662.0,
        }];
        let bottom_guard = TitlebarSplitGuard {
            origin_pos: point(px(120.0), px(684.0)),
            viewport_size: vp,
            titlebar_at_bottom: true,
            titlebar_height: 38.0,
        };
        assert_eq!(
            hit_test_pane_split_zone(
                point(px(250.0), px(655.0)),
                &bottom_pane,
                None,
                None,
                Some(bottom_guard),
            ),
            None
        );
        assert!(
            hit_test_pane_split_zone(
                point(px(250.0), px(640.0)),
                &bottom_pane,
                None,
                None,
                Some(bottom_guard),
            )
            .is_some()
        );
    }

    #[test]
    fn compute_split_preview_rects_covers_all_four_sides_and_clamps_tiny_panes() {
        let pane = PaneSlotRect {
            pane_id: PaneId::new(),
            left: 100.0,
            top: 50.0,
            right: 500.0,
            bottom: 350.0,
        };
        let left = compute_split_preview_rects(pane, SpatialDirection::Left);
        let right = compute_split_preview_rects(pane, SpatialDirection::Right);
        let up = compute_split_preview_rects(pane, SpatialDirection::Up);
        let down = compute_split_preview_rects(pane, SpatialDirection::Down);

        assert!(f32::from(left.card.origin.x) >= pane.left);
        assert!(f32::from(left.card.origin.x + left.card.size.width) <= 300.0);
        assert!(f32::from(right.card.origin.x) >= 300.0);
        assert!(f32::from(right.card.origin.x + right.card.size.width) <= pane.right);
        assert_eq!(left.seam, right.seam);

        assert!(f32::from(up.card.origin.y) >= pane.top);
        assert!(f32::from(up.card.origin.y + up.card.size.height) <= 200.0);
        assert!(f32::from(down.card.origin.y) >= 200.0);
        assert!(f32::from(down.card.origin.y + down.card.size.height) <= pane.bottom);
        assert_eq!(up.seam, down.seam);

        // Tiny pane never produces negative or zero dimensions.
        let tiny = PaneSlotRect {
            pane_id: PaneId::new(),
            left: 10.0,
            top: 10.0,
            right: 26.0,
            bottom: 26.0,
        };
        for side in [
            SpatialDirection::Left,
            SpatialDirection::Right,
            SpatialDirection::Up,
            SpatialDirection::Down,
        ] {
            let g = compute_split_preview_rects(tiny, side);
            assert!(f32::from(g.card.size.width) >= 4.0);
            assert!(f32::from(g.card.size.height) >= 4.0);
        }
    }

    #[test]
    fn pane_union_projection_titlebar_guard_and_outside_bounds_helpers() {
        let p1 = PaneId::new();
        let p2 = PaneId::new();
        let invalid = PaneSlotRect {
            pane_id: PaneId::new(),
            left: 50.0,
            top: 50.0,
            right: 50.5,
            bottom: 100.0,
        };
        let r1 = PaneSlotRect {
            pane_id: p1,
            left: 0.0,
            top: 40.0,
            right: 480.0,
            bottom: 640.0,
        };
        let r2 = PaneSlotRect {
            pane_id: p2,
            left: 486.0,
            top: 40.0,
            right: 960.0,
            bottom: 640.0,
        };

        assert_eq!(pane_slots_union_rect(&[]), None);
        assert_eq!(pane_slots_union_rect(&[invalid]), None);
        let union = pane_slots_union_rect(&[invalid, r1, r2]).expect("valid union rect");
        assert_eq!(union, (0.0, 40.0, 960.0, 640.0));
        assert!(point_in_rect(point(px(483.0), px(340.0)), union));
        assert!(!point_in_rect(point(px(483.0), px(20.0)), union));

        let mut split_layout = pawsh_core::LayoutNode::leaf(p1, pawsh_core::SessionId::new());
        assert!(split_layout.split_pane(
            p1,
            pawsh_core::SplitDirection::Horizontal,
            p2,
            pawsh_core::SessionId::new(),
        ));
        let projected = project_layout_pane_slots(&split_layout, union);
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].pane_id, p1);
        assert_eq!(projected[0].left, 0.0);
        assert_eq!(projected[0].right, 480.0);
        assert_eq!(projected[1].pane_id, p2);
        assert_eq!(projected[1].left, 480.0);
        assert_eq!(projected[1].right, 960.0);
        assert_eq!(
            project_layout_pane_slots(&split_layout, (10.0, 10.0, 10.5, 100.0)),
            [] as [PaneSlotRect; 0]
        );

        let vp = size(px(960.0), px(640.0));
        let guard = TitlebarSplitGuard {
            origin_pos: point(px(120.0), px(18.0)),
            viewport_size: vp,
            titlebar_at_bottom: false,
            titlebar_height: 38.0,
        };
        assert!(is_in_titlebar_split_guard(
            point(px(200.0), px(50.0)),
            guard
        ));
        assert!(!is_in_titlebar_split_guard(
            point(px(200.0), px(60.0)),
            guard
        ));

        assert!(!is_outside_window_bounds(point(px(400.0), px(300.0)), vp));
        assert!(is_outside_window_bounds(point(px(-10.0), px(300.0)), vp));
        assert!(is_outside_window_bounds(point(px(400.0), px(650.0)), vp));
    }
}
