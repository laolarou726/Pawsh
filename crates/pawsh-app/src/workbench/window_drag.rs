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
use pawsh_core::{TabId, WindowId};
use pawsh_plugin_api::{TabDragPayload, TabSlotRect};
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

/// Active tab/group drag tracked on the originating `PawshWorkbench` window.
#[derive(Clone, Debug)]
pub struct ActiveTabDragSession {
    pub payload: TabDragPayload,
    pub origin_pos: Point<Pixels>,
    pub last_pos: Point<Pixels>,
    pub last_target: Option<CrossWindowHit>,
    pub last_slot: Option<ResolvedTabDropSlot>,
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
    let mx = f32::from(current_pos.x);
    let my = f32::from(current_pos.y);
    let vw = f32::from(viewport_size.width);
    let vh = f32::from(viewport_size.height);
    let origin_y = f32::from(origin_pos.y);
    let tb_h = titlebar_height.max(1.0);

    let outside_window = mx < -TEAR_OFF_OUTSIDE_MARGIN_PX
        || mx > vw + TEAR_OFF_OUTSIDE_MARGIN_PX
        || my < -TEAR_OFF_OUTSIDE_MARGIN_PX
        || my > vh + TEAR_OFF_OUTSIDE_MARGIN_PX;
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
}
