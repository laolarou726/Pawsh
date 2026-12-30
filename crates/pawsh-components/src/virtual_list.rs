//! High-performance virtualized vertical list component (`VirtualList`) for GPUI 0.3.
//!
//! Designed for both uniform-height and variable-height (grouped / section-header) large lists
//! across Pawsh workbench overlays, sidebars, drawers, modals, and plugins:
//! - **Zero-Entity functional API**: works identically in `Entity<V>` views and stateless plugin
//!   `render_*` functions without requiring an `Entity` handle.
//! - **O(1) / O(log N) prepaint windowing**: only constructs, lays out, prepaints, and paints
//!   rows intersecting the visible viewport plus a configurable `overscan` margin. Off-screen
//!   elements are never built.
//! - **`f64` coordinate arithmetic**: avoids `f32` precision drift even on lists with 100,000+ rows.
//! - **Integrated `MotionPolicy`-aware smooth scrolling**: discrete mouse-wheel notches glide
//!   through [`pawsh_motion::SmoothScrollAxis`], precise trackpad/touch gestures pass through 1:1,
//!   and `LowEnd` / `Minimal` / `Off` / OS reduced-motion profiles snap immediately.
//! - **Exact `ScrollStrategy` programmatic scrolling**: supports `scroll_to_item`,
//!   `scroll_to_item_strict`, `scroll_to_top`, and `scroll_to_bottom` (including before the first
//!   frame) via [`VirtualScrollHandle`].
//! - **Automatic UI scaling**: accepts [`AbsoluteLength`] (`ui_rem(...)` or `px(...)`) for row
//!   heights and gaps, and automatically scales design-unit variable height tables with
//!   [`UiScale::from_window`].

use crate::scale::UiScale;
use gpui_kit::{
    AbsoluteLength, AnyElement, App, AvailableSpace, Bounds, ContentMask, DefiniteLength,
    DispatchPhase, Div, EdgesRefinement, Element, ElementId, FollowMode, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, InteractiveElement, Interactivity, IntoElement, LayoutId,
    Length, ListAlignment, ListOffset, ListSizingBehavior, ListState, ParentElement, Pixels, Point,
    ScrollEvent, ScrollHandle, ScrollSource, ScrollStrategy, SharedString, Size, Stateful,
    StatefulInteractiveElement, Style, StyleRefinement, Styled, Task, Window, div,
    list as gpui_list, point, px, relative, size,
};
use pawsh_motion::{
    MotionPolicy, SMOOTH_SCROLL_POS_EPSILON_PX, SMOOTH_SCROLL_VEL_EPSILON_PX, SmoothScrollAxis,
    schedule_frame_wake,
};
use smallvec::SmallVec;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

/// Default number of extra rows rendered above and below the visible viewport to prevent
/// blank edges during rapid wheel/trackpad scrolling.
pub const DEFAULT_VIRTUAL_OVERSCAN: usize = 3;

const EXTERNAL_SYNC_EPSILON_PX: f32 = 0.02;
const WHEEL_DELTA_EPSILON_PX: f32 = 1e-4;
const MIN_POSITIVE_ROW_HEIGHT_PX: f64 = 1.0;

/// Deferred programmatic scroll target queued on a [`VirtualScrollHandle`] and resolved
/// against the exact layout geometry during the next `prepaint`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeferredVirtualScroll {
    item_index: usize,
    strategy: ScrollStrategy,
    strict: bool,
}

#[derive(Clone, Debug, Default)]
struct VirtualScrollHandleState {
    deferred_scroll: Option<DeferredVirtualScroll>,
    deferred_scroll_to_bottom: bool,
    last_visible_range: Range<usize>,
    last_rendered_range: Range<usize>,
    last_item_count: usize,
    last_viewport_height: Pixels,
    last_content_height: Pixels,
}

/// Handle for observing and programmatically scrolling a [`VirtualList`].
///
/// Cheap to clone (`Rc`-backed) and safe to store inside views, plugin UI state structs,
/// or modal state structs. Backed by GPUI's [`ScrollHandle`].
#[derive(Clone, Debug)]
pub struct VirtualScrollHandle {
    state: Rc<RefCell<VirtualScrollHandleState>>,
    base_handle: ScrollHandle,
}

impl Default for VirtualScrollHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualScrollHandle {
    /// Creates a new handle initialized at scroll offset `(0, 0)`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(VirtualScrollHandleState::default())),
            base_handle: ScrollHandle::new(),
        }
    }

    /// Wraps an existing GPUI [`ScrollHandle`], sharing its live scroll offset.
    #[must_use]
    pub fn from_scroll_handle(base_handle: ScrollHandle) -> Self {
        Self {
            state: Rc::new(RefCell::new(VirtualScrollHandleState::default())),
            base_handle,
        }
    }

    /// Returns the underlying GPUI [`ScrollHandle`].
    #[inline]
    #[must_use]
    pub fn base_handle(&self) -> &ScrollHandle {
        &self.base_handle
    }

    /// Returns the current scroll offset (negative `y` means scrolled down).
    #[inline]
    #[must_use]
    pub fn offset(&self) -> Point<Pixels> {
        self.base_handle.offset()
    }

    /// Directly sets the scroll offset, cancelling any pending deferred scroll.
    pub fn set_offset(&self, offset: Point<Pixels>) {
        {
            let mut st = self.state.borrow_mut();
            st.deferred_scroll = None;
            st.deferred_scroll_to_bottom = false;
        }
        self.base_handle.set_offset(offset);
    }

    /// Returns the maximum positive scroll travel `(max_x, max_y)` measured on the last frame.
    #[inline]
    #[must_use]
    pub fn max_offset(&self) -> Point<Pixels> {
        self.base_handle.max_offset()
    }

    /// Returns the outer viewport bounds measured on the last frame.
    #[inline]
    #[must_use]
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.base_handle.bounds()
    }

    /// Scrolls so that `item_index` becomes visible according to `strategy` (non-strict: no-op
    /// if the item is already completely inside the viewport).
    pub fn scroll_to_item(&self, item_index: usize, strategy: ScrollStrategy) {
        let mut st = self.state.borrow_mut();
        st.deferred_scroll_to_bottom = false;
        st.deferred_scroll = Some(DeferredVirtualScroll {
            item_index,
            strategy,
            strict: false,
        });
    }

    /// Scrolls so that `item_index` aligns strictly to `strategy`, even if already visible.
    pub fn scroll_to_item_strict(&self, item_index: usize, strategy: ScrollStrategy) {
        let mut st = self.state.borrow_mut();
        st.deferred_scroll_to_bottom = false;
        st.deferred_scroll = Some(DeferredVirtualScroll {
            item_index,
            strategy,
            strict: true,
        });
    }

    /// Scrolls immediately to the top of the list (`y = 0`).
    pub fn scroll_to_top(&self) {
        self.set_offset(point(px(0.0), px(0.0)));
    }

    /// Scrolls to the bottom of the list on the next prepaint.
    pub fn scroll_to_bottom(&self) {
        let mut st = self.state.borrow_mut();
        st.deferred_scroll = None;
        st.deferred_scroll_to_bottom = true;
    }

    /// Returns the strictly visible item index range from the last prepaint (excluding overscan).
    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        self.state.borrow().last_visible_range.clone()
    }

    /// Returns the actually rendered item index range from the last prepaint (including overscan).
    #[must_use]
    pub fn rendered_range(&self) -> Range<usize> {
        self.state.borrow().last_rendered_range.clone()
    }

    /// Returns the item count observed on the last prepaint.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.state.borrow().last_item_count
    }

    /// Returns `true` when content height exceeds the viewport height.
    #[must_use]
    pub fn is_scrollable(&self) -> bool {
        let st = self.state.borrow();
        st.last_content_height > st.last_viewport_height
    }

    /// Returns `Some(true)` when scrolled to the bottom, `Some(false)` when more content lies
    /// below, or `None` if the list is not vertically scrollable.
    #[must_use]
    pub fn is_scrolled_to_end(&self) -> Option<bool> {
        let max_off = self.base_handle.max_offset();
        if max_off.y <= px(0.0) {
            return None;
        }
        let off = self.base_handle.offset();
        Some(-off.y >= max_off.y - px(0.5))
    }
}

/// Precomputed prefix-sum height table enabling O(log N) visibility lookup and O(1) index
/// geometry lookup for variable-height virtualized lists (e.g., grouped lists mixing section
/// headers, banners, dividers, and item rows).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrefixHeights {
    /// Starting `y` offset of each item in logical pixels (`offsets.len() == heights.len()`).
    offsets: Rc<[f64]>,
    /// Individual item heights in logical pixels (excluding inter-item gap).
    heights: Rc<[f32]>,
    gap_px: f64,
    total_height: f64,
}

impl PrefixHeights {
    /// Builds a prefix-sum table from per-item heights and inter-item `gap_px`.
    ///
    /// Non-finite or negative values are clamped cleanly to `0.0`.
    #[must_use]
    pub fn from_heights(raw_heights: &[f32], gap_px: f32) -> Self {
        let gap = if gap_px.is_finite() && gap_px > 0.0 {
            f64::from(gap_px)
        } else {
            0.0
        };
        let count = raw_heights.len();
        if count == 0 {
            return Self {
                offsets: Rc::from([]),
                heights: Rc::from([]),
                gap_px: gap,
                total_height: 0.0,
            };
        }

        let mut offsets = Vec::with_capacity(count);
        let mut heights = Vec::with_capacity(count);
        let mut cursor = 0.0_f64;

        for (ix, &raw_h) in raw_heights.iter().enumerate() {
            let h = if raw_h.is_finite() && raw_h > 0.0 {
                raw_h
            } else {
                0.0
            };
            offsets.push(cursor);
            heights.push(h);
            cursor += f64::from(h);
            if ix + 1 < count {
                cursor += gap;
            }
        }

        Self {
            offsets: Rc::from(offsets),
            heights: Rc::from(heights),
            gap_px: gap,
            total_height: cursor,
        }
    }

    /// Builds a prefix-sum table scaling each design-unit height by `scale_factor`.
    #[must_use]
    pub fn from_scaled_heights(design_heights: &[f32], scale_factor: f32, gap_px: f32) -> Self {
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let gap = if gap_px.is_finite() && gap_px > 0.0 {
            f64::from(gap_px)
        } else {
            0.0
        };
        let count = design_heights.len();
        if count == 0 {
            return Self {
                offsets: Rc::from([]),
                heights: Rc::from([]),
                gap_px: gap,
                total_height: 0.0,
            };
        }

        let mut offsets = Vec::with_capacity(count);
        let mut heights = Vec::with_capacity(count);
        let mut cursor = 0.0_f64;

        for (ix, &raw_h) in design_heights.iter().enumerate() {
            let h = if raw_h.is_finite() && raw_h > 0.0 {
                raw_h * scale
            } else {
                0.0
            };
            offsets.push(cursor);
            heights.push(h);
            cursor += f64::from(h);
            if ix + 1 < count {
                cursor += gap;
            }
        }

        Self {
            offsets: Rc::from(offsets),
            heights: Rc::from(heights),
            gap_px: gap,
            total_height: cursor,
        }
    }

    /// Number of items represented.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.heights.len()
    }

    /// Returns `true` when empty.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// Total content height including inter-item gaps.
    #[inline]
    #[must_use]
    pub const fn total_height(&self) -> f64 {
        self.total_height
    }

    /// Inter-item gap in pixels.
    #[inline]
    #[must_use]
    pub const fn gap_px(&self) -> f64 {
        self.gap_px
    }

    /// Returns `(top_y, height)` for item `ix`, or `None` if out of bounds.
    #[inline]
    #[must_use]
    pub fn item_span(&self, ix: usize) -> Option<(f64, f64)> {
        let top = *self.offsets.get(ix)?;
        let height = f64::from(*self.heights.get(ix)?);
        Some((top, height))
    }

    /// Computes the `(visible_range, rendered_range_with_overscan)` intersecting
    /// `[scroll_top, scroll_top + viewport_h]` in O(log N) time using binary search.
    #[must_use]
    pub fn compute_ranges(
        &self,
        scroll_top: f64,
        viewport_h: f64,
        overscan: usize,
    ) -> (Range<usize>, Range<usize>) {
        let count = self.heights.len();
        if count == 0 || !viewport_h.is_finite() || viewport_h <= 0.0 {
            return (0..0, 0..0);
        }
        let vp_start = if scroll_top.is_finite() {
            scroll_top.max(0.0)
        } else {
            0.0
        };
        let vp_end = vp_start + viewport_h;

        // First item whose bottom edge (`offset + height`) extends strictly past `vp_start`.
        let visible_start =
            binary_search_first_ending_after(&self.offsets, &self.heights, vp_start);
        // First item whose top edge starts at or past `vp_end`.
        let visible_end = self.offsets.partition_point(|&top| top < vp_end);

        let vis_start = visible_start.min(count);
        let vis_end = visible_end.clamp(vis_start, count);
        let render_start = vis_start.saturating_sub(overscan);
        let render_end = vis_end.saturating_add(overscan).min(count);

        (vis_start..vis_end, render_start..render_end)
    }
}

#[inline]
fn binary_search_first_ending_after(offsets: &[f64], heights: &[f32], edge: f64) -> usize {
    let mut lo = 0usize;
    let mut hi = offsets.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if offsets[mid] + f64::from(heights[mid]) <= edge {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Computes `(visible_range, rendered_range_with_overscan)` for a uniform-height virtual list
/// in O(1) time using `f64` arithmetic.
#[must_use]
pub fn compute_uniform_ranges(
    item_count: usize,
    item_height_px: f64,
    gap_px: f64,
    scroll_top: f64,
    viewport_h: f64,
    overscan: usize,
) -> (Range<usize>, Range<usize>) {
    if item_count == 0
        || !item_height_px.is_finite()
        || item_height_px <= 0.0
        || !viewport_h.is_finite()
        || viewport_h <= 0.0
    {
        return (0..0, 0..0);
    }
    let gap = if gap_px.is_finite() && gap_px > 0.0 {
        gap_px
    } else {
        0.0
    };
    let stride = item_height_px + gap;
    let vp_start = if scroll_top.is_finite() {
        scroll_top.max(0.0)
    } else {
        0.0
    };
    let vp_end = vp_start + viewport_h;

    // An item `i` occupies `[i * stride, i * stride + item_height_px]`.
    // It is visible iff `i * stride + item_height_px > vp_start` AND `i * stride < vp_end`.
    let raw_start = if vp_start <= item_height_px {
        0.0
    } else {
        ((vp_start - item_height_px) / stride).floor() + 1.0
    };
    let raw_end = (vp_end / stride).ceil();

    let vis_start = f64_to_usize_clamped(raw_start, item_count);
    let vis_end = f64_to_usize_clamped(raw_end, item_count).max(vis_start);

    let render_start = vis_start.saturating_sub(overscan);
    let render_end = vis_end.saturating_add(overscan).min(item_count);
    (vis_start..vis_end, render_start..render_end)
}

/// Computes total content height for `item_count` uniform items with `gap_px` between items.
#[inline]
#[must_use]
pub fn compute_uniform_total_height(item_count: usize, item_height_px: f64, gap_px: f64) -> f64 {
    if item_count == 0 || !item_height_px.is_finite() || item_height_px <= 0.0 {
        return 0.0;
    }
    let gap = if gap_px.is_finite() && gap_px > 0.0 {
        gap_px
    } else {
        0.0
    };
    let n = item_count as f64;
    let gaps = (item_count - 1) as f64;
    n * item_height_px + gaps * gap
}

/// Computes the next positive `scroll_top` (`>= 0.0`) needed to bring an item at
/// `[item_top, item_top + item_height]` into view according to `strategy` and `strict`.
#[must_use]
pub fn compute_scroll_target_top(
    item_top: f64,
    item_height: f64,
    current_scroll_top: f64,
    viewport_h: f64,
    content_h: f64,
    strategy: ScrollStrategy,
    strict: bool,
) -> f64 {
    let max_scroll = (content_h - viewport_h).max(0.0);
    let cur = if current_scroll_top.is_finite() {
        current_scroll_top.clamp(0.0, max_scroll)
    } else {
        0.0
    };
    if !viewport_h.is_finite() || viewport_h <= 0.0 || max_scroll <= 0.0 {
        return 0.0;
    }

    let item_bottom = item_top + item_height.max(0.0);
    let is_above = item_top < cur;
    let is_below = item_bottom > cur + viewport_h;

    if !strict && !is_above && !is_below {
        return cur;
    }

    let effective_strategy = match strategy {
        ScrollStrategy::Nearest => {
            if is_above {
                ScrollStrategy::Top
            } else if is_below {
                ScrollStrategy::Bottom
            } else {
                return cur;
            }
        }
        other => other,
    };

    let target = match effective_strategy {
        ScrollStrategy::Top => item_top,
        ScrollStrategy::Center => (item_top + item_height * 0.5) - viewport_h * 0.5,
        ScrollStrategy::Bottom => item_bottom - viewport_h,
        ScrollStrategy::Nearest => cur,
    };
    target.clamp(0.0, max_scroll)
}

#[inline]
fn f64_to_usize_clamped(v: f64, upper: usize) -> usize {
    if !v.is_finite() || v <= 0.0 {
        return 0;
    }
    let upper_f = upper as f64;
    if v >= upper_f {
        return upper;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "v is finite and bounded in [0.0, upper as f64]"
    )]
    {
        v as usize
    }
}

#[inline]
fn f64_to_f32_px(v: f64) -> Pixels {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "GPUI Pixels wraps f32; caller passes bounded layout/scroll coordinates"
    )]
    {
        px(v as f32)
    }
}

enum VirtualRowSizing {
    /// Fixed uniform row height expressed as [`AbsoluteLength`] (`ui_rem(...)` or `px(...)`).
    UniformFixed(AbsoluteLength),
    /// Uniform row height inferred by measuring `item_to_measure_index` (like `gpui::uniform_list`).
    UniformMeasured { item_to_measure_index: usize },
    /// Per-item heights in 100%-scale design pixels (scaled by [`UiScale::from_window`]).
    VariableDesign(Rc<[f32]>),
    /// Per-item heights already in logical pixels.
    VariablePixels(Rc<[f32]>),
    /// Precomputed [`PrefixHeights`] in logical pixels (O(1) reuse across frames).
    VariablePrefix(Rc<PrefixHeights>),
}

enum ResolvedRowGeometry {
    Uniform {
        item_count: usize,
        item_height_px: f64,
        gap_px: f64,
        total_height: f64,
    },
    Variable(Rc<PrefixHeights>),
}

impl ResolvedRowGeometry {
    #[inline]
    fn item_count(&self) -> usize {
        match self {
            Self::Uniform { item_count, .. } => *item_count,
            Self::Variable(p) => p.len(),
        }
    }

    #[inline]
    fn total_height(&self) -> f64 {
        match self {
            Self::Uniform { total_height, .. } => *total_height,
            Self::Variable(p) => p.total_height(),
        }
    }

    #[inline]
    fn item_span(&self, ix: usize) -> Option<(f64, f64)> {
        match self {
            Self::Uniform {
                item_count,
                item_height_px,
                gap_px,
                ..
            } => {
                if ix >= *item_count {
                    return None;
                }
                let top = (ix as f64) * (*item_height_px + *gap_px);
                Some((top, *item_height_px))
            }
            Self::Variable(p) => p.item_span(ix),
        }
    }

    fn compute_ranges(
        &self,
        scroll_top: f64,
        viewport_h: f64,
        overscan: usize,
    ) -> (Range<usize>, Range<usize>) {
        match self {
            Self::Uniform {
                item_count,
                item_height_px,
                gap_px,
                ..
            } => compute_uniform_ranges(
                *item_count,
                *item_height_px,
                *gap_px,
                scroll_top,
                viewport_h,
                overscan,
            ),
            Self::Variable(p) => p.compute_ranges(scroll_top, viewport_h, overscan),
        }
    }
}

struct VirtualScrollRuntime {
    handle: ScrollHandle,
    displayed_y: f32,
    axis_y: SmoothScrollAxis,
    last_step_at: Instant,
    wake: Option<(Instant, Task<()>)>,
}

impl VirtualScrollRuntime {
    fn new(handle: ScrollHandle, now: Instant) -> Self {
        let y = f32::from(handle.offset().y);
        Self {
            handle,
            displayed_y: y,
            axis_y: SmoothScrollAxis::new(y),
            last_step_at: now,
            wake: None,
        }
    }

    fn sync_y(&mut self, y: f32) {
        self.displayed_y = y;
        self.axis_y.snap(y);
        self.wake = None;
    }

    #[inline]
    const fn is_animating(&self) -> bool {
        self.axis_y.animating
    }
}

type RenderRangeFn =
    dyn for<'a> Fn(Range<usize>, &'a mut Window, &'a mut App) -> SmallVec<AnyElement, 32>;

/// Frame state carried from `request_layout` -> `prepaint` -> `paint`.
pub struct VirtualListFrameState {
    items: SmallVec<AnyElement, 32>,
    runtime: Rc<RefCell<VirtualScrollRuntime>>,
    policy: MotionPolicy,
    resolved_uniform_height: Option<f64>,
}

/// High-performance virtualized vertical list element with integrated smooth scrolling,
/// uniform or variable row heights, and zero-Entity functional rendering.
pub struct VirtualList {
    id: ElementId,
    item_count: usize,
    sizing: VirtualRowSizing,
    gap: AbsoluteLength,
    overscan: usize,
    sizing_behavior: ListSizingBehavior,
    render_items: Box<RenderRangeFn>,
    base: Option<Stateful<Div>>,
    scroll_handle: Option<VirtualScrollHandle>,
    policy: Option<MotionPolicy>,
}

impl VirtualList {
    /// Creates a fixed-height uniform virtual list with zero per-frame measurement overhead.
    ///
    /// `item_height` accepts either `ui_rem(...)` (scales with UI scale) or `px(...)`.
    #[track_caller]
    pub fn uniform<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        item_height: impl Into<AbsoluteLength>,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::build(
            id,
            item_count,
            VirtualRowSizing::UniformFixed(item_height.into()),
            render_range,
        )
    }

    /// Creates a fixed-height uniform virtual list with an ergonomic per-index callback.
    #[track_caller]
    pub fn uniform_item<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        item_height: impl Into<AbsoluteLength>,
        render_item: impl 'static + Fn(usize, &mut Window, &mut App) -> R,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::uniform(id, item_count, item_height, move |range, window, cx| {
            range.map(|ix| render_item(ix, window, cx)).collect()
        })
    }

    /// Creates a uniform virtual list that measures item 0 (or `item_to_measure_index`) to
    /// determine exact rendered row height automatically.
    #[track_caller]
    pub fn uniform_measured<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::build(
            id,
            item_count,
            VirtualRowSizing::UniformMeasured {
                item_to_measure_index: 0,
            },
            render_range,
        )
    }

    /// Ergonomic per-index variant of [`Self::uniform_measured`].
    #[track_caller]
    pub fn uniform_measured_item<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        render_item: impl 'static + Fn(usize, &mut Window, &mut App) -> R,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::uniform_measured(id, item_count, move |range, window, cx| {
            range.map(|ix| render_item(ix, window, cx)).collect()
        })
    }

    /// Creates a variable-height virtual list where `design_heights` are specified in 100%-scale
    /// design pixels (automatically scaled with [`UiScale::from_window`], matching `ui_rem`).
    #[track_caller]
    pub fn variable<R>(
        id: impl Into<ElementId>,
        design_heights: impl Into<Rc<[f32]>>,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self
    where
        R: IntoElement,
    {
        let heights: Rc<[f32]> = design_heights.into();
        let count = heights.len();
        Self::build(
            id,
            count,
            VirtualRowSizing::VariableDesign(heights),
            render_range,
        )
    }

    /// Ergonomic per-index variant of [`Self::variable`].
    #[track_caller]
    pub fn variable_item<R>(
        id: impl Into<ElementId>,
        design_heights: impl Into<Rc<[f32]>>,
        render_item: impl 'static + Fn(usize, &mut Window, &mut App) -> R,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::variable(id, design_heights, move |range, window, cx| {
            range.map(|ix| render_item(ix, window, cx)).collect()
        })
    }

    /// Creates a variable-height virtual list backed by a precomputed [`PrefixHeights`] table
    /// in logical pixels for O(log N) prepaint with zero per-frame prefix rebuild.
    #[track_caller]
    pub fn variable_prefix<R>(
        id: impl Into<ElementId>,
        prefix: Rc<PrefixHeights>,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self
    where
        R: IntoElement,
    {
        let count = prefix.len();
        Self::build(
            id,
            count,
            VirtualRowSizing::VariablePrefix(prefix),
            render_range,
        )
    }

    /// Ergonomic per-index variant of [`Self::variable_prefix`].
    #[track_caller]
    pub fn variable_prefix_item<R>(
        id: impl Into<ElementId>,
        prefix: Rc<PrefixHeights>,
        render_item: impl 'static + Fn(usize, &mut Window, &mut App) -> R,
    ) -> Self
    where
        R: IntoElement,
    {
        Self::variable_prefix(id, prefix, move |range, window, cx| {
            range.map(|ix| render_item(ix, window, cx)).collect()
        })
    }

    fn build<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        sizing: VirtualRowSizing,
        render_range: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<R>,
    ) -> Self
    where
        R: IntoElement,
    {
        let id = id.into();

        let wrapped = move |range: Range<usize>, window: &mut Window, cx: &mut App| {
            render_range(range, window, cx)
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect()
        };

        Self {
            id: id.clone(),
            item_count,
            sizing,
            gap: AbsoluteLength::Pixels(px(0.0)),
            overscan: DEFAULT_VIRTUAL_OVERSCAN,
            sizing_behavior: ListSizingBehavior::Auto,
            render_items: Box::new(wrapped),
            base: Some(div().id(id).overflow_y_scroll()),
            scroll_handle: None,
            policy: None,
        }
    }

    /// Sets the vertical spacing between adjacent rows (`ui_rem(...)` or `px(...)`).
    #[must_use]
    pub fn row_gap(mut self, gap: impl Into<AbsoluteLength>) -> Self {
        self.gap = gap.into();
        self
    }

    /// Sets how many extra rows above and below the viewport are rendered (default: 3).
    #[inline]
    #[must_use]
    pub const fn overscan(mut self, overscan: usize) -> Self {
        self.overscan = overscan;
        self
    }

    /// Sets layout sizing behavior:
    /// - `ListSizingBehavior::Auto` (default): fills parent (`flex_1().min_h(px(0.))` or fixed `h(...)`).
    /// - `ListSizingBehavior::Infer`: shrink-wraps up to `max_h(...)` when item count is small.
    #[inline]
    #[must_use]
    pub const fn sizing_behavior(mut self, behavior: ListSizingBehavior) -> Self {
        self.sizing_behavior = behavior;
        self
    }

    /// Marks variable heights passed to [`Self::variable`] / [`Self::variable_item`] as already
    /// expressed in logical pixels (skips multiplying by [`UiScale::from_window`]).
    #[must_use]
    pub fn heights_in_pixels(mut self) -> Self {
        if let VirtualRowSizing::VariableDesign(heights) = self.sizing {
            self.sizing = VirtualRowSizing::VariablePixels(heights);
        }
        self
    }

    /// Selects which item index [`Self::uniform_measured`] renders when measuring row height.
    #[must_use]
    pub fn item_to_measure_index(mut self, index: usize) -> Self {
        if let VirtualRowSizing::UniformMeasured {
            item_to_measure_index,
        } = &mut self.sizing
        {
            *item_to_measure_index = index;
        }
        self
    }

    /// Binds an explicit [`VirtualScrollHandle`] for programmatic scrolling and inspection.
    #[must_use]
    pub fn track_scroll(mut self, handle: &VirtualScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }

    /// Optionally binds a [`VirtualScrollHandle`].
    #[must_use]
    pub fn track_scroll_opt(mut self, handle: Option<&VirtualScrollHandle>) -> Self {
        self.scroll_handle = handle.cloned();
        self
    }

    /// Overrides the [`MotionPolicy`] used for smooth wheel scrolling (defaults to `MotionPolicy::from_cx(cx)`).
    #[inline]
    #[must_use]
    pub const fn motion(mut self, policy: MotionPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    fn measure_sample_item(
        &self,
        index: usize,
        width: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Size<Pixels> {
        if self.item_count == 0 {
            return Size::default();
        }
        let ix = index.min(self.item_count - 1);
        let mut items = (self.render_items)(ix..ix + 1, window, cx);
        let Some(mut item) = items.pop() else {
            return Size::default();
        };
        let available = size(
            width.map_or(AvailableSpace::MinContent, AvailableSpace::Definite),
            AvailableSpace::MinContent,
        );
        item.layout_as_root(available, window, cx)
    }

    fn resolve_geometry(
        &self,
        cached_uniform_height: Option<f64>,
        width_hint: Option<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> ResolvedRowGeometry {
        let rem_size = window.rem_size();
        let gap_px = f64::from(f32::from(self.gap.to_pixels(rem_size))).max(0.0);

        match &self.sizing {
            VirtualRowSizing::UniformFixed(len) => {
                let h =
                    f64::from(f32::from(len.to_pixels(rem_size))).max(MIN_POSITIVE_ROW_HEIGHT_PX);
                let total = compute_uniform_total_height(self.item_count, h, gap_px);
                ResolvedRowGeometry::Uniform {
                    item_count: self.item_count,
                    item_height_px: h,
                    gap_px,
                    total_height: total,
                }
            }
            VirtualRowSizing::UniformMeasured {
                item_to_measure_index,
            } => {
                let h = if let Some(cached) = cached_uniform_height {
                    cached
                } else if self.item_count == 0 {
                    0.0
                } else {
                    let measured =
                        self.measure_sample_item(*item_to_measure_index, width_hint, window, cx);
                    f64::from(f32::from(measured.height)).max(MIN_POSITIVE_ROW_HEIGHT_PX)
                };
                let total = compute_uniform_total_height(self.item_count, h, gap_px);
                ResolvedRowGeometry::Uniform {
                    item_count: self.item_count,
                    item_height_px: h,
                    gap_px,
                    total_height: total,
                }
            }
            VirtualRowSizing::VariableDesign(design_heights) => {
                let scale = UiScale::from_window(window).factor();
                let gap_f32 = f32::from(self.gap.to_pixels(rem_size)).max(0.0);
                ResolvedRowGeometry::Variable(Rc::new(PrefixHeights::from_scaled_heights(
                    design_heights,
                    scale,
                    gap_f32,
                )))
            }
            VirtualRowSizing::VariablePixels(pixel_heights) => {
                let gap_f32 = f32::from(self.gap.to_pixels(rem_size)).max(0.0);
                ResolvedRowGeometry::Variable(Rc::new(PrefixHeights::from_heights(
                    pixel_heights,
                    gap_f32,
                )))
            }
            VirtualRowSizing::VariablePrefix(prefix) => {
                ResolvedRowGeometry::Variable(Rc::clone(prefix))
            }
        }
    }
}

impl Styled for VirtualList {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base
            .as_mut()
            .expect("VirtualList base container present")
            .style()
    }
}

impl InteractiveElement for VirtualList {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base
            .as_mut()
            .expect("VirtualList base container present")
            .interactivity()
    }
}

impl Element for VirtualList {
    type RequestLayoutState = VirtualListFrameState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("VirtualList always has an ElementId");
        let now = cx.background_executor().now();
        let policy = self.policy.unwrap_or_else(|| MotionPolicy::from_cx(cx));
        let ext_base = self.scroll_handle.as_ref().map(|h| h.base_handle.clone());

        // Store smooth-scroll runtime keyed by `TypeId::of::<Rc<RefCell<VirtualScrollRuntime>>>()`
        // (distinct from GPUI's internal `InteractiveElementState`).
        let runtime = window.with_element_state(
            global_id,
            |state: Option<Rc<RefCell<VirtualScrollRuntime>>>, _window| {
                let rt = state.unwrap_or_else(|| {
                    let handle = ext_base.clone().unwrap_or_default();
                    Rc::new(RefCell::new(VirtualScrollRuntime::new(handle, now)))
                });
                if let Some(ext) = &ext_base {
                    let mut borrow = rt.borrow_mut();
                    let ext_y = f32::from(ext.offset().y);
                    borrow.handle = ext.clone();
                    if (ext_y - borrow.displayed_y).abs() > EXTERNAL_SYNC_EPSILON_PX {
                        borrow.sync_y(ext_y);
                    }
                }
                (Rc::clone(&rt), rt)
            },
        );

        let handle_for_interactivity = runtime.borrow().handle.clone();
        if let Some(base) = self.base.take() {
            self.base = Some(base.track_scroll(&handle_for_interactivity));
        }

        let mut resolved_uniform_height = None;
        let layout_id = match self.sizing_behavior {
            ListSizingBehavior::Infer => {
                let geometry = self.resolve_geometry(None, None, window, cx);
                if let ResolvedRowGeometry::Uniform { item_height_px, .. } = &geometry {
                    resolved_uniform_height = Some(*item_height_px);
                }
                let raw_desired_height = f64_to_f32_px(geometry.total_height());
                let item_count = self.item_count;
                let rem_size = window.rem_size();
                self.base
                    .as_mut()
                    .expect("VirtualList base container present")
                    .interactivity()
                    .request_layout(
                        Some(global_id),
                        inspector_id,
                        window,
                        cx,
                        |style, window, _cx| {
                            let desired_height =
                                clamp_inferred_content_height(raw_desired_height, &style, rem_size);
                            window.with_text_style(style.text_style().cloned(), |window| {
                                window.request_keyed_measured_layout(
                                    style,
                                    (desired_height, item_count),
                                    move |known_dimensions, available_space, _window, _cx| {
                                        let width =
                                            known_dimensions.width.unwrap_or(match available_space
                                                .width
                                            {
                                                AvailableSpace::Definite(w) => w,
                                                AvailableSpace::MinContent
                                                | AvailableSpace::MaxContent => px(0.0),
                                            });
                                        let height = match available_space.height {
                                            AvailableSpace::Definite(h) => desired_height.min(h),
                                            AvailableSpace::MinContent
                                            | AvailableSpace::MaxContent => desired_height,
                                        };
                                        size(width, height)
                                    },
                                )
                            })
                        },
                    )
            }
            ListSizingBehavior::Auto => self
                .base
                .as_mut()
                .expect("VirtualList base container present")
                .interactivity()
                .request_layout(
                    Some(global_id),
                    inspector_id,
                    window,
                    cx,
                    |style, window, cx| {
                        window.with_text_style(style.text_style().cloned(), |window| {
                            window.request_layout(style, None, cx)
                        })
                    },
                ),
        };

        (
            layout_id,
            VirtualListFrameState {
                items: SmallVec::new(),
                runtime,
                policy,
                resolved_uniform_height,
            },
        )
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame_state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let now = cx.background_executor().now();
        let smooth_enabled = frame_state.policy.allows_smooth_scrolling() && !cx.reduce_motion();

        let style = self
            .base
            .as_mut()
            .expect("VirtualList base container present")
            .interactivity()
            .compute_style(global_id, None, window, cx);
        let rem_size = window.rem_size();
        let border = style.border_widths.to_pixels(rem_size);
        let padding = style
            .padding
            .to_pixels(bounds.size.into(), rem_size)
            .map(|edge| window.pixel_snap(*edge));

        let clip_bounds = Bounds::from_corners(
            bounds.origin + point(border.left, border.top),
            bounds.bottom_right() - point(border.right, border.bottom),
        );
        let padded_bounds = Bounds::from_corners(
            bounds.origin + point(border.left + padding.left, border.top + padding.top),
            bounds.bottom_right()
                - point(border.right + padding.right, border.bottom + padding.bottom),
        );
        let viewport_w = padded_bounds.size.width.max(px(0.0));
        let viewport_h = padded_bounds.size.height.max(px(0.0));

        // Measure sample item using definite viewport width when `UniformMeasured` didn't already
        // measure during `request_layout` (or re-measure with definite width if needed).
        let cached_h = match self.sizing {
            VirtualRowSizing::UniformMeasured { .. } => None,
            _ => frame_state.resolved_uniform_height,
        };
        let geometry = self.resolve_geometry(cached_h, Some(viewport_w), window, cx);
        let total_height_f64 = geometry.total_height();
        let total_height_px = f64_to_f32_px(total_height_f64);

        // Include border thickness in `content_size` so `Interactivity`'s
        // `padded_content_size - bounds.size` equals `total_height - padded_bounds.size.height`
        // exactly even when the list has a border.
        let content_size = Size {
            width: viewport_w + border.left + border.right,
            height: total_height_px + border.top + border.bottom,
        };

        let max_scroll_y_f32 = f32::from((total_height_px - viewport_h).max(px(0.0)));
        let min_y = -max_scroll_y_f32;

        // Step A: advance smooth-scroll animation (or sync external `set_offset` changes).
        let expected_before_interactivity = {
            let mut rt = frame_state.runtime.borrow_mut();
            let handle_y = f32::from(rt.handle.offset().y);
            if (handle_y - rt.displayed_y).abs() > EXTERNAL_SYNC_EPSILON_PX {
                rt.sync_y(handle_y);
            }

            if !smooth_enabled {
                if rt.is_animating() {
                    let target_y = rt.axis_y.target.clamp(min_y, 0.0);
                    rt.sync_y(target_y);
                    rt.handle.set_offset(point(px(0.0), px(target_y)));
                }
            } else if rt.is_animating() {
                let dt = now.saturating_duration_since(rt.last_step_at).as_secs_f32();
                rt.last_step_at = now;
                let _ = rt.axis_y.step(
                    dt,
                    &frame_state.policy,
                    min_y,
                    0.0,
                    SMOOTH_SCROLL_POS_EPSILON_PX,
                    SMOOTH_SCROLL_VEL_EPSILON_PX,
                );
                let next_y = rt.axis_y.current;
                rt.displayed_y = next_y;
                rt.handle.set_offset(point(px(0.0), px(next_y)));
            }
            rt.displayed_y
        };

        // Drain deferred programmatic scroll request from handle (if attached).
        let (deferred_scroll, deferred_bottom) =
            self.scroll_handle.as_ref().map_or((None, false), |h| {
                let mut st = h.state.borrow_mut();
                (
                    st.deferred_scroll.take(),
                    std::mem::take(&mut st.deferred_scroll_to_bottom),
                )
            });

        let item_count = geometry.item_count();
        let overscan = self.overscan;
        let active_scroll_handle = frame_state.runtime.borrow().handle.clone();
        let handle_state_for_update = self.scroll_handle.as_ref().map(|h| Rc::clone(&h.state));

        let mut base = self
            .base
            .take()
            .expect("VirtualList base container present");
        let hitbox = base.interactivity().prepaint(
            global_id,
            inspector_id,
            bounds,
            content_size,
            window,
            cx,
            |_style, mut scroll_offset, hitbox, window, cx| {
                let viewport_h_f64 = f64::from(f32::from(viewport_h));

                // Apply deferred `scroll_to_bottom` or `scroll_to_item` BEFORE computing visible range
                // so the very first frame lands on the exact target with zero 1-frame flash.
                if item_count > 0 {
                    let max_scroll_f64 = (total_height_f64 - viewport_h_f64).max(0.0);
                    if deferred_bottom {
                        let next_y = f64_to_f32_px(-max_scroll_f64);
                        scroll_offset.y = next_y;
                        active_scroll_handle.set_offset(scroll_offset);
                    } else if let Some(req) = deferred_scroll {
                        let clamped_ix = req.item_index.min(item_count - 1);
                        if let Some((item_top, item_h)) = geometry.item_span(clamped_ix) {
                            let cur_top = f64::from(-f32::from(scroll_offset.y)).max(0.0);
                            let target_top = compute_scroll_target_top(
                                item_top,
                                item_h,
                                cur_top,
                                viewport_h_f64,
                                total_height_f64,
                                req.strategy,
                                req.strict,
                            );
                            let next_y = f64_to_f32_px(-target_top);
                            scroll_offset.y = next_y;
                            active_scroll_handle.set_offset(scroll_offset);
                        }
                    }
                }

                let scroll_top_f64 = f64::from(-f32::from(scroll_offset.y)).max(0.0);
                let (visible_range, rendered_range) =
                    geometry.compute_ranges(scroll_top_f64, viewport_h_f64, overscan);

                if let Some(st_rc) = &handle_state_for_update {
                    let mut st = st_rc.borrow_mut();
                    st.last_visible_range = visible_range;
                    st.last_rendered_range = rendered_range.clone();
                    st.last_item_count = item_count;
                    st.last_viewport_height = viewport_h;
                    st.last_content_height = total_height_px;
                }

                if !rendered_range.is_empty() {
                    let elements = (self.render_items)(rendered_range.clone(), window, cx);
                    let mask = ContentMask {
                        bounds: clip_bounds,
                    };
                    window.with_content_mask(Some(mask), |window| {
                        for (mut item, ix) in elements.into_iter().zip(rendered_range.clone()) {
                            let Some((item_top, item_h)) = geometry.item_span(ix) else {
                                continue;
                            };
                            let rel_y = item_top - scroll_top_f64;
                            let origin =
                                padded_bounds.origin + point(px(0.0), f64_to_f32_px(rel_y));
                            let available = size(
                                AvailableSpace::Definite(viewport_w),
                                AvailableSpace::Definite(f64_to_f32_px(item_h)),
                            );
                            item.layout_as_root(available, window, cx);
                            item.prepaint_at(origin, window, cx);
                            frame_state.items.push(item);
                        }
                    });
                }

                hitbox
            },
        );
        self.base = Some(base);

        // Step C: reconcile smooth-scroll axis against post-prepaint offset (handles `scroll_to_item`,
        // `scroll_to_bottom`, resize clamps, and item count shrinks).
        {
            let mut rt = frame_state.runtime.borrow_mut();
            let post_y = f32::from(rt.handle.offset().y);
            let expected_clamped = expected_before_interactivity.clamp(min_y, 0.0);
            if (post_y - expected_clamped).abs() > EXTERNAL_SYNC_EPSILON_PX {
                rt.sync_y(post_y);
            } else {
                rt.displayed_y = post_y;
                rt.axis_y.clamp_range(
                    min_y,
                    0.0,
                    SMOOTH_SCROLL_POS_EPSILON_PX,
                    SMOOTH_SCROLL_VEL_EPSILON_PX,
                );
                if !rt.is_animating() {
                    rt.wake = None;
                }
            }
            if rt.is_animating() {
                schedule_frame_wake(&mut rt.wake, &frame_state.policy, now, window, cx);
            }
        }

        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame_state: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_view = window.current_view();
        let rt_for_event = Rc::clone(&frame_state.runtime);
        let policy = frame_state.policy;

        // Register BEFORE `self.interactivity.paint(...)` so in GPUI's LIFO Bubble phase:
        // 1. `Interactivity`'s built-in `paint_scroll_listener` adds raw scroll delta to `scroll_offset`.
        // 2. This listener runs immediately afterward to clamp or feed `SmoothScrollAxis`.
        window.on_mouse_event(move |event: &ScrollEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut rt = rt_for_event.borrow_mut();
            let mutated_y = f32::from(rt.handle.offset().y);
            let displayed_y = rt.displayed_y;
            let raw_dy = mutated_y - displayed_y;
            if raw_dy.abs() <= WHEEL_DELTA_EPSILON_PX {
                return;
            }

            let max_y = f32::from(rt.handle.max_offset().y).max(0.0);
            let min_y = -max_y;
            let smooth_enabled = policy.allows_smooth_scrolling() && !cx.reduce_motion();
            let is_precise = event.delta.precise() || event.source == ScrollSource::Touch;

            if !smooth_enabled || is_precise {
                let clamped_y = mutated_y.clamp(min_y, 0.0);
                let moved = (clamped_y - displayed_y).abs() > WHEEL_DELTA_EPSILON_PX;
                rt.handle.set_offset(point(px(0.0), px(clamped_y)));
                rt.sync_y(clamped_y);
                if moved {
                    cx.stop_propagation();
                    cx.notify(current_view);
                }
                return;
            }

            // Discrete mouse wheel with smooth scrolling: undo instant jump and target spring.
            rt.handle.set_offset(point(px(0.0), px(displayed_y)));
            if !rt.is_animating() {
                rt.last_step_at = cx.background_executor().now();
                rt.axis_y.snap(displayed_y);
            }
            let active = rt.axis_y.add_wheel_delta(
                raw_dy,
                min_y,
                0.0,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );
            if active {
                cx.stop_propagation();
                cx.notify(current_view);
            }
        });

        self.base
            .as_mut()
            .expect("VirtualList base container present")
            .interactivity()
            .paint(
                global_id,
                inspector_id,
                bounds,
                hitbox.as_ref(),
                window,
                cx,
                |_, window, cx| {
                    for item in &mut frame_state.items {
                        item.paint(window, cx);
                    }
                },
            );
    }
}

/// Helper converting an element's `ElementId` into a stable child `ElementId` for virtual list rows.
#[inline]
#[must_use]
pub fn virtual_row_id(prefix: &'static str, index: usize) -> ElementId {
    ElementId::NamedInteger(SharedString::new_static(prefix), index as u64)
}

/// Default overdraw band (in design pixels scaled via `ui_rem`) for [`DynamicList`].
pub const DEFAULT_DYNAMIC_LIST_OVERDRAW_PX: f32 = 220.0;

/// Line height (logical pixels) used by upstream `gpui::List` when converting `ScrollDelta::Lines`
/// wheel events to pixel deltas.
const DYNAMIC_LIST_LINE_HEIGHT_PX: f32 = 20.0;

/// Threshold within the bottom edge where `gpui::ListState::set_offset_from_scrollbar` snaps
/// back into `FollowMode::Tail`.
const DYNAMIC_LIST_TAIL_LATCH_PX: f32 = 1.0;

/// Virtual headroom added when `gpui::List` still has unmeasured off-screen items beyond its
/// current `overdraw` window so fast wheel flicks are not prematurely truncated before `List`
/// lazily measures upcoming items on subsequent animation frames.
const DYNAMIC_LIST_UNMEASURED_HEADROOM_PX: f32 = 10_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct DynamicListScrollBounds {
    cur_top: f32,
    max_scroll: f32,
    room_up: f32,
    room_down: f32,
}

/// Computes `(cur_scroll_top_px, max_scroll_px)` for a GPUI [`ListState`] including vertical
/// content insets (`padding + border`), handling both [`ListAlignment::Top`] and
/// [`ListAlignment::Bottom`] / [`FollowMode::Tail`] cleanly.
#[must_use]
pub fn compute_dynamic_list_scroll_bounds(
    item_count: usize,
    logical_item_ix: usize,
    max_no_pad_px: f32,
    raw_scroll_y_px: f32,
    viewport_h_px: f32,
    last_item_bottom_rel_top_px: Option<f32>,
    insets_y_px: f32,
) -> (f32, f32) {
    if item_count == 0 || !viewport_h_px.is_finite() || viewport_h_px <= 0.0 {
        return (0.0, 0.0);
    }
    let insets = if insets_y_px.is_finite() && insets_y_px > 0.0 {
        insets_y_px
    } else {
        0.0
    };
    let max_no_pad = if max_no_pad_px.is_finite() && max_no_pad_px > 0.0 {
        max_no_pad_px
    } else {
        0.0
    };
    let raw_top = if raw_scroll_y_px.is_finite() {
        (-raw_scroll_y_px).max(0.0)
    } else {
        0.0
    };

    let max_scroll = if max_no_pad > 0.0 {
        max_no_pad + insets
    } else if let Some(last_bottom_rel) = last_item_bottom_rel_top_px {
        if last_bottom_rel.is_finite() {
            // When `items_height <= viewport_h`, all items are measured & visible;
            // `last_bottom_rel + raw_top` equals `items.summary().height` exactly.
            let items_h = (last_bottom_rel + raw_top).max(0.0);
            (items_h + insets - viewport_h_px).max(0.0)
        } else {
            0.0
        }
    } else {
        0.0
    };

    if max_scroll <= 0.0 {
        return (0.0, 0.0);
    }

    let cur_top = if logical_item_ix >= item_count {
        max_scroll
    } else {
        raw_top.clamp(0.0, max_scroll)
    };
    (cur_top, max_scroll)
}

fn measure_list_scroll_bounds(list_state: &ListState, insets_y_px: f32) -> DynamicListScrollBounds {
    let item_count = list_state.item_count();
    let viewport = list_state.viewport_bounds();
    let viewport_h = f32::from(viewport.size.height);
    let max_no_pad = f32::from(list_state.max_offset_for_scrollbar().y);
    let raw_y = f32::from(list_state.scroll_px_offset_for_scrollbar().y);
    let logical_ix = list_state.logical_scroll_top().item_ix;
    let last_bounds = if item_count > 0 {
        list_state.bounds_for_item(item_count - 1)
    } else {
        None
    };
    let last_bottom_rel = if max_no_pad <= 0.0 {
        last_bounds.map(|b| f32::from(b.bottom() - viewport.top()))
    } else {
        None
    };
    let (cur_top, max_scroll) = compute_dynamic_list_scroll_bounds(
        item_count,
        logical_ix,
        max_no_pad,
        raw_y,
        viewport_h,
        last_bottom_rel,
        insets_y_px,
    );

    if max_scroll <= 0.0 {
        return DynamicListScrollBounds {
            cur_top: 0.0,
            max_scroll: 0.0,
            room_up: 0.0,
            room_down: 0.0,
        };
    }

    let has_unknown_heights = list_state.is_scrolled_to_end().is_none();
    let has_unmeasured_above =
        has_unknown_heights && logical_ix > 0 && list_state.bounds_for_item(0).is_none();
    let has_unmeasured_below =
        has_unknown_heights && logical_ix < item_count && last_bounds.is_none();

    let room_up = if has_unmeasured_above {
        cur_top + DYNAMIC_LIST_UNMEASURED_HEADROOM_PX
    } else {
        cur_top
    };
    let base_room_down = (max_scroll - cur_top).max(0.0);
    let room_down = if has_unmeasured_below {
        base_room_down + DYNAMIC_LIST_UNMEASURED_HEADROOM_PX
    } else {
        base_room_down
    };

    DynamicListScrollBounds {
        cur_top,
        max_scroll,
        room_up,
        room_down,
    }
}

/// Clamps an inferred `VirtualList` content height against definite absolute `height`, `max_h`,
/// and `min_h` styles (accounting for vertical padding and border insets).
///
/// Taffy 0.16 discards `min_size` / `max_size` / `size` when measuring leaf nodes in
/// `SizingMode::ContentSize` (which flexbox uses for `determine_flex_base_size`). Without this
/// clamp, a `ListSizingBehavior::Infer` + `max_h(...)` list directly inside a `flex_col` card,
/// popover, or modal reports its full unclamped `total_height()` as `flex_basis`, stretching the
/// outer container with phantom blank space beneath siblings such as a footer.
fn clamp_inferred_content_height(raw_content_h: Pixels, style: &Style, rem_size: Pixels) -> Pixels {
    let abs_len = |len: Length| -> Option<Pixels> {
        match len {
            Length::Definite(DefiniteLength::Absolute(abs)) => Some(abs.to_pixels(rem_size)),
            Length::Definite(DefiniteLength::Fraction(_)) | Length::Auto => None,
        }
    };
    let abs_pad = |len: DefiniteLength| -> Pixels {
        match len {
            DefiniteLength::Absolute(abs) => abs.to_pixels(rem_size),
            DefiniteLength::Fraction(_) => px(0.0),
        }
    };

    let insets_y = (abs_pad(style.padding.top)
        + abs_pad(style.padding.bottom)
        + style.border_widths.top.to_pixels(rem_size)
        + style.border_widths.bottom.to_pixels(rem_size))
    .max(px(0.0));

    let mut content_h = match abs_len(style.size.height) {
        Some(fixed_h) => (fixed_h - insets_y).max(px(0.0)),
        None => raw_content_h.max(px(0.0)),
    };
    if let Some(max_h) = abs_len(style.max_size.height) {
        content_h = content_h.min((max_h - insets_y).max(px(0.0)));
    }
    if let Some(min_h) = abs_len(style.min_size.height) {
        content_h = content_h.max((min_h - insets_y).max(px(0.0)));
    }
    content_h
}

/// Splits a `DynamicList` style into an outer non-scrolling `Display::Block` wrapper and an inner
/// `gpui::List` style when `ListSizingBehavior::Infer` is active.
///
/// Taffy's block layout measures in-flow children with `SizingMode::InherentSize` (honoring
/// `max_h`), preventing `gpui::List`'s unclamped leaf measure from inflating `flex_basis` inside
/// parent `flex_col` modals/popovers/cards.
fn split_dynamic_list_infer_styles(style: &StyleRefinement) -> (StyleRefinement, StyleRefinement) {
    let mut outer = StyleRefinement {
        visibility: style.visibility,
        position: style.position,
        inset: style.inset.clone(),
        margin: style.margin.clone(),
        align_self: style.align_self,
        flex_basis: style.flex_basis,
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        grid_location: style.grid_location.clone(),
        ..StyleRefinement::default()
    };
    outer.size.width = style.size.width;
    outer.min_size.width = style.min_size.width;
    outer.max_size.width = style.max_size.width;
    outer.size.height = style.size.height;
    outer.min_size.height = style.min_size.height;
    outer.max_size.height = style.max_size.height;

    let mut inner = style.clone();
    inner.position = None;
    inner.inset = EdgesRefinement::default();
    inner.margin = EdgesRefinement::default();
    inner.align_self = None;
    inner.flex_basis = None;
    inner.flex_grow = None;
    inner.flex_shrink = None;
    inner.grid_location = None;
    if style.size.width.is_some() {
        inner.size.width = Some(relative(1.0).into());
    }
    inner.min_size.width = None;
    inner.max_size.width = None;
    (outer, inner)
}

fn vertical_content_insets_px(
    style: &StyleRefinement,
    viewport_h: Pixels,
    rem_size: Pixels,
) -> f32 {
    let pad_top = style
        .padding
        .top
        .map_or(px(0.0), |l| l.to_pixels(viewport_h.into(), rem_size));
    let pad_bottom = style
        .padding
        .bottom
        .map_or(px(0.0), |l| l.to_pixels(viewport_h.into(), rem_size));
    let border_top = style
        .border_widths
        .top
        .map_or(px(0.0), |l| l.to_pixels(rem_size));
    let border_bottom = style
        .border_widths
        .bottom
        .map_or(px(0.0), |l| l.to_pixels(rem_size));
    f32::from(pad_top + pad_bottom + border_top + border_bottom).max(0.0)
}

struct DynamicScrollRuntime {
    list_state: ListState,
    axis_y: SmoothScrollAxis,
    /// Residual upward delta carried across frames if an initial tiny step on ultra-high-refresh
    /// displays stays inside `ListState`'s 1px `FollowMode::Tail` latch band.
    carry_dy: f32,
    last_step_at: Instant,
    wake: Option<(Instant, Task<()>)>,
    displayed_offset: ListOffset,
    displayed_y: f32,
    insets_y: f32,
    initialized: bool,
}

impl DynamicScrollRuntime {
    fn new(list_state: ListState, now: Instant) -> Self {
        let displayed_offset = list_state.logical_scroll_top();
        Self {
            list_state,
            axis_y: SmoothScrollAxis::new(0.0),
            carry_dy: 0.0,
            last_step_at: now,
            wake: None,
            displayed_offset,
            displayed_y: 0.0,
            insets_y: 0.0,
            initialized: false,
        }
    }

    fn stop_animating(&mut self) {
        self.axis_y.snap(0.0);
        self.carry_dy = 0.0;
        self.wake = None;
    }

    fn reset_runtime(&mut self, list_state: ListState) {
        self.displayed_offset = list_state.logical_scroll_top();
        self.list_state = list_state;
        self.stop_animating();
        self.displayed_y = 0.0;
        self.initialized = false;
    }
}

struct DynamicListRuntime {
    state: ListState,
    scroll: Rc<RefCell<DynamicScrollRuntime>>,
    item_count: usize,
    alignment: ListAlignment,
    follow_mode: FollowMode,
    reset_key: u64,
    layout_key: u64,
    tail_key: Option<u64>,
    last_rem_size: Pixels,
}

#[doc(hidden)]
pub struct DynamicListFrameState {
    child: AnyElement,
    scroll: Rc<RefCell<DynamicScrollRuntime>>,
    policy: MotionPolicy,
    style: StyleRefinement,
}

type DynamicRenderItemFn = dyn FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static;

/// Reusable zero-Entity GPUI 0.3 dynamically-measured virtual list backed by GPUI's native
/// [`gpui_kit::list`] and [`gpui_kit::ListState`].
///
/// Designed for large scrollable lists whose items have **variable or unknown wrapped heights**
/// (e.g., AI chat Markdown timelines, multi-section sidebars with nested trees, snippet cards,
/// container/pod cards, grouped cheatsheets) where callers do not hold a GPUI `Entity<V>`:
/// - Persists its [`ListState`] automatically in GPUI element state keyed by `ElementId`.
/// - Renders and measures ONLY visible rows plus an overdraw margin (`O(visible)` per frame).
/// - **Integrated `MotionPolicy`-aware smooth scrolling**: discrete mouse-wheel notches glide
///   through [`pawsh_motion::SmoothScrollAxis`], precise trackpad/touch gestures pass through 1:1,
///   and `LowEnd` / `Minimal` / `Off` / OS reduced-motion profiles snap immediately.
/// - Preserves scroll position across structural changes (expand/collapse/append/stream updates)
///   and automatically remeasures when UI scale (`window.rem_size()`) changes.
/// - Supports [`ListAlignment::Bottom`] and [`FollowMode::Tail`] for chat/log timelines.
pub struct DynamicList {
    id: ElementId,
    item_count: usize,
    alignment: ListAlignment,
    overdraw: AbsoluteLength,
    estimated_item_height: Option<AbsoluteLength>,
    follow_mode: FollowMode,
    sizing_behavior: ListSizingBehavior,
    reset_key: u64,
    layout_key: u64,
    append_only: bool,
    tail_key: Option<u64>,
    external_state: Option<ListState>,
    policy: Option<MotionPolicy>,
    render_item: Option<Box<DynamicRenderItemFn>>,
    style: StyleRefinement,
}

impl DynamicList {
    /// Creates a top-aligned dynamically-measured virtual list.
    pub fn new<R>(
        id: impl Into<ElementId>,
        item_count: usize,
        mut render_item: impl FnMut(usize, &mut Window, &mut App) -> R + 'static,
    ) -> Self
    where
        R: IntoElement,
    {
        Self {
            id: id.into(),
            item_count,
            alignment: ListAlignment::Top,
            overdraw: crate::scale::ui_rem(DEFAULT_DYNAMIC_LIST_OVERDRAW_PX).into(),
            estimated_item_height: None,
            follow_mode: FollowMode::Normal,
            sizing_behavior: ListSizingBehavior::Auto,
            reset_key: 0,
            layout_key: 0,
            append_only: false,
            tail_key: None,
            external_state: None,
            policy: None,
            render_item: Some(Box::new(move |ix, window, cx| {
                render_item(ix, window, cx).into_any_element()
            })),
            style: StyleRefinement::default(),
        }
    }

    /// Sets vertical alignment (`Top` for standard lists, `Bottom` for chat timelines).
    #[must_use]
    pub const fn alignment(mut self, alignment: ListAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    /// Sets the overdraw margin rendered above/below the viewport.
    #[must_use]
    pub fn overdraw(mut self, overdraw: impl Into<AbsoluteLength>) -> Self {
        self.overdraw = overdraw.into();
        self
    }

    /// Provides an estimated row height hint for unmeasured items so scrollbar sizing and
    /// `ListSizingBehavior::Infer` shrink-wrapping remain accurate from frame 1.
    #[must_use]
    pub fn estimated_item_height(mut self, height: impl Into<AbsoluteLength>) -> Self {
        self.estimated_item_height = Some(height.into());
        self
    }

    /// Configures automatic tail-following (`FollowMode::Tail` for streaming chat/logs).
    #[must_use]
    pub const fn follow_mode(mut self, mode: FollowMode) -> Self {
        self.follow_mode = mode;
        self
    }

    /// Configures sizing behavior (`Auto` fills flex space, `Infer` shrink-wraps up to `max_h`).
    #[must_use]
    pub const fn sizing_behavior(mut self, behavior: ListSizingBehavior) -> Self {
        self.sizing_behavior = behavior;
        self
    }

    /// Resets scroll position and cached measurements whenever `key` changes (e.g., conversation
    /// switched or search filter query changed).
    #[must_use]
    pub const fn reset_key(mut self, key: u64) -> Self {
        self.reset_key = key;
        self
    }

    /// Triggers height remeasurement (preserving scroll position) whenever `key` changes
    /// (e.g., an item expanded/collapsed or content layout changed while count stayed the same).
    #[must_use]
    pub const fn layout_key(mut self, key: u64) -> Self {
        self.layout_key = key;
        self
    }

    /// When enabled, growing `item_count` appends new tail slots via `splice` without
    /// invalidating earlier measured items (ideal for chat histories and append-only logs).
    #[must_use]
    pub const fn append_only(mut self, append_only: bool) -> Self {
        self.append_only = append_only;
        self
    }

    /// Triggers targeted remeasurement of only the last item whenever `key` changes (ideal for
    /// live-streaming AI responses).
    #[must_use]
    pub const fn tail_key(mut self, key: u64) -> Self {
        self.tail_key = Some(key);
        self
    }

    /// Attaches an externally owned [`ListState`] so callers can programmatically inspect or
    /// scroll the list (`scroll_to_reveal_item`, `scroll_to_end`, etc.).
    #[must_use]
    pub fn with_state(mut self, state: ListState) -> Self {
        self.external_state = Some(state);
        self
    }

    /// Overrides the [`MotionPolicy`] used for smooth wheel scrolling (defaults to `MotionPolicy::from_cx(cx)`).
    #[inline]
    #[must_use]
    pub const fn motion(mut self, policy: MotionPolicy) -> Self {
        self.policy = Some(policy);
        self
    }
}

impl Styled for DynamicList {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for DynamicList {
    type RequestLayoutState = DynamicListFrameState;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("DynamicList always provides an ElementId");
        let now = cx.background_executor().now();
        let policy = self.policy.unwrap_or_else(|| MotionPolicy::from_cx(cx));
        let rem_size = window.rem_size();
        let overdraw_px = self.overdraw.to_pixels(rem_size).max(px(0.0));
        let est_px = self
            .estimated_item_height
            .map(|len| len.to_pixels(rem_size))
            .filter(|&h| h > px(0.0));

        let item_count = self.item_count;
        let alignment = self.alignment;
        let follow_mode = self.follow_mode;
        let reset_key = self.reset_key;
        let layout_key = self.layout_key;
        let append_only = self.append_only;
        let tail_key = self.tail_key;
        let external_state = self.external_state.clone();

        let (state, scroll) =
            window.with_element_state::<DynamicListRuntime, _>(global_id, |prev, _| {
                let Some(mut rt) = prev else {
                    let state = if let Some(ext) = external_state {
                        if ext.item_count() != item_count {
                            if let Some(h) = est_px {
                                ext.reset_with_uniform_height(item_count, h);
                            } else {
                                ext.reset(item_count);
                            }
                        }
                        ext
                    } else {
                        let base = ListState::new(item_count, alignment, overdraw_px);
                        match est_px {
                            Some(h) => base.with_uniform_item_height(h),
                            None => base,
                        }
                    };
                    if follow_mode != FollowMode::Normal {
                        state.set_follow_mode(follow_mode);
                    }
                    let scroll =
                        Rc::new(RefCell::new(DynamicScrollRuntime::new(state.clone(), now)));
                    let rt = DynamicListRuntime {
                        state: state.clone(),
                        scroll: Rc::clone(&scroll),
                        item_count,
                        alignment,
                        follow_mode,
                        reset_key,
                        layout_key,
                        tail_key,
                        last_rem_size: rem_size,
                    };
                    return ((state, scroll), rt);
                };

                if let Some(ext) = external_state {
                    rt.state = ext;
                }

                let mut should_reset_scroll = false;

                if reset_key != rt.reset_key || alignment != rt.alignment {
                    if alignment != rt.alignment {
                        let base = ListState::new(item_count, alignment, overdraw_px);
                        rt.state = match est_px {
                            Some(h) => base.with_uniform_item_height(h),
                            None => base,
                        };
                    } else if let Some(h) = est_px {
                        rt.state.reset_with_uniform_height(item_count, h);
                    } else {
                        rt.state.reset(item_count);
                    }
                    rt.state.set_follow_mode(follow_mode);
                    should_reset_scroll = true;
                } else {
                    if follow_mode != rt.follow_mode {
                        rt.state.set_follow_mode(follow_mode);
                    }

                    let current_count = rt.state.item_count();
                    let needs_full_remeasure = layout_key != rt.layout_key
                        || (f32::from(rem_size) - f32::from(rt.last_rem_size)).abs() > 0.05;

                    if item_count != current_count {
                        if item_count == 0 {
                            rt.state.reset(0);
                            should_reset_scroll = true;
                        } else if current_count == 0 {
                            if let Some(h) = est_px {
                                rt.state.reset_with_uniform_height(item_count, h);
                            } else {
                                rt.state.reset(item_count);
                            }
                            if follow_mode != FollowMode::Normal {
                                rt.state.set_follow_mode(follow_mode);
                            }
                            should_reset_scroll = true;
                        } else if append_only && item_count > current_count {
                            rt.state
                                .splice(current_count..current_count, item_count - current_count);
                            if needs_full_remeasure {
                                rt.state.remeasure();
                            } else if tail_key != rt.tail_key {
                                rt.state.remeasure_items(current_count - 1..current_count);
                            }
                        } else if item_count > current_count {
                            rt.state
                                .splice(current_count..current_count, item_count - current_count);
                            rt.state.remeasure();
                        } else {
                            rt.state.splice(item_count..current_count, 0);
                            rt.state.remeasure();
                        }
                    } else if needs_full_remeasure {
                        rt.state.remeasure();
                    } else if tail_key != rt.tail_key && item_count > 0 {
                        rt.state.remeasure_items(item_count - 1..item_count);
                    }
                }

                {
                    let mut scroll_rt = rt.scroll.borrow_mut();
                    if should_reset_scroll {
                        scroll_rt.reset_runtime(rt.state.clone());
                    } else {
                        scroll_rt.list_state = rt.state.clone();
                    }
                }

                rt.item_count = item_count;
                rt.alignment = alignment;
                rt.follow_mode = follow_mode;
                rt.reset_key = reset_key;
                rt.layout_key = layout_key;
                rt.tail_key = tail_key;
                rt.last_rem_size = rem_size;

                let out = (rt.state.clone(), Rc::clone(&rt.scroll));
                (out, rt)
            });

        let render_item = self
            .render_item
            .take()
            .unwrap_or_else(|| Box::new(|_, _, _| div().into_any_element()));
        let mut inner = gpui_list(state, render_item).with_sizing_behavior(self.sizing_behavior);
        let mut child = if self.sizing_behavior == ListSizingBehavior::Infer {
            let (outer_style, inner_style) = split_dynamic_list_infer_styles(&self.style);
            *inner.style() = inner_style;
            let mut wrapper = div();
            *wrapper.style() = outer_style;
            wrapper.child(inner).into_any_element()
        } else {
            *inner.style() = self.style.clone();
            inner.into_any_element()
        };
        let layout_id = child.request_layout(window, cx);
        (
            layout_id,
            DynamicListFrameState {
                child,
                scroll,
                policy,
                style: self.style.clone(),
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        frame_state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let now = cx.background_executor().now();
        let smooth_enabled = frame_state.policy.allows_smooth_scrolling() && !cx.reduce_motion();
        let insets_y =
            vertical_content_insets_px(&frame_state.style, bounds.size.height, window.rem_size());

        // Step A: detect external `ListState` mutations (scrollbar drag / programmatic scroll)
        // or advance in-flight smooth wheel animation BEFORE `gpui::List` prepaints visible rows.
        {
            let mut rt = frame_state.scroll.borrow_mut();
            rt.insets_y = insets_y;

            if rt.initialized {
                let current_offset = rt.list_state.logical_scroll_top();
                let dragging = rt.list_state.is_scrollbar_dragging();

                if dragging || current_offset != rt.displayed_offset {
                    rt.stop_animating();
                } else if !smooth_enabled {
                    if rt.axis_y.animating {
                        let rem = (rt.axis_y.target - rt.axis_y.current) + rt.carry_dy;
                        let sb = measure_list_scroll_bounds(&rt.list_state, rt.insets_y);
                        let next_top = (sb.cur_top - rem).clamp(0.0, sb.max_scroll);
                        rt.list_state
                            .set_offset_from_scrollbar(point(px(0.0), px(-next_top)));
                        rt.stop_animating();
                    }
                } else if rt.axis_y.animating {
                    let sb = measure_list_scroll_bounds(&rt.list_state, rt.insets_y);
                    let min_bound = rt.axis_y.current - sb.room_down;
                    let max_bound = rt.axis_y.current + sb.room_up;

                    let dt = now.saturating_duration_since(rt.last_step_at).as_secs_f32();
                    rt.last_step_at = now;
                    let prev = rt.axis_y.current;
                    let still_animating = rt.axis_y.step(
                        dt,
                        &frame_state.policy,
                        min_bound,
                        max_bound,
                        SMOOTH_SCROLL_POS_EPSILON_PX,
                        SMOOTH_SCROLL_VEL_EPSILON_PX,
                    );
                    let step_dy = (rt.axis_y.current - prev) + rt.carry_dy;
                    rt.carry_dy = 0.0;

                    if step_dy.abs() > WHEEL_DELTA_EPSILON_PX {
                        let next_top = (sb.cur_top - step_dy).clamp(0.0, sb.max_scroll);
                        if rt.list_state.is_following_tail()
                            && step_dy > 0.0
                            && sb.max_scroll > DYNAMIC_LIST_TAIL_LATCH_PX
                            && next_top >= sb.max_scroll - DYNAMIC_LIST_TAIL_LATCH_PX
                            && still_animating
                        {
                            rt.carry_dy = step_dy;
                        } else {
                            rt.list_state
                                .set_offset_from_scrollbar(point(px(0.0), px(-next_top)));
                        }
                    }

                    if !still_animating {
                        rt.stop_animating();
                    }
                }
            }
        }

        // Step B: insert a non-occluding hitbox matching `List` bounds and let `gpui::List`
        // measure/prepaint visible rows and apply clamps/autoscroll.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        frame_state.child.prepaint(window, cx);

        // Step C: reconcile displayed state against post-prepaint geometry and schedule next
        // animation frame only while actively gliding (zero idle wakeups once settled).
        {
            let mut rt = frame_state.scroll.borrow_mut();
            let sb = measure_list_scroll_bounds(&rt.list_state, rt.insets_y);
            rt.displayed_offset = rt.list_state.logical_scroll_top();
            rt.displayed_y = -sb.cur_top;
            rt.initialized = true;

            let cur_axis = rt.axis_y.current;
            rt.axis_y.clamp_range(
                cur_axis - sb.room_down,
                cur_axis + sb.room_up,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );

            if rt.axis_y.animating {
                schedule_frame_wake(&mut rt.wake, &frame_state.policy, now, window, cx);
            } else {
                rt.stop_animating();
            }
        }

        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        frame_state: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_view = window.current_view();
        let scroll_for_event = Rc::clone(&frame_state.scroll);
        let policy = frame_state.policy;
        let hitbox_id = hitbox.id;

        // Register BEFORE `frame_state.child.paint(...)` so in GPUI's LIFO Bubble phase:
        // 1. Nested child scrollables inside list items run first (and can stop propagation).
        // 2. Inner `gpui::List`'s scroll listener runs next (mutating `list_state`).
        // 3. This listener runs immediately afterward to intercept discrete wheel jumps or
        //    allow edge-chaining when pinned at top/bottom.
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox_id.should_handle_scroll(window) {
                return;
            }

            let raw_dy = f32::from(event.delta.pixel_delta(px(DYNAMIC_LIST_LINE_HEIGHT_PX)).y);
            if raw_dy.abs() <= WHEEL_DELTA_EPSILON_PX {
                return;
            }

            let mut rt = scroll_for_event.borrow_mut();
            if !rt.initialized {
                return;
            }

            let smooth_enabled = policy.allows_smooth_scrolling() && !cx.reduce_motion();
            let is_precise = event.delta.precise() || event.source == ScrollSource::Touch;

            if !smooth_enabled || is_precise || rt.list_state.is_scrollbar_dragging() {
                // `gpui::List`'s own listener already applied the exact 1:1 scroll delta.
                let sb = measure_list_scroll_bounds(&rt.list_state, rt.insets_y);
                let post_y = -sb.cur_top;
                let post_offset = rt.list_state.logical_scroll_top();
                let moved = (post_y - rt.displayed_y).abs() > WHEEL_DELTA_EPSILON_PX
                    || post_offset != rt.displayed_offset;
                rt.stop_animating();
                rt.displayed_y = post_y;
                rt.displayed_offset = post_offset;
                if moved {
                    cx.stop_propagation();
                    cx.notify(current_view);
                }
                return;
            }

            // Discrete mouse wheel with smooth scrolling enabled: undo `gpui::List`'s instant
            // jump back to the currently displayed visual position and feed this event's
            // incremental delta into `SmoothScrollAxis`.
            let prev_y = rt.displayed_y;
            let prev_offset = rt.displayed_offset;
            let was_tail = prev_offset.item_ix >= rt.list_state.item_count();
            if was_tail {
                rt.list_state
                    .set_offset_from_scrollbar(point(px(0.0), px(prev_y)));
            } else {
                rt.list_state.scroll_to(prev_offset);
            }

            let sb = measure_list_scroll_bounds(&rt.list_state, rt.insets_y);

            if !rt.axis_y.animating {
                rt.last_step_at = cx.background_executor().now();
                rt.axis_y.snap(0.0);
                rt.carry_dy = 0.0;
            }

            let min_bound = rt.axis_y.current - sb.room_down;
            let max_bound = rt.axis_y.current + sb.room_up;
            let active = rt.axis_y.add_wheel_delta(
                raw_dy,
                min_bound,
                max_bound,
                SMOOTH_SCROLL_POS_EPSILON_PX,
                SMOOTH_SCROLL_VEL_EPSILON_PX,
            );

            if active {
                cx.stop_propagation();
                cx.notify(current_view);
            }
        });

        frame_state.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Context, InputEvent, Render, ScrollDelta, TestAppContext, div, prelude::*, size,
    };
    use std::cell::Cell;
    use std::time::Duration;

    #[test]
    fn uniform_range_math_handles_empty_boundaries_and_10k_items() {
        // Empty list
        assert_eq!(
            compute_uniform_ranges(0, 32.0, 4.0, 0.0, 300.0, 3),
            (0..0, 0..0)
        );
        // Top of 10,000-item list (row 32px + gap 4px = 36px stride; 360px viewport = 10 items)
        let (vis, ren) = compute_uniform_ranges(10_000, 32.0, 4.0, 0.0, 360.0, 2);
        assert_eq!(vis, 0..10);
        assert_eq!(ren, 0..12);

        // Middle of 10,000-item list (`scroll_top = 5000 * 36.0 = 180_000.0`)
        let (vis_mid, ren_mid) = compute_uniform_ranges(10_000, 32.0, 4.0, 180_000.0, 360.0, 3);
        assert_eq!(vis_mid, 5000..5010);
        assert_eq!(ren_mid, 4997..5013);
        assert!(ren_mid.len() <= 16, "must stay O(visible + 2*overscan)");

        // Bottom of 10,000-item list
        let total_h = compute_uniform_total_height(10_000, 32.0, 4.0);
        let max_scroll = total_h - 360.0;
        let (vis_end, ren_end) = compute_uniform_ranges(10_000, 32.0, 4.0, max_scroll, 360.0, 3);
        assert_eq!(vis_end.end, 10_000);
        assert_eq!(ren_end.end, 10_000);
        assert!(vis_end.len() <= 11);
        assert!(ren_end.len() <= 14);
    }

    #[test]
    fn prefix_heights_binary_search_matches_linear_scan_for_heterogeneous_10k_list() {
        // Mix of 24px headers, 44px rows, and 68px cards across 10,000 items.
        let heights: Vec<f32> = (0..10_000)
            .map(|i| match i % 10 {
                0 => 24.0,
                5 => 68.0,
                _ => 44.0,
            })
            .collect();
        let prefix = PrefixHeights::from_heights(&heights, 4.0);
        assert_eq!(prefix.len(), 10_000);

        // Verify multiple scroll positions against brute-force intersection.
        let vp_h = 400.0;
        for &scroll_top in &[
            0.0,
            15.0,
            24.0,
            26.0,
            5_000.0,
            123_456.5,
            (prefix.total_height() - vp_h).max(0.0),
        ] {
            let (vis, ren) = prefix.compute_ranges(scroll_top, vp_h, 2);
            let vp_end = scroll_top + vp_h;

            let expected: Vec<usize> = (0..prefix.len())
                .filter(|&i| {
                    let (top, h) = prefix.item_span(i).expect("valid index");
                    top + h > scroll_top && top < vp_end
                })
                .collect();
            let expected_range = expected
                .first()
                .copied()
                .map_or(0..0, |s| s..(expected.last().copied().unwrap_or(s) + 1));

            assert_eq!(vis, expected_range, "mismatch at scroll_top={scroll_top}");
            assert_eq!(ren.start, vis.start.saturating_sub(2));
            assert_eq!(ren.end, vis.end.saturating_add(2).min(10_000));
            assert!(ren.len() <= 20, "overscanned range should remain bounded");
        }
    }

    #[test]
    fn scroll_target_strategies_compute_exact_clamped_offsets() {
        // 100 items of 40px each = 4000px total, viewport = 200px (5 items), max_scroll = 3800px
        // Currently viewing [400, 600] (items 10..15).
        // Item 12 is [480, 520] — already visible.
        assert_eq!(
            compute_scroll_target_top(
                480.0,
                40.0,
                400.0,
                200.0,
                4000.0,
                ScrollStrategy::Nearest,
                false
            ),
            400.0
        );
        // Strict center on item 12 -> center at 500 -> scroll_top = 400.
        assert_eq!(
            compute_scroll_target_top(
                480.0,
                40.0,
                400.0,
                200.0,
                4000.0,
                ScrollStrategy::Center,
                true
            ),
            400.0
        );
        // Item 20 is [800, 840] (below viewport) -> Nearest aligns bottom: 840 - 200 = 640.
        assert_eq!(
            compute_scroll_target_top(
                800.0,
                40.0,
                400.0,
                200.0,
                4000.0,
                ScrollStrategy::Nearest,
                false
            ),
            640.0
        );
        // Item 5 is [200, 240] (above viewport) -> Nearest aligns top: 200.
        assert_eq!(
            compute_scroll_target_top(
                200.0,
                40.0,
                400.0,
                200.0,
                4000.0,
                ScrollStrategy::Nearest,
                false
            ),
            200.0
        );
        // Item 99 is [3960, 4000] -> Center clamps to max_scroll = 3800.
        assert_eq!(
            compute_scroll_target_top(
                3960.0,
                40.0,
                0.0,
                200.0,
                4000.0,
                ScrollStrategy::Center,
                true
            ),
            3800.0
        );
        // Item 0 -> Center clamps to 0.
        assert_eq!(
            compute_scroll_target_top(
                0.0,
                40.0,
                500.0,
                200.0,
                4000.0,
                ScrollStrategy::Center,
                true
            ),
            0.0
        );
    }

    struct LargeUniformTestView {
        item_count: usize,
        handle: VirtualScrollHandle,
        rendered_count: Rc<Cell<usize>>,
        last_range: Rc<RefCell<Range<usize>>>,
        policy: MotionPolicy,
    }

    impl Render for LargeUniformTestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let counter = Rc::clone(&self.rendered_count);
            let last_range = Rc::clone(&self.last_range);
            div().size_full().flex().flex_col().child(
                VirtualList::uniform(
                    "test-10k-uniform",
                    self.item_count,
                    px(24.0),
                    move |range, _window, _cx| {
                        counter.set(range.len());
                        *last_range.borrow_mut() = range.clone();
                        range
                            .map(|ix| div().id(ix).w_full().h(px(24.0)).child(format!("Row {ix}")))
                            .collect()
                    },
                )
                .row_gap(px(4.0))
                .overscan(2)
                .motion(self.policy)
                .track_scroll(&self.handle)
                .flex_1()
                .min_h(px(0.0))
                .w_full(),
            )
        }
    }

    #[gpui_kit::test]
    fn uniform_virtual_list_renders_bounded_subset_of_10k_items_and_scrolls_to_item(
        cx: &mut TestAppContext,
    ) {
        let handle = VirtualScrollHandle::new();
        let rendered_count = Rc::new(Cell::new(0));
        let last_range = Rc::new(RefCell::new(0..0));

        let win = cx.open_window(size(px(320.0), px(280.0)), {
            let handle = handle.clone();
            let rendered_count = Rc::clone(&rendered_count);
            let last_range = Rc::clone(&last_range);
            move |_, _| LargeUniformTestView {
                item_count: 10_000,
                handle,
                rendered_count,
                last_range,
                policy: MotionPolicy::instant(),
            }
        });
        cx.run_until_parked();

        // Viewport 280px / 28px stride = 10 visible + 2 overscan = 12 rendered (NOT 10,000!).
        assert_eq!(handle.visible_range(), 0..10);
        assert_eq!(handle.rendered_range(), 0..12);
        assert_eq!(rendered_count.get(), 12);
        assert_eq!(*last_range.borrow(), 0..12);
        assert!(handle.is_scrollable());
        assert_eq!(handle.is_scrolled_to_end(), Some(false));

        // Jump to item 5,000 centered
        handle.scroll_to_item_strict(5_000, ScrollStrategy::Center);
        let _ = win.update(cx, |_, window, cx| {
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();

        let vis = handle.visible_range();
        assert!(
            vis.contains(&5_000),
            "visible range {vis:?} must contain 5000"
        );
        assert!(
            rendered_count.get() <= 16,
            "10k jump rendered only {} rows",
            rendered_count.get()
        );

        // Scroll to bottom
        handle.scroll_to_bottom();
        let _ = win.update(cx, |_, window, cx| {
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();

        assert_eq!(handle.visible_range().end, 10_000);
        assert_eq!(handle.is_scrolled_to_end(), Some(true));
        assert!(rendered_count.get() <= 14);
    }

    #[gpui_kit::test]
    fn variable_virtual_list_handles_smooth_wheel_and_shrink_wrap_infer(cx: &mut TestAppContext) {
        struct VariableInferView {
            heights: Rc<[f32]>,
            handle: VirtualScrollHandle,
            rendered_count: Rc<Cell<usize>>,
        }

        impl Render for VariableInferView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let counter = Rc::clone(&self.rendered_count);
                let heights = Rc::clone(&self.heights);
                div().w(px(300.0)).h(px(300.0)).child(
                    VirtualList::variable(
                        "test-var-infer",
                        Rc::clone(&self.heights),
                        move |range, _window, _cx| {
                            counter.set(range.len());
                            range
                                .map(|ix| {
                                    div()
                                        .id(ix)
                                        .w_full()
                                        .h(px(heights[ix]))
                                        .child(format!("Var {ix}"))
                                })
                                .collect()
                        },
                    )
                    .heights_in_pixels()
                    .row_gap(px(2.0))
                    .overscan(2)
                    .sizing_behavior(ListSizingBehavior::Infer)
                    .motion(MotionPolicy::balanced())
                    .track_scroll(&self.handle)
                    .w_full()
                    .max_h(px(200.0)),
                )
            }
        }

        let heights: Rc<[f32]> = (0..500)
            .map(|i| if i % 10 == 0 { 22.0 } else { 38.0 })
            .collect::<Vec<_>>()
            .into();
        let handle = VirtualScrollHandle::new();
        let rendered_count = Rc::new(Cell::new(0));

        let win = cx.open_window(size(px(300.0), px(300.0)), {
            let handle = handle.clone();
            let rendered_count = Rc::clone(&rendered_count);
            move |_, _| VariableInferView {
                heights,
                handle,
                rendered_count,
            }
        });
        cx.run_until_parked();

        assert!(
            rendered_count.get() <= 12,
            "variable list rendered only {} of 500 rows",
            rendered_count.get()
        );
        assert_eq!(handle.offset().y, px(0.0));

        // Discrete mouse-wheel scroll glides smoothly under Balanced policy.
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position: point(px(100.0), px(100.0)),
                    delta: ScrollDelta::Lines(point(0.0, -4.0)),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("window update succeeds");
        cx.run_until_parked();

        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();

        assert!(
            f32::from(handle.offset().y) < 0.0,
            "wheel scroll should smoothly advance offset: {:?}",
            handle.offset()
        );
    }

    #[gpui_kit::test]
    fn uniform_virtual_list_clamps_safely_when_shrinking_from_10k_to_5_items(
        cx: &mut TestAppContext,
    ) {
        let handle = VirtualScrollHandle::new();
        let rendered_count = Rc::new(Cell::new(0));
        let last_range = Rc::new(RefCell::new(0..0));

        let win = cx.open_window(size(px(320.0), px(280.0)), {
            let handle = handle.clone();
            let rendered_count = Rc::clone(&rendered_count);
            let last_range = Rc::clone(&last_range);
            move |_, _| LargeUniformTestView {
                item_count: 10_000,
                handle,
                rendered_count,
                last_range,
                policy: MotionPolicy::instant(),
            }
        });
        cx.run_until_parked();

        handle.scroll_to_bottom();
        let _ = win.update(cx, |_, window, cx| {
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();
        assert_eq!(handle.visible_range().end, 10_000);

        // Shrink list drastically from 10,000 items to 5 items (e.g. narrow filter typed).
        let _ = win.update(cx, |view, window, cx| {
            view.item_count = 5;
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();

        assert_eq!(handle.visible_range(), 0..5);
        assert_eq!(handle.rendered_range(), 0..5);
        assert_eq!(rendered_count.get(), 5);
        assert!(!handle.is_scrollable());
        assert_eq!(handle.offset().y, px(0.0));
    }

    #[gpui_kit::test]
    fn dynamic_list_virtualizes_10k_variable_items_and_supports_bottom_tail(
        cx: &mut TestAppContext,
    ) {
        struct DynamicTestView {
            item_count: usize,
            alignment: ListAlignment,
            follow: FollowMode,
            tail_rev: u64,
            rendered: Rc<RefCell<Vec<usize>>>,
        }

        impl Render for DynamicTestView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let rendered = Rc::clone(&self.rendered);
                rendered.borrow_mut().clear();
                div().size_full().flex().flex_col().child(
                    DynamicList::new("test-dynamic-10k", self.item_count, move |ix, _, _| {
                        rendered.borrow_mut().push(ix);
                        let h = match ix % 3 {
                            0 => 24.0,
                            1 => 56.0,
                            _ => 84.0,
                        };
                        div().id(ix).w_full().h(px(h)).child(format!("Dyn {ix}"))
                    })
                    .alignment(self.alignment)
                    .follow_mode(self.follow)
                    .estimated_item_height(px(52.0))
                    .overdraw(px(120.0))
                    .append_only(true)
                    .tail_key(self.tail_rev)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full(),
                )
            }
        }

        let rendered = Rc::new(RefCell::new(Vec::new()));
        let win = cx.open_window(size(px(320.0), px(300.0)), {
            let rendered = Rc::clone(&rendered);
            move |_, _| DynamicTestView {
                item_count: 10_000,
                alignment: ListAlignment::Bottom,
                follow: FollowMode::Tail,
                tail_rev: 1,
                rendered,
            }
        });
        cx.run_until_parked();

        {
            let indices = rendered.borrow();
            assert!(
                indices.contains(&9_999),
                "Bottom-aligned DynamicList must render tail item 9999, rendered: {indices:?}"
            );
            assert!(
                indices.len() <= 25,
                "DynamicList must render O(visible) items of 10,000, got {}",
                indices.len()
            );
        }

        // Append a new streaming message and verify tail-follow stays at the new last index.
        let _ = win.update(cx, |view, window, cx| {
            view.item_count = 10_001;
            view.tail_rev = 2;
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();

        let indices = rendered.borrow();
        assert!(
            indices.contains(&10_000),
            "FollowMode::Tail must render newly appended item 10000, rendered: {indices:?}"
        );
        assert!(indices.len() <= 25);
    }

    #[gpui_kit::test]
    fn dynamic_list_append_with_layout_change_and_external_state_mutation_stays_consistent(
        cx: &mut TestAppContext,
    ) {
        struct AppendLayoutView {
            state: ListState,
            item_count: usize,
            expanded_first: bool,
            layout_key: u64,
        }

        impl Render for AppendLayoutView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let expanded_first = self.expanded_first;
                div().w(px(300.0)).h(px(300.0)).flex().flex_col().child(
                    DynamicList::new(
                        "dyn-append-layout-test",
                        self.item_count,
                        move |ix, _, _| {
                            let h = if ix == 0 && expanded_first {
                                110.0
                            } else {
                                30.0
                            };
                            div().id(ix).w_full().h(px(h)).child(format!("Row {ix}"))
                        },
                    )
                    .with_state(self.state.clone())
                    .append_only(true)
                    .layout_key(self.layout_key)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full(),
                )
            }
        }

        let ext_state = ListState::new(3, ListAlignment::Top, px(80.0));
        let win = cx.open_window(size(px(300.0), px(300.0)), {
            let ext_state = ext_state.clone();
            move |_, _| AppendLayoutView {
                state: ext_state,
                item_count: 3,
                expanded_first: false,
                layout_key: 1,
            }
        });
        cx.run_until_parked();

        let h0_before = ext_state
            .bounds_for_item(0)
            .map_or(0.0, |b| f32::from(b.size.height));
        assert!(
            (h0_before - 30.0).abs() < 1.0,
            "initial row 0 height should be ~30px, got {h0_before}"
        );

        // Simultaneously append item 3 AND expand item 0 (changing layout_key) in the same frame.
        let _ = win.update(cx, |view, window, cx| {
            view.item_count = 4;
            view.expanded_first = true;
            view.layout_key = 2;
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();

        assert_eq!(ext_state.item_count(), 4);
        let h0_after = ext_state
            .bounds_for_item(0)
            .map_or(0.0, |b| f32::from(b.size.height));
        assert!(
            (h0_after - 110.0).abs() < 1.0,
            "append_only with simultaneous layout_key change must remeasure earlier item 0 to ~110px, got {h0_after}"
        );

        // Externally shrink the attached ListState to 1 item (so rt.state.item_count() != rt.item_count)
        // and render with 5 items: splice must reconcile against rt.state.item_count() without panicking.
        ext_state.reset(1);
        let _ = win.update(cx, |view, window, cx| {
            view.item_count = 5;
            cx.notify();
            window.refresh();
        });
        cx.run_until_parked();
        assert_eq!(ext_state.item_count(), 5);
    }

    #[test]
    fn dynamic_list_scroll_bounds_handles_empty_padded_short_borderline_long_and_bottom_tail() {
        // Empty list or non-positive viewport is never scrollable.
        assert_eq!(
            compute_dynamic_list_scroll_bounds(0, 0, 0.0, 0.0, 300.0, None, 16.0),
            (0.0, 0.0)
        );
        assert_eq!(
            compute_dynamic_list_scroll_bounds(10, 0, 100.0, 0.0, 0.0, None, 16.0),
            (0.0, 0.0)
        );
        assert_eq!(
            compute_dynamic_list_scroll_bounds(10, 0, f32::NAN, f32::NAN, f32::NAN, None, f32::NAN),
            (0.0, 0.0)
        );

        // Short padded list (`items_h = 100`, `insets = 16`, `viewport = 400`) must report 0 max scroll.
        assert_eq!(
            compute_dynamic_list_scroll_bounds(3, 0, 0.0, 0.0, 400.0, Some(100.0), 16.0),
            (0.0, 0.0)
        );

        // Borderline padded list (`items_h = 395 <= viewport 400`, `insets = 16` -> `max = 11`).
        assert_eq!(
            compute_dynamic_list_scroll_bounds(10, 0, 0.0, 0.0, 400.0, Some(395.0), 16.0),
            (0.0, 11.0)
        );
        // When already scrolled 5px inside that 11px range (`last_bottom_rel = 390`, `raw_y = -5`).
        assert_eq!(
            compute_dynamic_list_scroll_bounds(10, 0, 0.0, -5.0, 400.0, Some(390.0), 16.0),
            (5.0, 11.0)
        );

        // Long padded list (`max_no_pad = 600`, `insets = 16` -> `max = 616`).
        assert_eq!(
            compute_dynamic_list_scroll_bounds(50, 5, 600.0, -200.0, 400.0, None, 16.0),
            (200.0, 616.0)
        );

        // Bottom-aligned / tail-anchored list (`logical_item_ix >= item_count`) maps to exact `max_scroll`.
        assert_eq!(
            compute_dynamic_list_scroll_bounds(50, 50, 600.0, -600.0, 400.0, None, 16.0),
            (616.0, 616.0)
        );
    }

    fn dispatch_list_scroll(
        window: gpui_kit::AnyWindowHandle,
        cx: &mut TestAppContext,
        position: Point<Pixels>,
        delta: ScrollDelta,
    ) {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                ScrollEvent {
                    position,
                    delta,
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("dispatch_list_scroll succeeds");
    }

    #[gpui_kit::test]
    fn dynamic_list_smooth_scroll_glides_compounds_reverses_tracks_trackpad_and_snaps_on_low_end(
        cx: &mut TestAppContext,
    ) {
        struct SmoothDynamicView {
            state: ListState,
            policy: MotionPolicy,
        }

        impl Render for SmoothDynamicView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().w(px(300.0)).h(px(240.0)).flex().flex_col().child(
                    DynamicList::new("dyn-smooth-test", 40, |ix, _, _| {
                        let h = if ix % 4 == 0 { 28.0 } else { 44.0 };
                        div().id(ix).w_full().h(px(h)).child(format!("Item {ix}"))
                    })
                    .with_state(self.state.clone())
                    .estimated_item_height(px(40.0))
                    .motion(self.policy)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .py(px(8.0)),
                )
            }
        }

        // 1. Balanced policy: discrete wheel glides smoothly across frames and settles with 0 RAFs.
        let state = ListState::new(40, ListAlignment::Top, px(120.0));
        let win = cx.open_window(size(px(300.0), px(240.0)), {
            let state = state.clone();
            move |_, _| SmoothDynamicView {
                state,
                policy: MotionPolicy::balanced(),
            }
        });
        cx.run_until_parked();
        assert_eq!(f32::from(state.scroll_px_offset_for_scrollbar().y), 0.0);

        // Two discrete notches in the same frame (-3 lines each = -120px total; must NOT double-count
        // `gpui::List`'s internal coalesced delta into -180px!).
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        let after_event_y = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(
            after_event_y > -60.0,
            "smooth scroll must not snap instantly, got {after_event_y}"
        );

        cx.executor().advance_clock(Duration::from_millis(24));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert!(
            ran > 0,
            "expected DynamicList smooth scroll to schedule RAF"
        );
        cx.run_until_parked();
        let mid_y = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(
            mid_y < -2.0 && mid_y > -120.0,
            "expected mid-flight glide, got {mid_y}"
        );

        for _ in 0..50 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let settled_y = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(
            (settled_y + 120.0).abs() < 4.0,
            "two -3 line notches must compound to ~-120px without double counting, got {settled_y}"
        );
        let idle_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(idle_raf, 0, "DynamicList must not spin RAF after settling");

        // 2. Direction reversal mid-glide immediately reverses toward the new direction.
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -4.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        let down_mid = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(down_mid < settled_y - 2.0);

        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, 3.0)),
        );
        cx.run_until_parked();
        for _ in 0..45 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let reversed_y = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(
            reversed_y > down_mid + 40.0,
            "direction reversal must glide back upward: {reversed_y} vs {down_mid}"
        );

        // 3. Precise trackpad delta applies 1:1 immediately with 0 RAFs.
        let before_trackpad = f32::from(state.scroll_px_offset_for_scrollbar().y);
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Pixels(point(px(0.0), px(-37.0))),
        );
        cx.run_until_parked();
        let after_trackpad = f32::from(state.scroll_px_offset_for_scrollbar().y);
        assert!(
            (after_trackpad - (before_trackpad - 37.0)).abs() < 1.5,
            "trackpad delta must apply 1:1: before={before_trackpad}, after={after_trackpad}"
        );
        let trackpad_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(
            trackpad_raf, 0,
            "precise trackpad scroll must schedule 0 RAFs"
        );

        // 4. Scrollbar drag and programmatic `scroll_to_reveal_item` cancel in-flight glide cleanly.
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -5.0)),
        );
        cx.run_until_parked();
        state.scrollbar_drag_started();
        let drag_target = -f32::from(state.max_offset_for_scrollbar().y).min(180.0);
        state.set_offset_from_scrollbar(point(px(0.0), px(drag_target)));
        let expected_after_drag = f32::from(state.scroll_px_offset_for_scrollbar().y);
        let _ = win.update(cx, |_, _, cx| cx.notify());
        cx.run_until_parked();
        state.scrollbar_drag_ended();
        // Drain any 1 RAF that was already queued on `Window` prior to drag start, then verify
        // offset stays pinned at the dragged offset and 0 further RAFs are scheduled.
        cx.executor().advance_clock(Duration::from_millis(16));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        let drag_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(
            drag_raf, 0,
            "scrollbar drag must cancel in-flight smooth scroll"
        );
        assert!(
            (f32::from(state.scroll_px_offset_for_scrollbar().y) - expected_after_drag).abs() < 2.0,
            "scrollbar drag offset must not snap back: got {} vs expected {expected_after_drag}",
            f32::from(state.scroll_px_offset_for_scrollbar().y)
        );

        // Programmatic `scroll_to` cancels in-flight smooth scroll and lands cleanly without snapping back.
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -4.0)),
        );
        cx.run_until_parked();
        state.scroll_to(ListOffset {
            item_ix: 25,
            offset_in_item: px(0.0),
        });
        let _ = win.update(cx, |_, _, cx| cx.notify());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(16));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert_eq!(
            state.logical_scroll_top().item_ix,
            25,
            "programmatic scroll_to must jump cleanly and not snap back"
        );
        let prog_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(
            prog_raf, 0,
            "programmatic scroll_to must cancel in-flight smooth scroll"
        );

        // 5. Low-End policy snaps immediately with 0 RAFs.
        let low_state = ListState::new(40, ListAlignment::Top, px(120.0));
        let low_win = cx.open_window(size(px(300.0), px(240.0)), {
            let state = low_state.clone();
            move |_, _| SmoothDynamicView {
                state,
                policy: MotionPolicy::low_end(),
            }
        });
        cx.run_until_parked();
        dispatch_list_scroll(
            low_win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        assert!(
            (f32::from(low_state.scroll_px_offset_for_scrollbar().y) + 60.0).abs() < 2.0,
            "low-end must snap immediately"
        );
        let low_raf = low_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(low_raf, 0, "low-end must schedule 0 RAFs");
    }

    #[gpui_kit::test]
    fn dynamic_list_bottom_tail_smooth_scroll_detaches_upward_and_reengages_at_bottom(
        cx: &mut TestAppContext,
    ) {
        struct TailChatView {
            state: ListState,
        }

        impl Render for TailChatView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().w(px(300.0)).h(px(240.0)).flex().flex_col().child(
                    DynamicList::new("dyn-tail-smooth-test", 30, |ix, _, _| {
                        div().id(ix).w_full().h(px(40.0)).child(format!("Msg {ix}"))
                    })
                    .with_state(self.state.clone())
                    .alignment(ListAlignment::Bottom)
                    .follow_mode(FollowMode::Tail)
                    .estimated_item_height(px(40.0))
                    .motion(MotionPolicy::balanced())
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full(),
                )
            }
        }

        let state = ListState::new(30, ListAlignment::Bottom, px(120.0));
        let win = cx.open_window(size(px(300.0), px(240.0)), {
            let state = state.clone();
            move |_, _| TailChatView { state }
        });
        cx.run_until_parked();
        assert!(state.is_following_tail());
        assert_eq!(state.logical_scroll_top().item_ix, 30);

        // Scroll UP with a large discrete wheel flick (+12 lines = +240px > 120px overdraw!):
        // must smoothly detach from tail and glide upward through lazily-measured rows above.
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, 12.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert!(
            ran > 0,
            "expected RAF wakeup on upward glide from bottom tail"
        );
        cx.run_until_parked();

        for _ in 0..55 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        // Started pinned at bottom showing items 24..30; gliding up ~240px (6 rows) must land
        // around item 18 (well beyond the initial 120px overdraw band!).
        let top_ix_after_up = state.logical_scroll_top().item_ix;
        assert!(
            top_ix_after_up <= 20,
            "upward wheel from tail must glide ~6 rows upward beyond overdraw, got top item_ix={top_ix_after_up}"
        );
        assert!(!state.is_following_tail());

        // Scroll back DOWN past bottom: must glide smoothly to bottom and re-engage tail follow.
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(100.0), px(100.0)),
            ScrollDelta::Lines(point(0.0, -16.0)),
        );
        cx.run_until_parked();
        for _ in 0..60 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        assert!(
            state.is_following_tail(),
            "scrolling back to bottom must re-engage FollowMode::Tail"
        );
        let idle_raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(
            idle_raf, 0,
            "must settle with 0 idle RAFs after reaching bottom"
        );
    }

    #[gpui_kit::test]
    fn dynamic_list_smooth_scroll_respects_max_fps_and_nested_edge_chaining(
        cx: &mut TestAppContext,
    ) {
        use pawsh_motion::{MotionPreset, MotionSettings, SmoothScrollExt};

        struct CappedDynamicView {
            state: ListState,
            policy: MotionPolicy,
        }

        impl Render for CappedDynamicView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().w(px(240.0)).h(px(200.0)).flex().flex_col().child(
                    DynamicList::new("dyn-capped-fps-test", 30, |ix, _, _| {
                        div().id(ix).w_full().h(px(40.0)).child(format!("Row {ix}"))
                    })
                    .with_state(self.state.clone())
                    .estimated_item_height(px(40.0))
                    .motion(self.policy)
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full(),
                )
            }
        }

        struct NestedDynamicView {
            outer: ScrollHandle,
            inner: ListState,
        }

        impl Render for NestedDynamicView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().size_full().child(
                    div()
                        .id("nested-outer-scroll")
                        .w(px(240.0))
                        .h(px(240.0))
                        .overflow_y_scroll()
                        .smooth_scroll_with(&self.outer)
                        .motion(MotionPolicy::balanced())
                        .child(
                            DynamicList::new("nested-inner-dyn", 20, |ix, _, _| {
                                div()
                                    .id(ix)
                                    .w_full()
                                    .h(px(30.0))
                                    .child(format!("Inner {ix}"))
                            })
                            .with_state(self.inner.clone())
                            .estimated_item_height(px(30.0))
                            .motion(MotionPolicy::balanced())
                            .w_full()
                            .h(px(120.0)),
                        )
                        .child(div().w_full().h(px(600.0))),
                )
            }
        }

        // 1. max_fps = 30 uses timer wakeup instead of vsync RAF.
        let mut capped_cfg = MotionSettings::from_preset(MotionPreset::Balanced);
        capped_cfg.max_fps = Some(30);
        let capped_policy = MotionPolicy::from_settings(&capped_cfg, false);
        let state = ListState::new(30, ListAlignment::Top, px(80.0));
        let win = cx.open_window(size(px(240.0), px(200.0)), {
            let state = state.clone();
            move |_, _| CappedDynamicView {
                state,
                policy: capped_policy,
            }
        });
        cx.run_until_parked();
        dispatch_list_scroll(
            win.into(),
            cx,
            point(px(60.0), px(60.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        let raf = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("simulate_next_frame succeeds");
        assert_eq!(raf, 0, "max_fps cap should use timer wakeup, not vsync RAF");
        cx.executor().advance_clock(Duration::from_millis(40));
        cx.run_until_parked();
        assert!(f32::from(state.scroll_px_offset_for_scrollbar().y) < -2.0);

        // 2. Nested DynamicList inside an outer SmoothScrollElement: consumes while scrollable,
        //    chains cleanly to outer container when pinned at top edge.
        let outer = ScrollHandle::new();
        let inner = ListState::new(20, ListAlignment::Top, px(60.0));
        let n_win = cx.open_window(size(px(240.0), px(240.0)), {
            let outer = outer.clone();
            let inner = inner.clone();
            move |_, _| NestedDynamicView { outer, inner }
        });
        cx.run_until_parked();

        // Scroll down over inner DynamicList: inner consumes, outer stays at 0.
        dispatch_list_scroll(
            n_win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(0.0, -3.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = n_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(f32::from(inner.scroll_px_offset_for_scrollbar().y) < -1.0);
        assert_eq!(f32::from(outer.offset().y), 0.0);

        // Pin inner at top (0.0) and outer scrolled to -100.0; scroll UP over inner -> chains to outer!
        inner.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
        outer.set_offset(point(px(0.0), px(-100.0)));
        let _ = n_win.update(cx, |_, _, cx| cx.notify());
        cx.run_until_parked();

        dispatch_list_scroll(
            n_win.into(),
            cx,
            point(px(50.0), px(50.0)),
            ScrollDelta::Lines(point(0.0, 3.0)),
        );
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(24));
        let _ = n_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        assert!(
            f32::from(outer.offset().y) > -99.0,
            "outer container must receive scroll when inner DynamicList is pinned at top edge, got {:?}",
            outer.offset().y
        );
    }

    #[gpui_kit::test]
    fn virtual_list_infer_with_max_h_hugs_small_and_clamps_large_inside_flex_col_card(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::canvas;
        use std::cell::Cell;

        struct CardHarness {
            item_count: usize,
            handle: VirtualScrollHandle,
            card_bounds: Rc<Cell<Bounds<Pixels>>>,
            footer_bounds: Rc<Cell<Bounds<Pixels>>>,
        }

        impl Render for CardHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let card_b = Rc::clone(&self.card_bounds);
                let footer_b = Rc::clone(&self.footer_bounds);

                let list = VirtualList::uniform_item(
                    "infer-card-vlist",
                    self.item_count,
                    px(32.0),
                    |ix, _, _| div().w_full().h_full().child(format!("Item {ix}")),
                )
                .row_gap(px(2.0))
                .sizing_behavior(ListSizingBehavior::Infer)
                .track_scroll(&self.handle)
                .w_full()
                .min_h(px(0.0))
                .max_h(px(200.0))
                .py(px(6.0))
                .border_1();

                let card = div()
                    .id("infer-vlist-card")
                    .relative()
                    .w(px(400.0))
                    .flex()
                    .flex_col()
                    .child(div().w_full().h(px(40.0)).flex_shrink_0().child("Header"))
                    .child(list)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(30.0))
                            .flex_shrink_0()
                            .child("Footer")
                            .child(
                                canvas(move |b, _, _| footer_b.set(b), |_, (), _, _| {})
                                    .absolute()
                                    .inset_0(),
                            ),
                    )
                    .child(
                        canvas(move |b, _, _| card_b.set(b), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    );

                div()
                    .size_full()
                    .pt(px(20.0))
                    .flex()
                    .justify_center()
                    .items_start()
                    .child(card)
            }
        }

        let handle = VirtualScrollHandle::new();
        let card_bounds = Rc::new(Cell::new(Bounds::default()));
        let footer_bounds = Rc::new(Cell::new(Bounds::default()));

        // 1. Overflowing list (40 items * 32px + gaps >> 200px cap):
        //    card must be EXACTLY header (40) + max_h (200) + footer (30) = 270px with ZERO
        //    phantom space beneath the footer, and the list must still scroll across all 40 items!
        let win = cx.open_window(size(px(800.0), px(720.0)), {
            let handle = handle.clone();
            let card_bounds = Rc::clone(&card_bounds);
            let footer_bounds = Rc::clone(&footer_bounds);
            move |_, _| CardHarness {
                item_count: 40,
                handle,
                card_bounds,
                footer_bounds,
            }
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let card_h = f32::from(card_bounds.get().size.height);
        let card_bottom = f32::from(card_bounds.get().bottom());
        let footer_bottom = f32::from(footer_bounds.get().bottom());
        let list_h = f32::from(handle.bounds().size.height);
        assert!(
            (list_h - 200.0).abs() < 1.5,
            "overflowing VirtualList must clamp to max_h=200px, got {list_h}"
        );
        assert!(
            (card_h - 270.0).abs() < 1.5,
            "outer flex_col card must hug header+clamped_list+footer=270px without phantom height, got {card_h}"
        );
        assert!(
            (card_bottom - footer_bottom).abs() < 1.5,
            "footer must sit flush against card bottom (no empty dark space below footer): card_bottom={card_bottom}, footer_bottom={footer_bottom}"
        );
        assert!(
            f32::from(handle.max_offset().y) > 900.0,
            "clamped VirtualList must still expose full scrollable content range, got max_offset={:?}",
            handle.max_offset()
        );

        // 2. Small list (2 items = 66px content + 12px py + 2px border = 80px < 200px cap):
        //    card must shrink-wrap tightly to 40 + 80 + 30 = 150px.
        let _ = win.update(cx, |h, _, cx| {
            h.item_count = 2;
            cx.notify();
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let small_list_h = f32::from(handle.bounds().size.height);
        let small_card_h = f32::from(card_bounds.get().size.height);
        assert!(
            (small_list_h - 80.0).abs() < 1.5,
            "small VirtualList must hug its 2 items + padding/border (~80px), got {small_list_h}"
        );
        assert!(
            (small_card_h - 150.0).abs() < 1.5,
            "card with 2 items must hug tightly (~150px), got {small_card_h}"
        );
    }

    #[gpui_kit::test]
    fn dynamic_list_infer_with_max_h_hugs_small_and_clamps_large_inside_flex_col_card(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::canvas;
        use std::cell::Cell;

        struct DynamicCardHarness {
            item_count: usize,
            state: ListState,
            card_bounds: Rc<Cell<Bounds<Pixels>>>,
            footer_bounds: Rc<Cell<Bounds<Pixels>>>,
        }

        impl Render for DynamicCardHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let card_b = Rc::clone(&self.card_bounds);
                let footer_b = Rc::clone(&self.footer_bounds);

                let list = DynamicList::new("infer-card-dlist", self.item_count, |ix, _, _| {
                    div().id(ix).w_full().h(px(30.0)).child(format!("Row {ix}"))
                })
                .with_state(self.state.clone())
                .sizing_behavior(ListSizingBehavior::Infer)
                .estimated_item_height(px(30.0))
                .w_full()
                .min_h(px(0.0))
                .max_h(px(180.0))
                .py(px(6.0));

                let card = div()
                    .id("infer-dlist-card")
                    .relative()
                    .w(px(400.0))
                    .flex()
                    .flex_col()
                    .child(div().w_full().h(px(40.0)).flex_shrink_0().child("Header"))
                    .child(list)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(30.0))
                            .flex_shrink_0()
                            .child("Footer")
                            .child(
                                canvas(move |b, _, _| footer_b.set(b), |_, (), _, _| {})
                                    .absolute()
                                    .inset_0(),
                            ),
                    )
                    .child(
                        canvas(move |b, _, _| card_b.set(b), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    );

                div()
                    .size_full()
                    .pt(px(20.0))
                    .flex()
                    .justify_center()
                    .items_start()
                    .child(card)
            }
        }

        let state =
            ListState::new(30, ListAlignment::Top, px(120.0)).with_uniform_item_height(px(30.0));
        let card_bounds = Rc::new(Cell::new(Bounds::default()));
        let footer_bounds = Rc::new(Cell::new(Bounds::default()));

        // 1. Overflowing DynamicList (30 items * 30px = 900px >> 180px cap):
        //    card must be EXACTLY header (40) + max_h (180) + footer (30) = 250px with ZERO
        //    phantom dark space below the footer.
        let win = cx.open_window(size(px(800.0), px(720.0)), {
            let state = state.clone();
            let card_bounds = Rc::clone(&card_bounds);
            let footer_bounds = Rc::clone(&footer_bounds);
            move |_, _| DynamicCardHarness {
                item_count: 30,
                state,
                card_bounds,
                footer_bounds,
            }
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let card_h = f32::from(card_bounds.get().size.height);
        let card_bottom = f32::from(card_bounds.get().bottom());
        let footer_bottom = f32::from(footer_bounds.get().bottom());
        assert!(
            (card_h - 250.0).abs() < 2.0,
            "outer flex_col card with DynamicList(Infer) must hug header+max_h+footer=250px without phantom height, got {card_h}"
        );
        assert!(
            (card_bottom - footer_bottom).abs() < 2.0,
            "footer must sit flush against card bottom: card_bottom={card_bottom}, footer_bottom={footer_bottom}"
        );
        assert!(
            f32::from(state.max_offset_for_scrollbar().y) > 0.0,
            "clamped DynamicList must be scrollable, got {:?}",
            state.max_offset_for_scrollbar()
        );
        state.scroll_to(ListOffset {
            item_ix: 20,
            offset_in_item: px(0.0),
        });
        let _ = win.update(cx, |_, _, cx| cx.notify());
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            state.logical_scroll_top().item_ix,
            20,
            "clamped DynamicList must scroll down cleanly to item 20, got {:?}",
            state.logical_scroll_top()
        );

        // 2. Small DynamicList (2 items * 30px + 12px py = 72px < 180px cap):
        //    card must shrink-wrap tightly to 40 + 72 + 30 = 142px.
        let _ = win.update(cx, |h, _, cx| {
            h.item_count = 2;
            cx.notify();
        });
        cx.run_until_parked();
        let _ = cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx));

        let small_card_h = f32::from(card_bounds.get().size.height);
        assert!(
            (small_card_h - 142.0).abs() < 2.0,
            "card with 2 DynamicList items must hug tightly (~142px), got {small_card_h}"
        );
    }
}
