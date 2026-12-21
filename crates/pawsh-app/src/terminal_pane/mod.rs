//! Isolated per-pane GPUI entity (`TerminalPaneView`) decoupling high-frequency terminal
//! rendering, PTY dirty wakeups, cursor blink, mouse selection, and scrolling from root
//! workbench chrome.

pub mod canvas;
pub mod font_plan;
pub mod input;
pub mod prep;

use canvas::{SelectionEndCallback, TerminalCanvas};
use font_plan::{CellMetrics, FontConfigKey, ResolvedFontBundle, pixel_to_cell};
use gpui::{
    Bounds, ClipboardItem, Context, ElementId, ExternalPaths, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, ScrollDelta, ScrollEvent, ShapedLine, SharedString, StatefulInteractiveElement,
    Styled, Task, TouchPhase, Window, div, point, px,
};
use input::ScrollAccumulator;
use pawsh_config::{RightClickAction, TerminalSettings};
use pawsh_core::{
    CommandBlockVisualSpan, CursorBlinkStyle, EnvironmentVisualStyle,
    MouseButton as TermMouseButton, MouseEventKind, PaneId, RgbColor, RowHighlighter, SessionId,
    SessionWatermark, TerminalInputEvent, TerminalModeFlags, TerminalSize, TerminalSnapshot,
};
use pawsh_motion::{
    SmoothScrollAxis, SpringPreset, SpringValue, lerp_hsla, schedule_frame_wake,
    with_hover_motion_cx,
};
use pawsh_plugin_api::{CommandId, HookFlags, HostAction, SearchOverlayStore};
use pawsh_term::PromptSnapshot;
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, IconName, MotionPolicy, ResolvedTheme,
    WhenExt, render_icon, rgb_to_hsla,
};
use prep::TerminalCanvasCache;
use rustc_hash::FxHasher;
use std::cell::{Cell, RefCell};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Debounce delay before forwarding interactive window/pane resizes to PTY (`SIGWINCH`),
/// eliminating multi-frame prompt-staircase storms during drags and sidebar transitions.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(85);

/// Delay before the overlay scrollbar auto-fades when idle at the bottom of scrollback.
const SCROLLBAR_IDLE_FADE_DELAY: Duration = Duration::from_millis(900);

/// Hit-strip width (px) along the right edge of the terminal canvas for scrollbar hover/drag.
const SCROLLBAR_HIT_WIDTH_PX: f32 = 14.0;

/// Resolves the effective [`CursorBlinkStyle`] honoring user terminal settings, GPUI/OS
/// `reduce_motion`, and the active [`MotionPolicy`].
///
/// - When `reduce_motion` or `motion.effective_reduced_motion` is active, locks to
///   [`CursorBlinkStyle::Solid`] (zero blink timers).
/// - When `!motion.allows_smooth_cursor()` (e.g. Low-End preset or smooth breathing toggled off),
///   downgrades `SmoothFade`/`Pulse` to [`CursorBlinkStyle::StepBlink`].
#[inline]
#[must_use]
pub fn resolve_effective_blink_style(
    cursor_blink: bool,
    configured: CursorBlinkStyle,
    motion: &MotionPolicy,
    reduce_motion: bool,
) -> CursorBlinkStyle {
    if !cursor_blink || reduce_motion || motion.effective_reduced_motion {
        return CursorBlinkStyle::Solid;
    }
    match configured {
        CursorBlinkStyle::SmoothFade | CursorBlinkStyle::Pulse
            if !motion.allows_smooth_cursor() =>
        {
            CursorBlinkStyle::StepBlink
        }
        other => other,
    }
}

/// Resolves the cursor blink timer interval respecting [`MotionPolicy::cursor_tick_cap_ms`].
#[inline]
#[must_use]
pub fn resolve_cursor_tick_interval(
    style: CursorBlinkStyle,
    rate_ms: u32,
    motion: &MotionPolicy,
) -> Option<Duration> {
    let base = style.tick_interval(rate_ms)?;
    match style {
        CursorBlinkStyle::SmoothFade | CursorBlinkStyle::Pulse => {
            if let Some(cap_ms) = motion.cursor_tick_cap_ms() {
                Some(base.max(Duration::from_millis(cap_ms)))
            } else {
                Some(base)
            }
        }
        CursorBlinkStyle::StepBlink => Some(base),
        CursorBlinkStyle::Solid => None,
    }
}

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

/// Optional callback notifying the workbench only when a pane's committed grid size changes.
pub type ResizeNotifyCallback = Rc<dyn Fn(SessionId, TerminalSize, &mut gpui::App)>;

/// Optional callback notifying the workbench when external files hover or leave a remote pane.
pub type FileHoverCallback =
    Rc<dyn Fn(PaneId, SessionId, bool, usize, &mut Window, &mut gpui::App)>;

/// Lightweight callback requesting a workbench chrome/overlay repaint when pane-anchored
/// overlays (OSC 133 Command Blocks or IntelliSense cursor prompt) change.
pub type OverlaySyncCallback = Rc<dyn Fn(&mut gpui::App)>;

/// Fast O(N) fingerprint over visible OSC 133 block spans (`0` when empty) used to detect
/// block scroll, appearance, disappearance, or collapse transitions with zero allocations.
#[inline]
pub fn visible_blocks_fingerprint(blocks: &[CommandBlockVisualSpan]) -> u64 {
    if blocks.is_empty() {
        return 0;
    }
    let mut hasher = FxHasher::default();
    blocks.len().hash(&mut hasher);
    for b in blocks {
        b.id.0.hash(&mut hasher);
        b.start_row.hash(&mut hasher);
        b.end_row.hash(&mut hasher);
        b.state.hash(&mut hasher);
        b.duration_ms.hash(&mut hasher);
        b.collapsed.hash(&mut hasher);
        b.hidden_lines.hash(&mut hasher);
        b.clipped_top.hash(&mut hasher);
        b.header_in_overscan_top.hash(&mut hasher);
        b.clipped_bottom.hash(&mut hasher);
    }
    // Never collide with the empty-slice sentinel `0`.
    hasher.finish().max(1)
}

#[inline]
fn gpui_to_term_modifiers(m: gpui::Modifiers) -> pawsh_core::Modifiers {
    let mut mods = pawsh_core::Modifiers::empty();
    if m.shift {
        mods |= pawsh_core::Modifiers::SHIFT;
    }
    if m.control {
        mods |= pawsh_core::Modifiers::CTRL;
    }
    if m.alt {
        mods |= pawsh_core::Modifiers::ALT;
    }
    if m.platform {
        mods |= pawsh_core::Modifiers::SUPER;
    }
    mods
}

type CursorSignature = Option<(usize, usize, u64, u64)>;
type MinimapSignature = (usize, usize, u64);

#[inline]
fn snapshot_minimap_signature(snap: &TerminalSnapshot) -> MinimapSignature {
    (snap.display_offset, snap.history_size, snap.generation)
}

#[inline]
fn compute_cursor_signature(
    snap: &TerminalSnapshot,
    prompt: Option<&PromptSnapshot>,
) -> CursorSignature {
    let p = prompt?;
    let in_alt = snap.mode.contains(TerminalModeFlags::ALT_SCREEN);
    let show_cursor = snap.mode.contains(TerminalModeFlags::SHOW_CURSOR);
    let mouse_reporting = snap.mode.intersects(
        TerminalModeFlags::MOUSE_REPORT_CLICK
            | TerminalModeFlags::MOUSE_DRAG
            | TerminalModeFlags::MOUSE_MOTION,
    );
    if in_alt || !show_cursor || mouse_reporting || !snap.cursor.visible || snap.display_offset > 0
    {
        return None;
    }
    let mut input_hasher = FxHasher::default();
    p.input.hash(&mut input_hasher);
    let mut cwd_hasher = FxHasher::default();
    p.cwd_hint.as_deref().hash(&mut cwd_hasher);
    Some((
        snap.cursor.row,
        snap.cursor.col,
        input_hasher.finish(),
        cwd_hasher.finish(),
    ))
}

/// Returns `true` when an open pane context menu needs the workbench's downsampled
/// [`pawsh_ui::WindowBackdropBlurMap`] refreshed for live acrylic blur behind the menu.
#[inline]
#[must_use]
const fn should_sync_context_menu_backdrop_blur(
    context_menu_open: bool,
    acrylic_blur: bool,
) -> bool {
    context_menu_open && acrylic_blur
}

/// Quotes a local filesystem path safely for pasting into a local terminal shell.
pub fn shell_quote_local_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return String::new();
    }
    #[cfg(target_os = "windows")]
    {
        if raw.chars().any(|c| {
            c.is_whitespace() || matches!(c, '&' | '|' | '(' | ')' | '^' | ';' | '\'' | '"')
        }) {
            format!("\"{}\"", raw.replace('"', "\\\""))
        } else {
            raw.into_owned()
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if raw.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+' | b'@' | b':' | b'~')
        }) {
            raw.into_owned()
        } else {
            format!("'{}'", raw.replace('\'', "'\\''"))
        }
    }
}

/// Isolated GPUI view entity for a single terminal pane.
///
/// PTY output bursts, cursor blinks, mouse selection drags, and scrollback ticks invalidate
/// ONLY this entity — never the root `PawshWorkbench`, titlebar, sidebar, or sibling panes.
pub struct TerminalPaneView {
    pane_id: PaneId,
    session_id: SessionId,
    worker: Option<SessionWorkerHandle>,
    snapshot: Arc<TerminalSnapshot>,
    theme: Arc<ResolvedTheme>,
    terminal_settings: TerminalSettings,
    bold_as_bright: bool,
    motion: MotionPolicy,
    is_focused: bool,
    is_visible: bool,
    reduce_motion: bool,
    sidebar_animating: bool,
    suppress_scroll: bool,

    // Cached font bundle & metrics (rebuilt ONLY on font chain / size / line-height changes)
    font_key: Option<FontConfigKey>,
    font_bundle: Option<Arc<ResolvedFontBundle>>,

    // Per-pane two-tier render cache, viewport bounds & cursor anchor geometry
    cache: Rc<RefCell<TerminalCanvasCache<ShapedLine>>>,
    bounds_cell: Rc<Cell<Bounds<Pixels>>>,
    cursor_rect_cell: Rc<Cell<Bounds<Pixels>>>,
    highlighter: Option<Arc<dyn RowHighlighter>>,
    active_env_style: Option<EnvironmentVisualStyle>,
    session_watermark: Option<SessionWatermark>,
    search_overlay_store: Option<Arc<SearchOverlayStore>>,
    custom_scrollbar_active: bool,
    custom_scrollbar_inset_px: f32,
    is_local: bool,
    is_file_drag_over: bool,
    drag_clear_task: Option<Task<()>>,

    // Local mouse selection, context menu, scrolling, overlay scrollbar & debounced resize state
    scroll_acc: ScrollAccumulator,
    scroll_axis: SmoothScrollAxis,
    scroll_last_step_at: Option<Instant>,
    scroll_wake_task: Option<(Instant, Task<()>)>,
    scroll_advanced_this_frame: bool,
    last_synced_display_offset: usize,
    overscan_top_cache: Option<(u64, usize, usize, Option<Arc<pawsh_core::TerminalRow>>)>,
    last_overlay_scroll_y: f32,
    dragging_selection: bool,
    last_drag_cell: Option<(u16, u16)>,
    drag_autoscroll_dir: i32,
    drag_autoscroll_task: Option<Task<()>>,
    reported_mouse_button: Option<TermMouseButton>,
    last_reported_mouse_cell: Option<(u16, u16)>,
    pane_context_menu: Option<Point<Pixels>>,
    scrollbar_hovered: bool,
    scrollbar_dragging: bool,
    scrollbar_active: bool,
    scrollbar_opacity: SpringValue,
    scrollbar_width: SpringValue,
    scrollbar_idle_task: Option<Task<()>>,
    initial_layout_done: bool,
    pending_resize: Option<(TerminalSize, Task<()>)>,

    // Focused-pane-only idle-gated cursor blink timer & background dirty wakeup pump
    cursor_phase_start: Instant,
    blink_task: Option<Task<()>>,
    dirty_pump_task: Option<Task<()>>,

    // Deferred action channel back to workbench (focus, close popover, resize status sync)
    action_sink: HostActionSink,
    on_size_changed: Option<ResizeNotifyCallback>,
    on_file_hover: Option<FileHoverCallback>,
    on_overlay_sync: Option<OverlaySyncCallback>,
    last_blocks_fp: u64,
    last_cursor_sig: CursorSignature,
    last_minimap_sig: MinimapSignature,
    last_overlay_scroll_pos: f32,
}

impl TerminalPaneView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pane_id: PaneId,
        session_id: SessionId,
        initial_size: TerminalSize,
        theme: Arc<ResolvedTheme>,
        terminal_settings: TerminalSettings,
        bold_as_bright: bool,
        motion: MotionPolicy,
        is_focused: bool,
        is_visible: bool,
        action_sink: HostActionSink,
        on_size_changed: Option<ResizeNotifyCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        let reduce_motion = cx.reduce_motion();
        let initial_snap = Arc::new(TerminalSnapshot::blank(initial_size));
        let initial_cursor_sig: CursorSignature = None;
        let initial_minimap_sig = snapshot_minimap_signature(&initial_snap);
        let mut view = Self {
            pane_id,
            session_id,
            worker: None,
            snapshot: initial_snap,
            theme,
            terminal_settings,
            bold_as_bright,
            motion,
            is_focused,
            is_visible,
            reduce_motion,
            sidebar_animating: false,
            suppress_scroll: false,
            font_key: None,
            font_bundle: None,
            cache: Rc::new(RefCell::new(TerminalCanvasCache::new())),
            bounds_cell: Rc::new(Cell::new(Bounds::default())),
            cursor_rect_cell: Rc::new(Cell::new(Bounds::default())),
            highlighter: None,
            active_env_style: None,
            session_watermark: None,
            search_overlay_store: None,
            custom_scrollbar_active: false,
            custom_scrollbar_inset_px: 0.0,
            is_local: true,
            is_file_drag_over: false,
            drag_clear_task: None,
            scroll_acc: ScrollAccumulator::default(),
            scroll_axis: SmoothScrollAxis::new(0.0),
            scroll_last_step_at: None,
            scroll_wake_task: None,
            scroll_advanced_this_frame: false,
            last_synced_display_offset: 0,
            overscan_top_cache: None,
            last_overlay_scroll_y: 0.0,
            dragging_selection: false,
            last_drag_cell: None,
            drag_autoscroll_dir: 0,
            drag_autoscroll_task: None,
            reported_mouse_button: None,
            last_reported_mouse_cell: None,
            pane_context_menu: None,
            scrollbar_hovered: false,
            scrollbar_dragging: false,
            scrollbar_active: false,
            scrollbar_opacity: SpringValue::new(0.0, SpringPreset::Smooth),
            scrollbar_width: SpringValue::new(4.0, SpringPreset::Snappy),
            scrollbar_idle_task: None,
            initial_layout_done: false,
            pending_resize: None,
            cursor_phase_start: Instant::now(),
            blink_task: None,
            dirty_pump_task: None,
            action_sink,
            on_size_changed,
            on_file_hover: None,
            on_overlay_sync: None,
            last_blocks_fp: 0,
            last_cursor_sig: initial_cursor_sig,
            last_minimap_sig: initial_minimap_sig,
            last_overlay_scroll_pos: 0.0,
        };
        view.sync_blink_timer(cx);
        view
    }

    #[inline]
    pub fn pane_id(&self) -> PaneId {
        self.pane_id
    }

    #[inline]
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    #[inline]
    pub fn snapshot(&self) -> &Arc<TerminalSnapshot> {
        &self.snapshot
    }

    #[inline]
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds_cell.get()
    }

    #[inline]
    pub fn has_context_menu(&self) -> bool {
        self.pane_context_menu.is_some()
    }

    #[inline]
    pub fn cursor_rect(&self) -> Bounds<Pixels> {
        let bounds = self.bounds_cell.get();
        if bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
            let metrics = self.current_metrics();
            let padding = self.theme.surface_style.terminal_padding;
            let cursor = self.snapshot.cursor;
            let cx_px =
                f32::from(bounds.origin.x) + padding + cursor.col as f32 * metrics.cell_width;
            let cy_px = f32::from(bounds.origin.y)
                + padding
                + self.scroll_offset_y()
                + cursor.row as f32 * metrics.line_height;
            return Bounds::new(
                point(px(cx_px), px(cy_px)),
                gpui::size(px(metrics.cell_width), px(metrics.line_height)),
            );
        }
        self.cursor_rect_cell.get()
    }

    #[inline]
    pub fn cell_metrics(&self) -> CellMetrics {
        self.current_metrics()
    }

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

    #[inline]
    pub fn is_file_drag_over(&self) -> bool {
        self.is_file_drag_over
    }

    #[inline]
    pub fn is_local(&self) -> bool {
        self.is_local
    }

    #[inline]
    pub fn in_alt_screen(&self) -> bool {
        self.snapshot.mode.contains(TerminalModeFlags::ALT_SCREEN)
    }

    /// Lock-free read of the current prompt snapshot when waiting at a verified shell prompt.
    pub fn active_prompt_snapshot(&self) -> Option<PromptSnapshot> {
        let mode = self.snapshot.mode;
        if self.in_alt_screen()
            || self.snapshot.display_offset > 0
            || !self.snapshot.cursor.visible
            || !mode.contains(TerminalModeFlags::SHOW_CURSOR)
            || mode.intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION,
            )
        {
            return None;
        }
        self.worker.as_ref()?.latest_prompt_snapshot()
    }

    /// Reads the current command line preceding the cursor when waiting at a verified shell prompt.
    pub fn active_prompt_input(&self) -> Option<String> {
        self.active_prompt_snapshot().map(|p| p.input.to_string())
    }

    /// Reads the current command line preceding the cursor for IntelliSense completion.
    pub fn active_line_before_cursor(&self) -> String {
        self.active_prompt_input().unwrap_or_default()
    }

    /// Configures whether this pane targets a local PTY (`true`) or remote transport (`false`).
    pub fn set_is_local(&mut self, is_local: bool) {
        self.is_local = is_local;
    }

    /// Registers a callback fired when external files drag over / leave a non-local pane.
    pub fn set_on_file_hover(&mut self, cb: Option<FileHoverCallback>) {
        self.on_file_hover = cb;
    }

    /// Registers a lightweight callback fired ONLY when pane-anchored overlays (OSC 133
    /// visible blocks or focused IntelliSense cursor/prompt line) actually change.
    pub fn set_on_overlay_sync(&mut self, cb: Option<OverlaySyncCallback>) {
        self.on_overlay_sync = cb;
    }

    /// Checks whether the latest `self.snapshot` changed either visible OSC 133 block
    /// geometry/state or (when `ON_INTELLISENSE` is subscribed on the focused pane) the
    /// cursor row/position, notifying the workbench ONLY on real overlay deltas.
    fn sync_workbench_overlays_if_changed(&mut self, cx: &mut Context<Self>) {
        let blocks_fp = visible_blocks_fingerprint(&self.snapshot.visible_blocks);
        let blocks_changed = blocks_fp != self.last_blocks_fp;
        self.last_blocks_fp = blocks_fp;

        let intellisense_active = self.is_focused
            && self.is_visible
            && self
                .worker
                .as_ref()
                .is_some_and(|w| (w.active_hooks_bits() & HookFlags::ON_INTELLISENSE.bits()) != 0);
        let cursor_sig = if intellisense_active {
            let prompt = self
                .worker
                .as_ref()
                .and_then(SessionWorkerHandle::latest_prompt_snapshot);
            compute_cursor_signature(&self.snapshot, prompt.as_ref())
        } else {
            None
        };
        let cursor_changed = intellisense_active && cursor_sig != self.last_cursor_sig;
        self.last_cursor_sig = cursor_sig;

        let minimap_sig = snapshot_minimap_signature(&self.snapshot);
        let minimap_changed = self.custom_scrollbar_active && minimap_sig != self.last_minimap_sig;
        self.last_minimap_sig = minimap_sig;

        let context_menu_blur_active = should_sync_context_menu_backdrop_blur(
            self.pane_context_menu.is_some(),
            self.theme.components.acrylic_blur,
        );

        if (blocks_changed || cursor_changed || minimap_changed || context_menu_blur_active)
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
    }

    /// Updates the active custom [`RowHighlighter`] (`None` incurs zero per-frame work).
    pub fn set_highlighter(
        &mut self,
        highlighter: Option<Arc<dyn RowHighlighter>>,
        cx: &mut Context<Self>,
    ) {
        self.highlighter = highlighter;
        cx.notify();
    }

    /// Updates the resolved [`EnvironmentVisualStyle`] watermark displayed on this pane.
    pub fn set_env_style(&mut self, style: Option<EnvironmentVisualStyle>, cx: &mut Context<Self>) {
        if self.active_env_style != style {
            self.active_env_style = style;
            cx.notify();
        }
    }

    /// Sets a per-session watermark override (from `pawsh.tabs`).
    ///
    /// Takes precedence over `active_env_style`; passing `Some(SessionWatermark { enabled: false, .. })`
    /// explicitly suppresses any environment-isolation watermark on this pane.
    pub fn set_session_watermark(
        &mut self,
        watermark: Option<SessionWatermark>,
        cx: &mut Context<Self>,
    ) {
        if self.session_watermark != watermark {
            self.session_watermark = watermark;
            cx.notify();
        }
    }

    /// Attaches the shared lock-free [`SearchOverlayStore`] so viewport search highlights paint
    /// with zero Tier-2 text-shaping cache invalidation.
    pub fn set_search_overlay_store(
        &mut self,
        store: Option<Arc<SearchOverlayStore>>,
        cx: &mut Context<Self>,
    ) {
        self.search_overlay_store = store;
        cx.notify();
    }

    /// Triggers a lightweight repaint when search highlights for this session update.
    #[allow(clippy::unused_self)]
    pub fn notify_search_overlay_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Configures whether a plugin scrollbar/minimap replaces Core's standard overlay scrollbar,
    /// along with any right-edge column-wrap inset in logical pixels.
    pub fn set_custom_scrollbar(&mut self, active: bool, inset_px: f32, cx: &mut Context<Self>) {
        let clamped_inset = inset_px.max(0.0);
        if self.custom_scrollbar_active != active
            || (self.custom_scrollbar_inset_px - clamped_inset).abs() > 0.05
        {
            self.custom_scrollbar_active = active;
            self.custom_scrollbar_inset_px = clamped_inset;
            self.last_minimap_sig = snapshot_minimap_signature(&self.snapshot);
            self.last_overlay_scroll_pos = self.scroll_pos_lines();
            if active {
                self.scrollbar_hovered = false;
                self.scrollbar_dragging = false;
                self.scrollbar_active = false;
                self.scrollbar_idle_task = None;
            }
            cx.notify();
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

    fn step_scroll_axis_inner(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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

    /// Pulls the latest snapshot from the bound worker immediately (e.g. after toggling an
    /// OSC 133 command block collapse state).
    pub fn refresh_snapshot_from_worker(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            let _ = worker.take_dirty();
            self.snapshot = worker.latest_snapshot();
            self.reconcile_external_snapshot_scroll();
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    /// Binds (or rebinds after reconnect) this pane to a live [`SessionWorkerHandle`] and
    /// starts its zero-copy dirty-snapshot wakeup pump.
    pub fn bind_worker(
        &mut self,
        worker: SessionWorkerHandle,
        dirty_notify: Arc<Notify>,
        cx: &mut Context<Self>,
    ) {
        worker.set_visible(self.is_visible);
        self.snapshot = worker.latest_snapshot();
        self.snap_scroll_to_snapshot();
        self.last_blocks_fp = visible_blocks_fingerprint(&self.snapshot.visible_blocks);
        self.last_cursor_sig = if self.is_focused
            && self.is_visible
            && (worker.active_hooks_bits() & HookFlags::ON_INTELLISENSE.bits()) != 0
        {
            let prompt = worker.latest_prompt_snapshot();
            compute_cursor_signature(&self.snapshot, prompt.as_ref())
        } else {
            None
        };
        self.last_minimap_sig = snapshot_minimap_signature(&self.snapshot);
        self.last_overlay_scroll_pos = self.scroll_pos_lines();
        self.worker = Some(worker);
        self.initial_layout_done = false;
        self.pending_resize = None;
        self.cache.borrow_mut().clear();

        let task = cx.spawn(async move |this, cx| {
            loop {
                dirty_notify.notified().await;
                let still_alive = this
                    .update(cx, |pane, cx| {
                        let Some(worker) = &pane.worker else {
                            return;
                        };
                        if worker.take_dirty() {
                            pane.snapshot = worker.latest_snapshot();
                            pane.reconcile_external_snapshot_scroll();
                            pane.sync_workbench_overlays_if_changed(cx);
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });
        self.dirty_pump_task = Some(task);
        cx.notify();
    }

    /// Updates theme, motion policy, and terminal settings pushed from the workbench.
    pub fn update_appearance(
        &mut self,
        theme: Arc<ResolvedTheme>,
        motion: MotionPolicy,
        terminal_settings: TerminalSettings,
        bold_as_bright: bool,
        cx: &mut Context<Self>,
    ) {
        let next_reduce_motion = cx.reduce_motion();
        let blink_changed = self.terminal_settings.cursor_blink != terminal_settings.cursor_blink
            || self.terminal_settings.cursor_blink_style != terminal_settings.cursor_blink_style
            || self.terminal_settings.cursor_blink_rate_ms
                != terminal_settings.cursor_blink_rate_ms
            || self.motion.cursor_tick_interval != motion.cursor_tick_interval
            || self.motion.smooth_cursor_breathing != motion.smooth_cursor_breathing
            || self.motion.effective_reduced_motion != motion.effective_reduced_motion
            || self.motion.enabled != motion.enabled
            || self.motion.max_fps != motion.max_fps
            || self.reduce_motion != next_reduce_motion;

        self.theme = theme;
        self.motion = motion;
        self.terminal_settings = terminal_settings;
        self.bold_as_bright = bold_as_bright;
        self.reduce_motion = next_reduce_motion;

        if !self.motion.allows_smooth_scrolling() || self.reduce_motion {
            let max_history = self.snapshot.history_size;
            let snapped = (self.scroll_axis.target.round().max(0.0) as usize).min(max_history);
            if snapped != self.snapshot.display_offset
                && let Some(worker) = &self.worker
            {
                let delta = snapped as i32 - self.snapshot.display_offset as i32;
                worker.with_engine(|engine| engine.scroll_lines(delta));
                self.snapshot = worker.latest_snapshot();
            }
            self.snap_scroll_to_snapshot();
        }

        if !self.motion.should_animate_control() || self.reduce_motion {
            self.scrollbar_idle_task = None;
            self.scrollbar_active = false;
            let (alpha, width) = compute_scrollbar_target(
                self.snapshot.history_size,
                self.snapshot.display_offset,
                self.scrollbar_hovered,
                self.scrollbar_dragging,
                false,
                &self.motion,
                self.reduce_motion,
            );
            self.scrollbar_opacity.snap(alpha);
            self.scrollbar_width.snap(width);
        }

        if blink_changed {
            self.cursor_phase_start = Instant::now();
            self.sync_blink_timer(cx);
        }
        cx.notify();
    }

    /// Updates pane focus and tab visibility, gating both worker dirty wakeups and the
    /// cursor blink timer so hidden or unfocused panes consume 0 CPU.
    pub fn set_focus_and_visibility(
        &mut self,
        focused: bool,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = self.is_focused != focused || self.is_visible != visible;
        let became_visible = !self.is_visible && visible;
        self.is_focused = focused;
        self.is_visible = visible;
        self.reduce_motion = cx.reduce_motion();

        if let Some(worker) = &self.worker {
            worker.set_visible(visible);
            if became_visible {
                let _ = worker.take_dirty();
                self.snapshot = worker.latest_snapshot();
            }
        }

        if focused {
            self.cursor_phase_start = Instant::now();
        } else if self.pane_context_menu.take().is_some() {
            cx.notify();
        }
        if changed {
            if focused && visible {
                self.last_cursor_sig = None;
            }
            self.sync_blink_timer(cx);
            cx.notify();
        }
    }

    pub fn set_sidebar_animating(&mut self, animating: bool, cx: &mut Context<Self>) {
        let was_animating = self.sidebar_animating;
        self.sidebar_animating = animating;
        if animating {
            self.pending_resize = None;
        } else if was_animating {
            cx.notify();
        }
    }

    pub fn set_suppress_scroll(&mut self, suppress: bool) {
        self.suppress_scroll = suppress;
    }

    /// Encodes and forwards a keyboard/text/paste/mouse event to the live PTY worker.
    ///
    /// Lock-free on the hot path (`display_offset == 0`): reads the mirrored `TermMode`
    /// atomics directly via [`SessionWorkerHandle::encode_input`] without touching the
    /// engine mutex even during high-bandwidth output floods!
    pub fn send_input(&mut self, event: &TerminalInputEvent, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let resets_scroll = matches!(
            event,
            TerminalInputEvent::Key { .. }
                | TerminalInputEvent::Text(_)
                | TerminalInputEvent::Paste(_)
                | TerminalInputEvent::RawBytes(_)
        );

        let had_subpixel_scroll =
            resets_scroll && (self.scroll_axis.current > 0.0 || self.scroll_axis.target > 0.0);
        let scrolled_back =
            if resets_scroll && (self.snapshot.display_offset > 0 || had_subpixel_scroll) {
                worker.with_engine(|engine| {
                    if engine.display_offset() > 0 {
                        engine.scroll_to_bottom();
                        true
                    } else {
                        false
                    }
                })
            } else {
                false
            };

        if resets_scroll {
            self.cursor_phase_start = Instant::now();
            self.scroll_axis.snap(0.0);
            self.scroll_last_step_at = None;
            self.scroll_wake_task = None;
            self.last_synced_display_offset = 0;
            self.overscan_top_cache = None;
            self.last_overlay_scroll_y = 0.0;
        }

        let encoded = worker.encode_input(event);
        if !encoded.is_empty() {
            worker.write_bytes(encoded);
        }

        if scrolled_back || had_subpixel_scroll {
            if scrolled_back {
                self.snapshot = worker.latest_snapshot();
            }
            self.snap_scroll_to_snapshot();
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    /// Returns the currently selected terminal text, if any.
    pub fn selected_text(&self) -> Option<String> {
        let worker = self.worker.as_ref()?;
        worker.with_engine(|engine| engine.selected_text())
    }

    /// Returns `true` when a non-empty text selection is active in this pane.
    pub fn has_selection(&self) -> bool {
        let Some(worker) = self.worker.as_ref() else {
            return false;
        };
        worker.with_engine(|engine| engine.has_selection())
    }

    /// Clears the active text selection, if any.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            let had = worker.with_engine(|engine| {
                let had = engine.has_selection();
                engine.clear_selection();
                had
            });
            if had {
                self.snapshot = worker.latest_snapshot();
                cx.notify();
            }
        }
    }

    /// Returns the active selected text (if non-empty) and clears the selection.
    pub fn copy_selection_and_clear(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let worker = self.worker.as_ref()?;
        let text = worker.with_engine(|engine| {
            let text = engine.selected_text();
            if text.as_ref().is_some_and(|s| !s.is_empty()) {
                engine.clear_selection();
            }
            text
        })?;
        if text.is_empty() {
            return None;
        }
        self.snapshot = worker.latest_snapshot();
        cx.notify();
        Some(text)
    }

    /// Selects all retained scrollback history and visible screen content.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.select_all();
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    /// Pastes `text` into this pane honoring bracketed-paste mode and newline normalization.
    pub fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.send_input(&TerminalInputEvent::Paste(text), cx);
    }

    /// Dismisses the inline terminal right-click context menu if currently open.
    pub fn dismiss_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pane_context_menu.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Scrolls the viewport so monotonic `abs_line` is visible (centering it when off-screen).
    pub fn scroll_to_abs_line(&mut self, abs_line: u64, cx: &mut Context<Self>) {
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

    /// Jumps directly to scrollback `display_offset` (`0` = live bottom; used by minimap scrubbing).
    pub fn set_scroll_offset(&mut self, display_offset: usize, cx: &mut Context<Self>) {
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
    fn smooth_scrolling_active(&self) -> bool {
        !self.in_alt_screen() && !self.reduce_motion && self.motion.allows_smooth_scrolling()
    }

    #[inline]
    fn scroll_line_epsilons(&self) -> (f32, f32) {
        let lh = self.current_metrics().line_height.max(12.0);
        (
            (0.25 / lh).clamp(0.005, 0.025),
            (2.0 / lh).clamp(0.05, 0.25),
        )
    }

    fn snap_scroll_to_snapshot(&mut self) {
        self.scroll_axis.snap(self.snapshot.display_offset as f32);
        self.last_synced_display_offset = self.snapshot.display_offset;
        self.scroll_last_step_at = None;
        self.scroll_wake_task = None;
        self.overscan_top_cache = None;
        self.last_overlay_scroll_y = 0.0;
        self.last_overlay_scroll_pos = self.snapshot.display_offset as f32;
    }

    fn reconcile_external_snapshot_scroll(&mut self) {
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
            let ext_delta =
                self.snapshot.display_offset as i64 - self.last_synced_display_offset as i64;
            self.scroll_axis.shift(ext_delta as f32, 0.0, max_history);
            self.last_synced_display_offset = self.snapshot.display_offset;
            self.overscan_top_cache = None;
        }
    }

    /// Synchronizes the terminal engine's integer `display_offset` to `scroll_axis.current.floor()`.
    ///
    /// Returns `true` when visible OSC 133 command blocks or focused IntelliSense cursor state
    /// changed so callers inside `render` can defer `on_overlay_sync` safely.
    fn sync_engine_to_scroll_floor_inner(&mut self) -> bool {
        let Some(worker) = self.worker.clone() else {
            return false;
        };
        let max_history = self.snapshot.history_size;
        let base = (self.scroll_axis.current.max(0.0).floor() as usize).min(max_history);
        let current_offset = self.snapshot.display_offset;
        if base == current_offset {
            return false;
        }
        let delta = base as i32 - current_offset as i32;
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

        let blocks_fp = visible_blocks_fingerprint(&self.snapshot.visible_blocks);
        let blocks_changed = blocks_fp != self.last_blocks_fp;
        self.last_blocks_fp = blocks_fp;

        let intellisense_active = self.is_focused
            && self.is_visible
            && (worker.active_hooks_bits() & HookFlags::ON_INTELLISENSE.bits()) != 0;
        let cursor_sig = if intellisense_active {
            let prompt = worker.latest_prompt_snapshot();
            compute_cursor_signature(&self.snapshot, prompt.as_ref())
        } else {
            None
        };
        let cursor_changed = intellisense_active && cursor_sig != self.last_cursor_sig;
        self.last_cursor_sig = cursor_sig;

        let minimap_sig = snapshot_minimap_signature(&self.snapshot);
        let minimap_changed = self.custom_scrollbar_active && minimap_sig != self.last_minimap_sig;
        self.last_minimap_sig = minimap_sig;

        let context_menu_blur_active = should_sync_context_menu_backdrop_blur(
            self.pane_context_menu.is_some(),
            self.theme.components.acrylic_blur,
        );

        blocks_changed || cursor_changed || minimap_changed || context_menu_blur_active
    }

    fn sync_engine_to_scroll_floor(&mut self, cx: &mut Context<Self>) {
        if self.sync_engine_to_scroll_floor_inner()
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
    }

    fn ensure_overscan_top_row(&mut self) -> Option<Arc<pawsh_core::TerminalRow>> {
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
        if self.worker.is_none() {
            return;
        }
        if self.smooth_scrolling_active() {
            let page = self.snapshot.size.rows.max(1) as f32;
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
        if self.worker.is_none() {
            return;
        }
        if self.smooth_scrolling_active() {
            let page = self.snapshot.size.rows.max(1) as f32;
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
            let page = self.snapshot.size.rows.max(1) as f32;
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
    fn scrollbar_right_inset(&self) -> f32 {
        self.active_env_style
            .as_ref()
            .filter(|s| s.border_color.is_some() && s.border_width_px > 0.1)
            .map_or(0.0, |s| s.border_width_px.clamp(1.0, 4.0) + 1.0)
    }

    fn is_in_scrollbar_zone(&self, window_pos: Point<Pixels>) -> bool {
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

    fn sync_scrollbar_targets(&mut self, cx: &Context<Self>) {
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

    fn wake_scrollbar(&mut self, cx: &mut Context<Self>) {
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

    fn scroll_to_scrollbar_y(&mut self, window_y: Pixels, cx: &mut Context<Self>) {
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
        let target_offset = ((1.0 - frac) * max_offset as f32).round() as usize;
        let current_offset = self.snapshot.display_offset;
        let delta = target_offset as i32 - current_offset as i32;
        if delta == 0 {
            return;
        }
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.scroll_lines(delta));
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    /// Resolves the effective [`CursorBlinkStyle`] honoring `cursor_blink`, `MotionPolicy`,
    /// and OS `reduce_motion`.
    #[inline]
    fn effective_blink_style(&self, reduce_motion: bool) -> CursorBlinkStyle {
        resolve_effective_blink_style(
            self.terminal_settings.cursor_blink,
            self.terminal_settings.cursor_blink_style,
            &self.motion,
            reduce_motion,
        )
    }

    /// Starts or cancels the per-pane cursor blink timer.
    ///
    /// Runs ONLY when this pane is focused, visible, `effective_blink_style()` is blinking
    /// (`Solid` schedules **0** background timers), and OS/policy `reduce_motion` is disabled.
    fn sync_blink_timer(&mut self, cx: &mut Context<Self>) {
        let style = self.effective_blink_style(self.reduce_motion);
        let rate_ms = self.terminal_settings.cursor_blink_rate_ms;

        if !self.is_focused
            || !self.is_visible
            || self.reduce_motion
            || self.motion.effective_reduced_motion
        {
            self.blink_task = None;
            return;
        }

        let Some(interval) = resolve_cursor_tick_interval(style, rate_ms, &self.motion) else {
            // `CursorBlinkStyle::Solid` -> 0 idle wakeups!
            self.blink_task = None;
            return;
        };

        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |pane, cx| {
                        let reduced = cx.reduce_motion();
                        if !pane.is_focused
                            || !pane.is_visible
                            || !pane.effective_blink_style(reduced).is_blinking()
                            || reduced
                            || pane.motion.effective_reduced_motion
                        {
                            return;
                        }
                        if pane.snapshot.display_offset == 0 && pane.snapshot.cursor.visible {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        });
        self.blink_task = Some(task);
    }

    fn ensure_font_bundle(&mut self, window: &Window) -> Arc<ResolvedFontBundle> {
        let chain = self.terminal_settings.font_chain();
        let key = FontConfigKey::new(
            chain,
            self.terminal_settings.font_size,
            self.terminal_settings.line_height,
        );
        if self.font_key.as_ref() == Some(&key)
            && let Some(bundle) = &self.font_bundle
        {
            return Arc::clone(bundle);
        }

        let bundle = ResolvedFontBundle::resolve(
            &key.chain,
            self.terminal_settings.font_size,
            self.terminal_settings.line_height,
            window,
        );
        self.font_key = Some(key);
        self.font_bundle = Some(Arc::clone(&bundle));
        bundle
    }

    fn current_metrics(&self) -> CellMetrics {
        if let Some(bundle) = &self.font_bundle {
            return bundle.metrics;
        }
        let sz = self.terminal_settings.font_size.clamp(9.0, 32.0);
        let lh = (sz * self.terminal_settings.line_height.clamp(1.0, 1.8)).ceil();
        CellMetrics {
            cell_width: sz * 0.6,
            line_height: lh,
            font_size: sz,
        }
    }

    fn local_cell_for_window_pos(&self, window_pos: Point<Pixels>) -> (u16, u16) {
        let bounds = self.bounds_cell.get();
        let local = point(
            window_pos.x - bounds.origin.x,
            window_pos.y - bounds.origin.y - px(self.scroll_offset_y()),
        );
        let metrics = self.current_metrics();
        let padding = self.theme.surface_style.terminal_padding;
        pixel_to_cell(
            local,
            metrics,
            padding,
            self.snapshot.size.cols,
            self.snapshot.size.rows,
        )
    }

    fn schedule_resize(&mut self, measured: TerminalSize, cx: &mut Context<Self>) {
        if self.sidebar_animating {
            self.pending_resize = None;
            return;
        }

        if measured == self.snapshot.size {
            self.pending_resize = None;
            return;
        }

        if !self.initial_layout_done {
            self.initial_layout_done = true;
            self.pending_resize = None;
            self.apply_resize_now(measured, cx);
            return;
        }

        if self
            .pending_resize
            .as_ref()
            .is_some_and(|(target, _)| *target == measured)
        {
            return;
        }

        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_DEBOUNCE).await;
            let _ = this.update(cx, |pane, cx| {
                if pane.sidebar_animating {
                    return;
                }
                let matches = pane
                    .pending_resize
                    .as_ref()
                    .is_some_and(|(target, _)| *target == measured);
                if !matches {
                    return;
                }
                pane.pending_resize = None;
                pane.apply_resize_now(measured, cx);
            });
        });
        self.pending_resize = Some((measured, task));
    }

    fn apply_resize_now(&mut self, measured: TerminalSize, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.resize(measured);
            self.snapshot = worker.latest_snapshot();
            self.reconcile_external_snapshot_scroll();
            if let Some(cb) = &self.on_size_changed {
                cb(self.session_id, measured, cx);
            }
            cx.notify();
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane_context_menu = None;
        (self.action_sink)(HostAction::FocusPane(self.pane_id), window, cx);
        (self.action_sink)(HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        // Lock-free atomic read of terminal mouse reporting flags!
        let mode = worker.mode_flags();
        let mouse_reporting = mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) && !event.modifiers.shift;

        // Grabbing the right-edge overlay scrollbar drags scrollback directly without starting
        // a terminal text selection.
        if !mouse_reporting && self.is_in_scrollbar_zone(event.position) {
            self.scrollbar_dragging = true;
            self.scrollbar_hovered = true;
            self.wake_scrollbar(cx);
            self.scroll_to_scrollbar_y(event.position.y, cx);
            cx.notify();
            return;
        }

        // Freeze any in-flight smooth wheel coast immediately so text stays steady under selection.
        if !mouse_reporting && self.scroll_axis.animating {
            self.scroll_axis.snap(self.scroll_axis.current);
            self.scroll_wake_task = None;
            self.scroll_last_step_at = None;
        }

        if mouse_reporting {
            self.reported_mouse_button = Some(TermMouseButton::Left);
            self.last_reported_mouse_cell = Some((col, row));
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Left),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
            };
            self.send_input(&input, cx);
            return;
        }

        worker.with_engine(|engine| match event.click_count {
            0 | 1 => {
                if event.modifiers.alt {
                    engine.start_block_selection_at(col as usize, row as usize);
                } else {
                    engine.start_selection_at(col as usize, row as usize);
                }
            }
            2 => {
                engine.select_word(col as usize, row as usize);
            }
            _ => {
                engine.select_line(row as usize);
            }
        });

        // Keep dragging enabled for single, double (word), AND triple (line) clicks so users
        // can drag-extend word/line selections and `copy_on_select` fires on mouse-up.
        self.dragging_selection = true;
        self.last_drag_cell = Some((col, row));
        self.snapshot = worker.latest_snapshot();
        cx.notify();
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.action_sink)(HostAction::FocusPane(self.pane_id), window, cx);
        (self.action_sink)(HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let mode = worker.mode_flags();
        let mouse_reporting = mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) && !event.modifiers.shift;

        if mouse_reporting {
            self.pane_context_menu = None;
            self.reported_mouse_button = Some(TermMouseButton::Right);
            self.last_reported_mouse_cell = Some((col, row));
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Right),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
            };
            self.send_input(&input, cx);
            return;
        }

        match self.terminal_settings.right_click_action {
            RightClickAction::ContextMenu => {
                let bounds = self.bounds_cell.get();
                let local = point(
                    event.position.x - bounds.origin.x,
                    event.position.y - bounds.origin.y,
                );
                self.pane_context_menu = Some(local);
                if should_sync_context_menu_backdrop_blur(true, self.theme.components.acrylic_blur)
                    && let Some(cb) = &self.on_overlay_sync
                {
                    cb(cx);
                }
                cx.notify();
            }
            RightClickAction::QuickCopyPaste => {
                self.pane_context_menu = None;
                if let Some(text) = self.copy_selection_and_clear(cx) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                } else if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    self.paste_text(text, cx);
                }
            }
            RightClickAction::Paste => {
                self.pane_context_menu = None;
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    self.paste_text(text, cx);
                }
            }
        }
    }

    fn on_middle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane_context_menu = None;
        (self.action_sink)(HostAction::FocusPane(self.pane_id), window, cx);
        (self.action_sink)(HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let mode = worker.mode_flags();
        let mouse_reporting = mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) && !event.modifiers.shift;

        if mouse_reporting {
            self.reported_mouse_button = Some(TermMouseButton::Middle);
            self.last_reported_mouse_cell = Some((col, row));
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Middle),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
            };
            self.send_input(&input, cx);
            return;
        }

        if self.terminal_settings.middle_click_paste
            && let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
            && !text.is_empty()
        {
            self.paste_text(text, cx);
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar_dragging {
            if event.pressed_button == Some(MouseButton::Left) {
                self.scroll_to_scrollbar_y(event.position.y, cx);
            } else {
                self.scrollbar_dragging = false;
                self.wake_scrollbar(cx);
                cx.notify();
            }
            return;
        }

        // Forward terminal mouse drag / motion events when mouse reporting is active.
        if let Some(worker) = self.worker.clone() {
            let mode = worker.mode_flags();
            if let Some(btn) = self.reported_mouse_button {
                if mode.intersects(TerminalModeFlags::MOUSE_DRAG | TerminalModeFlags::MOUSE_MOTION)
                {
                    let cell = self.local_cell_for_window_pos(event.position);
                    if self.last_reported_mouse_cell != Some(cell) {
                        self.last_reported_mouse_cell = Some(cell);
                        let input = TerminalInputEvent::Mouse {
                            kind: MouseEventKind::Drag,
                            button: Some(btn),
                            col: cell.0,
                            row: cell.1,
                            modifiers: gpui_to_term_modifiers(event.modifiers),
                        };
                        self.send_input(&input, cx);
                    }
                }
                return;
            }
            if !self.dragging_selection
                && !event.modifiers.shift
                && mode.contains(TerminalModeFlags::MOUSE_MOTION)
            {
                let cell = self.local_cell_for_window_pos(event.position);
                if self.last_reported_mouse_cell != Some(cell) {
                    self.last_reported_mouse_cell = Some(cell);
                    let input = TerminalInputEvent::Mouse {
                        kind: MouseEventKind::Move,
                        button: None,
                        col: cell.0,
                        row: cell.1,
                        modifiers: gpui_to_term_modifiers(event.modifiers),
                    };
                    self.send_input(&input, cx);
                }
            }
        }

        if !self.dragging_selection {
            let hovered = self.is_in_scrollbar_zone(event.position);
            if hovered != self.scrollbar_hovered {
                self.scrollbar_hovered = hovered;
                self.sync_scrollbar_targets(cx);
                cx.notify();
            }
            return;
        }

        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }

        // Auto-scroll scrollback when dragging selection past the top or bottom pane edges.
        let bounds = self.bounds_cell.get();
        let padding = self.theme.surface_style.terminal_padding;
        let top_edge = f32::from(bounds.origin.y) + padding;
        let bottom_edge = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - padding;
        let py = f32::from(event.position.y);
        let desired_dir = if !self.in_alt_screen() && py < top_edge {
            1
        } else if !self.in_alt_screen() && py > bottom_edge {
            -1
        } else {
            0
        };
        self.set_drag_autoscroll(desired_dir, cx);

        let cell = self.local_cell_for_window_pos(event.position);
        if self.last_drag_cell == Some(cell) {
            return;
        }
        self.last_drag_cell = Some(cell);

        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| {
                engine.update_selection_at(cell.0 as usize, cell.1 as usize);
            });
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    fn set_drag_autoscroll(&mut self, dir: i32, cx: &mut Context<Self>) {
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

    fn finish_selection(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.drag_autoscroll_dir != 0 || self.drag_autoscroll_task.is_some() {
            self.drag_autoscroll_dir = 0;
            self.drag_autoscroll_task = None;
        }
        if self.scrollbar_dragging {
            self.scrollbar_dragging = false;
            if self.smooth_scrolling_active() {
                let max_history = self.snapshot.history_size as f32;
                let (pos_eps, vel_eps) = self.scroll_line_epsilons();
                let rounded = self.scroll_axis.current.round().clamp(0.0, max_history);
                self.scroll_axis
                    .set_target(rounded, 0.0, max_history, pos_eps, vel_eps);
                if self.scroll_axis.animating {
                    self.scroll_last_step_at = Some(cx.background_executor().now());
                }
            }
            self.wake_scrollbar(cx);
            changed = true;
        }
        if self.dragging_selection {
            self.dragging_selection = false;
            self.last_drag_cell = None;
            if self.terminal_settings.copy_on_select
                && let Some(text) = self.selected_text()
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.reported_mouse_button == Some(TermMouseButton::Left) {
            self.reported_mouse_button = None;
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(TermMouseButton::Left),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
            };
            self.send_input(&input, cx);
        }
        self.finish_selection(cx);
    }

    fn on_aux_mouse_up(
        &mut self,
        expected: TermMouseButton,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if self.reported_mouse_button == Some(expected) {
            self.reported_mouse_button = None;
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(expected),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
            };
            self.send_input(&input, cx);
        }
    }

    fn render_context_menu(
        &self,
        local_pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme.as_ref();
        let bounds = self.bounds_cell.get();
        let pane_w = f32::from(bounds.size.width).max(220.0);
        let pane_h = f32::from(bounds.size.height).max(200.0);
        let menu_w = 196.0f32;
        let menu_h = 176.0f32;

        let x = f32::from(local_pos.x).clamp(6.0, (pane_w - menu_w - 6.0).max(6.0));
        let y = f32::from(local_pos.y).clamp(6.0, (pane_h - menu_h - 6.0).max(6.0));

        let has_sel = self.has_selection();
        let (copy_hint, paste_hint, find_hint) = if cfg!(target_os = "macos") {
            ("⌘C", "⌘V", "⌘F")
        } else {
            ("Ctrl+Shift+C", "Ctrl+Shift+V", "Ctrl+Shift+F")
        };

        let copy_row = context_menu_item(
            ("pane-ctx-copy", self.pane_id.as_u64()),
            IconName::Copy,
            pawsh_core::t("core.context_menu.copy").into_owned(),
            Some(copy_hint),
            has_sel,
            theme,
            cx.listener(|this, _, _, cx| {
                this.pane_context_menu = None;
                if let Some(text) = this.copy_selection_and_clear(cx) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                cx.notify();
            }),
        );

        let paste_row = context_menu_item(
            ("pane-ctx-paste", self.pane_id.as_u64()),
            IconName::Download,
            pawsh_core::t("core.context_menu.paste").into_owned(),
            Some(paste_hint),
            true,
            theme,
            cx.listener(|this, _, _, cx| {
                this.pane_context_menu = None;
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    this.paste_text(text, cx);
                }
                cx.notify();
            }),
        );

        let select_all_row = context_menu_item(
            ("pane-ctx-select-all", self.pane_id.as_u64()),
            IconName::Check,
            pawsh_core::t("core.context_menu.select_all").into_owned(),
            None,
            true,
            theme,
            cx.listener(|this, _, _, cx| {
                this.pane_context_menu = None;
                this.select_all(cx);
            }),
        );

        let find_row = context_menu_item(
            ("pane-ctx-find", self.pane_id.as_u64()),
            IconName::Search,
            pawsh_core::t("core.context_menu.find").into_owned(),
            Some(find_hint),
            true,
            theme,
            cx.listener(|this, _, window, cx| {
                this.pane_context_menu = None;
                (this.action_sink)(
                    HostAction::InvokeCommand(CommandId::new("search.open")),
                    window,
                    cx,
                );
                cx.notify();
            }),
        );

        let clear_row = context_menu_item(
            ("pane-ctx-clear", self.pane_id.as_u64()),
            IconName::Trash,
            pawsh_core::t("core.context_menu.clear_scrollback").into_owned(),
            None,
            true,
            theme,
            cx.listener(|this, _, _, cx| {
                this.pane_context_menu = None;
                this.clear_scrollback(cx);
            }),
        );

        let ct = &theme.components;
        let surface = div()
            .id(("terminal-pane-context-menu", self.pane_id.as_u64()))
            .relative()
            .w_full()
            .p(px(4.0))
            .rounded(px(ct.radius_md))
            .overflow_hidden()
            .when(!ct.acrylic_blur, |d| d.bg(ct.popover_bg))
            .border_1()
            .border_color(ct.border_overlay)
            .shadow(ct.popover_shadow(&self.motion))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .cursor_default()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingPopover, ct.popover_bg, ct)
                    .radius(ct.radius_md),
            )
            .when(!ct.acrylic_blur, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(1.0))
                        .bg(ct.specular_rim),
                )
            })
            .child(copy_row)
            .child(paste_row)
            .child(select_all_row)
            .child(div().w_full().h(px(1.0)).my(px(3.0)).bg(ct.border_divider))
            .child(find_row)
            .child(clear_row);

        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .child(surface)
            .into_any_element()
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.suppress_scroll {
            return;
        }

        let Some(worker) = self.worker.clone() else {
            return;
        };
        let mode = worker.mode_flags();
        let metrics = self.current_metrics();

        if mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) || mode.contains(TerminalModeFlags::ALT_SCREEN)
        {
            let delta_lines = self.scroll_acc.consume(
                event.delta,
                event.touch_phase,
                metrics.line_height,
                Instant::now(),
            );
            if delta_lines == 0 {
                return;
            }
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let button = if delta_lines > 0 {
                TermMouseButton::WheelUp
            } else {
                TermMouseButton::WheelDown
            };
            let steps = delta_lines.unsigned_abs().min(6);
            for _ in 0..steps {
                let input = TerminalInputEvent::Mouse {
                    kind: MouseEventKind::Press,
                    button: Some(button),
                    col,
                    row,
                    modifiers: pawsh_core::Modifiers::empty(),
                };
                self.send_input(&input, cx);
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
                if matches!(event.touch_phase, TouchPhase::Ended) {
                    self.scroll_axis.snap(next);
                    self.scroll_axis
                        .set_target(next.round(), 0.0, max_history, pos_eps, vel_eps);
                    if self.scroll_axis.animating {
                        self.scroll_last_step_at = Some(now);
                    }
                } else {
                    self.scroll_axis.snap(next);
                    self.scroll_wake_task = None;
                    self.scroll_last_step_at = None;
                }
                self.sync_engine_to_scroll_floor(cx);
                self.wake_scrollbar(cx);
                cx.notify();
            }
        }
    }

    fn on_external_paths_hover(
        &mut self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_hovering = self.is_file_drag_over;
        self.is_file_drag_over = true;

        // Keep `is_file_drag_over` steady while the user holds files stationary over this pane
        // (`cx.has_active_drag()` + cursor inside pane bounds), clearing promptly once the drag
        // leaves the pane or finishes without dropping.
        if !was_hovering || self.drag_clear_task.is_none() {
            let pane_id = self.pane_id;
            let session_id = self.session_id;
            let on_hover = self.on_file_hover.clone();
            let window_handle = window.window_handle();
            self.drag_clear_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let mut keep_watching = false;
                    let ok = window_handle
                        .update(cx, |_, window, cx| {
                            let _ = this.update(cx, |pane, cx| {
                                if !pane.is_file_drag_over {
                                    return;
                                }
                                let still_dragging = cx.has_active_drag();
                                let cursor_inside =
                                    pane.bounds_cell.get().contains(&window.mouse_position());
                                if still_dragging && cursor_inside {
                                    keep_watching = true;
                                } else {
                                    pane.is_file_drag_over = false;
                                    pane.drag_clear_task = None;
                                    if let Some(cb) = &on_hover {
                                        cb(pane_id, session_id, false, 0, window, cx);
                                    }
                                    cx.notify();
                                }
                            });
                        })
                        .is_ok();
                    if !ok || !keep_watching {
                        break;
                    }
                }
            }));
        }

        if !was_hovering {
            if let Some(cb) = &self.on_file_hover {
                cb(self.pane_id, self.session_id, true, count, window, cx);
            }
            cx.notify();
        }
    }

    fn on_external_paths_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_clear_task = None;
        let was_hovering = self.is_file_drag_over;
        self.is_file_drag_over = false;
        if was_hovering && let Some(cb) = &self.on_file_hover {
            cb(self.pane_id, self.session_id, false, 0, window, cx);
        }

        let dropped: Vec<_> = paths.paths().to_vec();
        if dropped.is_empty() {
            cx.notify();
            return;
        }

        if self.is_local {
            let escaped = dropped
                .iter()
                .map(|p| shell_quote_local_path(p))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !escaped.is_empty() {
                self.send_input(&TerminalInputEvent::Paste(escaped), cx);
            }
        } else {
            (self.action_sink)(
                HostAction::ExternalFilesDropped {
                    pane_id: self.pane_id,
                    session_id: self.session_id,
                    paths: dropped,
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn is_focused_for_test(&self) -> bool {
        self.is_focused
    }

    #[cfg(test)]
    pub(crate) fn is_scroll_suppressed_for_test(&self) -> bool {
        self.suppress_scroll
    }

    #[cfg(test)]
    pub(crate) fn simulate_left_click_for_test(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_mouse_down(&MouseDownEvent::default(), window, cx);
    }

    #[cfg(test)]
    pub(crate) fn fire_callbacks_for_test(
        &mut self,
        size: TerminalSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(cb) = &self.on_size_changed {
            cb(self.session_id, size, cx);
        }
        if let Some(cb) = &self.on_file_hover {
            cb(self.pane_id, self.session_id, true, 1, window, cx);
        }
        if let Some(cb) = &self.on_overlay_sync {
            cb(cx);
        }
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let font_bundle = self.ensure_font_bundle(window);
        let reduce_motion = cx.reduce_motion();
        self.reduce_motion = reduce_motion;

        // Advance sub-pixel terminal smooth-scroll axis when animating (skipping if parent
        // workbench already advanced this exact frame via `advance_scroll_for_frame`).
        let mut defer_overlay_sync = if self.scroll_advanced_this_frame {
            self.scroll_advanced_this_frame = false;
            false
        } else {
            self.step_scroll_axis_inner(window, cx)
        };

        let frac_lines = if self.in_alt_screen() || self.snapshot.history_size == 0 {
            0.0
        } else {
            (self.scroll_axis.current - self.snapshot.display_offset as f32).clamp(0.0, 1.0)
        };
        let overscan_top_row = if frac_lines > 0.001 {
            self.ensure_overscan_top_row()
        } else {
            None
        };
        let scroll_offset_y = if overscan_top_row.is_some() {
            frac_lines * font_bundle.metrics.line_height
        } else {
            0.0
        };
        let scroll_pos_lines = if self.in_alt_screen() || self.snapshot.history_size == 0 {
            0.0
        } else {
            self.scroll_axis.current
        };

        if (self.last_blocks_fp != 0 || self.custom_scrollbar_active)
            && (scroll_offset_y - self.last_overlay_scroll_y).abs() > 0.05
        {
            self.last_overlay_scroll_y = scroll_offset_y;
            defer_overlay_sync = true;
        }
        if self.custom_scrollbar_active
            && (scroll_pos_lines - self.last_overlay_scroll_pos).abs() > 0.05
        {
            self.last_overlay_scroll_pos = scroll_pos_lines;
            defer_overlay_sync = true;
        }
        if defer_overlay_sync && let Some(cb) = self.on_overlay_sync.clone() {
            window.defer(cx, move |_, cx| {
                cb(cx);
            });
        }

        let blink_style = self.effective_blink_style(reduce_motion);
        let cursor_alpha = blink_style.opacity_at(
            self.cursor_phase_start.elapsed().as_secs_f32(),
            self.terminal_settings.cursor_blink_rate_ms,
            reduce_motion || self.motion.effective_reduced_motion,
        );

        let weak = cx.weak_entity();
        let app_handle = cx.to_async();

        // Compute responsive Light/Dark-aware background watermark painted behind terminal text.
        // Per-session watermark (`pawsh.tabs`) takes precedence over environment-isolation watermark
        // and can explicitly suppress it via `enabled: false`.
        let (watermark, watermark_scale) = if let Some(session_wm) = &self.session_watermark {
            if session_wm.is_visible() {
                let clamped = session_wm.clamped();
                let base_rgb = clamped.color.unwrap_or(self.theme.palette.colors.accent);
                let (wm_rgb, wm_alpha) = if self.theme.palette.is_light {
                    (
                        base_rgb.lerp(RgbColor::new(24, 28, 42), 0.30),
                        (clamped.opacity * 1.45).clamp(0.04, SessionWatermark::MAX_OPACITY),
                    )
                } else {
                    (
                        base_rgb,
                        clamped.opacity.clamp(0.03, SessionWatermark::MAX_OPACITY),
                    )
                };
                (
                    Some((
                        SharedString::from(clamped.text.trim().to_string()),
                        rgb_to_hsla(wm_rgb, wm_alpha),
                    )),
                    clamped.font_scale,
                )
            } else {
                (None, 1.0)
            }
        } else {
            let wm = self.active_env_style.as_ref().and_then(|env_style| {
                let text = env_style.watermark_text.as_deref()?.trim();
                if text.is_empty() || env_style.watermark_opacity <= 0.001 {
                    return None;
                }
                let clamped = env_style.clamped();
                let base_rgb = clamped
                    .border_color
                    .or(clamped.titlebar_tint)
                    .unwrap_or(self.theme.palette.colors.accent);
                let (wm_rgb, wm_alpha) = if self.theme.palette.is_light {
                    (
                        base_rgb.lerp(RgbColor::new(24, 28, 42), 0.30),
                        (clamped.watermark_opacity * 1.45).clamp(0.05, 0.14),
                    )
                } else {
                    (base_rgb, clamped.watermark_opacity.clamp(0.03, 0.14))
                };
                Some((
                    SharedString::from(text.to_string()),
                    rgb_to_hsla(wm_rgb, wm_alpha),
                ))
            });
            (wm, 1.0)
        };

        let search_matches = self
            .search_overlay_store
            .as_ref()
            .and_then(|store| store.get(self.session_id));

        let scrollbar_right_inset = self.scrollbar_right_inset();

        let effective_display_offset = self
            .snapshot
            .display_offset
            .max(usize::from(scroll_pos_lines > 0.001));
        let (scrollbar_alpha, scrollbar_width) =
            if self.snapshot.history_size == 0 && effective_display_offset == 0 {
                (0.0, 4.0)
            } else if !self.motion.should_animate_control() || reduce_motion {
                (1.0, 5.0)
            } else {
                let (target_alpha, target_width) = compute_scrollbar_target(
                    self.snapshot.history_size,
                    effective_display_offset,
                    self.scrollbar_hovered,
                    self.scrollbar_dragging,
                    self.scrollbar_active,
                    &self.motion,
                    reduce_motion,
                );
                let now = cx.background_executor().now();
                self.scrollbar_opacity
                    .set_target(target_alpha, &self.motion, now);
                self.scrollbar_width
                    .set_target(target_width, &self.motion, now);
                let alpha = self
                    .scrollbar_opacity
                    .tick_with_cx(window, cx, &self.motion)
                    .clamp(0.0, 1.0);
                let width = self
                    .scrollbar_width
                    .tick_with_cx(window, cx, &self.motion)
                    .clamp(3.0, 9.0);
                (alpha, width)
            };
        let scrollbar_emphasized = self.scrollbar_hovered
            || self.scrollbar_dragging
            || self.snapshot.display_offset > 0
            || scroll_pos_lines > 0.001;

        let on_selection_end: Option<SelectionEndCallback> =
            (self.dragging_selection || self.scrollbar_dragging).then(|| {
                let end_weak = cx.weak_entity();
                let cb: SelectionEndCallback =
                    Rc::new(move |_window: &mut Window, cx: &mut gpui::App| {
                        let _ = end_weak.update(cx, |pane, cx| {
                            pane.finish_selection(cx);
                        });
                    });
                cb
            });

        let canvas = TerminalCanvas::new(
            ElementId::from(("terminal-canvas", self.pane_id.as_u64())),
            Arc::clone(&self.snapshot),
            Arc::clone(&self.theme),
            font_bundle,
            self.terminal_settings.cursor_style,
            blink_style.is_blinking(),
            self.bold_as_bright,
            Rc::clone(&self.cache),
            Rc::clone(&self.bounds_cell),
        )
        .focused(self.is_focused)
        .cursor_opacity(cursor_alpha)
        .cursor_rect_cell(Rc::clone(&self.cursor_rect_cell))
        .highlighter(self.highlighter.clone())
        .watermark(watermark)
        .watermark_scale(watermark_scale)
        .content_right_inset(self.custom_scrollbar_inset_px)
        .hide_scrollbar(self.custom_scrollbar_active)
        .search_matches(search_matches)
        .scrollbar_right_inset(scrollbar_right_inset)
        .scrollbar_opacity(scrollbar_alpha)
        .scrollbar_width(scrollbar_width)
        .scrollbar_emphasized(scrollbar_emphasized)
        .scroll_offset_y(scroll_offset_y)
        .scroll_pos_lines(scroll_pos_lines)
        .overscan_top_row(overscan_top_row)
        .on_selection_end(on_selection_end)
        .on_resize(move |measured| {
            let weak = weak.clone();
            let app_handle = app_handle.clone();
            app_handle
                .spawn(async move |cx| {
                    let _ = weak.update(cx, |pane, cx| {
                        pane.schedule_resize(measured, cx);
                    });
                })
                .detach();
        });

        let drag_border_color = self.theme.accent;
        let drag_bg_tint = rgb_to_hsla(self.theme.palette.colors.accent, 0.06);

        let mut root = div()
            .id(ElementId::from(("terminal-pane", self.pane_id.as_u64())))
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor(if self.scrollbar_hovered || self.scrollbar_dragging {
                gpui::CursorStyle::Arrow
            } else {
                gpui::CursorStyle::IBeam
            })
            .can_drop(|value, _, _| value.is::<ExternalPaths>())
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(drag_bg_tint))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &gpui::DragMoveEvent<ExternalPaths>, window, cx| {
                    let count = event.drag(cx).paths().len();
                    this.on_external_paths_hover(count, window, cx);
                },
            ))
            .on_drop::<ExternalPaths>(cx.listener(Self::on_external_paths_drop))
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                if !*hovered && this.scrollbar_hovered && !this.scrollbar_dragging {
                    this.scrollbar_hovered = false;
                    this.sync_scrollbar_targets(cx);
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event, _window, cx| {
                    this.on_aux_mouse_up(TermMouseButton::Right, event, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, event, _window, cx| {
                    this.on_aux_mouse_up(TermMouseButton::Middle, event, cx);
                }),
            )
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .child(canvas);

        if let Some(menu_pos) = self.pane_context_menu {
            root = root.child(self.render_context_menu(menu_pos, cx));
        }

        // Non-layout 2px perimeter drop highlight overlay (avoids shrinking canvas & triggering SIGWINCH).
        if self.is_file_drag_over {
            let bw = px(2.0);
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(drag_border_color),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(drag_border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top(bw)
                        .bottom(bw)
                        .left_0()
                        .w(bw)
                        .bg(drag_border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top(bw)
                        .bottom(bw)
                        .right_0()
                        .w(bw)
                        .bg(drag_border_color),
                );
        }

        root
    }
}

fn context_menu_item(
    id: (&'static str, u64),
    icon: IconName,
    label: String,
    shortcut: Option<&'static str>,
    enabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if enabled {
        theme.text
    } else {
        theme.text_muted
    };
    let icon_color = if enabled {
        theme.text_muted
    } else {
        theme.border
    };
    let hover_bg = theme.control_hover_bg;
    let text_muted = theme.text_muted;

    with_hover_motion_cx(id, enabled, move |hover_t| {
        let mut row = div()
            .id("ctx-item-body")
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(render_icon(icon, 13.0, icon_color))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(label),
                    ),
            );

        if let Some(hint) = shortcut {
            row = row.child(div().text_size(px(10.5)).text_color(text_muted).child(hint));
        }

        if enabled {
            row = row.cursor_pointer().on_click(on_click);
        } else {
            row = row.opacity(0.5);
        }
        row
    })
}

#[cfg(test)]
mod overlay_sync_tests {
    use super::*;
    use pawsh_core::{CommandBlockId, CommandBlockState};

    fn sample_span(id: u64, top: u16, bottom: u16, collapsed: bool) -> CommandBlockVisualSpan {
        CommandBlockVisualSpan {
            id: CommandBlockId(id),
            start_row: top,
            end_row: bottom,
            state: CommandBlockState::Finished { exit_code: Some(0) },
            duration_ms: Some(12),
            started_at_unix_ms: 0,
            collapsed,
            hidden_lines: if collapsed { 5 } else { 0 },
            command_preview: Arc::from("ls -la"),
            clipped_top: false,
            header_in_overscan_top: false,
            clipped_bottom: false,
        }
    }

    #[test]
    fn visible_blocks_fingerprint_tracks_scroll_collapse_and_empty_transitions() {
        assert_eq!(visible_blocks_fingerprint(&[]), 0);

        let a = vec![sample_span(1, 0, 4, false)];
        let fp_a = visible_blocks_fingerprint(&a);
        assert_ne!(fp_a, 0);

        // Clipping flags affect fingerprint so header hide/overscan transitions sync immediately.
        let mut clipped = sample_span(1, 0, 4, false);
        clipped.clipped_top = true;
        assert_ne!(visible_blocks_fingerprint(&[clipped]), fp_a);

        // Scrolling shifts rows -> fingerprint changes!
        let scrolled = vec![sample_span(1, 1, 5, false)];
        let fp_scrolled = visible_blocks_fingerprint(&scrolled);
        assert_ne!(fp_scrolled, fp_a);

        // Collapsing changes fingerprint!
        let collapsed = vec![sample_span(1, 1, 1, true)];
        let fp_collapsed = visible_blocks_fingerprint(&collapsed);
        assert_ne!(fp_collapsed, fp_scrolled);

        // Scrolling completely out of view returns to 0 -> triggers ghost-overlay cleanup!
        assert_eq!(visible_blocks_fingerprint(&[]), 0);
    }

    #[test]
    fn effective_blink_style_and_tick_respect_motion_policy() {
        let balanced = MotionPolicy::balanced();
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &balanced, false),
            CursorBlinkStyle::SmoothFade
        );
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &balanced, false),
            CursorBlinkStyle::Pulse
        );
        assert_eq!(
            resolve_cursor_tick_interval(CursorBlinkStyle::SmoothFade, 530, &balanced),
            Some(Duration::from_millis(33))
        );

        // Low-End disables smooth cursor breathing -> SmoothFade/Pulse downgrade to StepBlink!
        let low_end = MotionPolicy::low_end();
        assert!(!low_end.allows_smooth_cursor());
        assert!(!low_end.effective_reduced_motion);
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &low_end, false),
            CursorBlinkStyle::StepBlink
        );
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &low_end, false),
            CursorBlinkStyle::StepBlink
        );
        assert_eq!(
            resolve_cursor_tick_interval(CursorBlinkStyle::StepBlink, 530, &low_end),
            Some(Duration::from_millis(530))
        );

        // FPS cap (e.g. 20 FPS -> 50ms) slows down smooth cursor tick when smooth cursor is on.
        let mut settings =
            pawsh_motion::MotionSettings::from_preset(pawsh_motion::MotionPreset::Balanced);
        settings.max_fps = Some(20);
        settings.smooth_cursor_breathing = true;
        let capped = MotionPolicy::from_settings(&settings, false);
        assert_eq!(
            resolve_cursor_tick_interval(CursorBlinkStyle::SmoothFade, 530, &capped),
            Some(Duration::from_millis(50))
        );

        // Instant / Off / reduce_motion -> locks to Solid (0 timers).
        let off = MotionPolicy::instant();
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &off, false),
            CursorBlinkStyle::Solid
        );
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::StepBlink, &off, false),
            CursorBlinkStyle::Solid
        );
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &balanced, true),
            CursorBlinkStyle::Solid
        );
        assert_eq!(
            resolve_cursor_tick_interval(CursorBlinkStyle::Solid, 530, &off),
            None
        );
    }

    #[test]
    fn scrollbar_target_auto_fades_on_balanced_and_stays_static_5px_on_low_end_and_off() {
        let balanced = MotionPolicy::balanced();
        let low_end = MotionPolicy::low_end();
        let off = MotionPolicy::instant();

        // No scrollback history -> hidden.
        assert_eq!(
            compute_scrollbar_target(0, 0, false, false, false, &balanced, false),
            (0.0, 4.0)
        );
        // Idle at bottom on Balanced -> auto-faded.
        assert_eq!(
            compute_scrollbar_target(200, 0, false, false, false, &balanced, false),
            (0.0, 4.0)
        );
        // Recently scrolled on Balanced -> visible thin 4px bar.
        assert_eq!(
            compute_scrollbar_target(200, 0, false, false, true, &balanced, false),
            (1.0, 4.0)
        );
        // Scrolled back (display_offset > 0) -> stays visible even when idle.
        assert_eq!(
            compute_scrollbar_target(200, 12, false, false, false, &balanced, false),
            (1.0, 4.0)
        );
        // Hovered or dragging -> widens to 7px and stays visible.
        assert_eq!(
            compute_scrollbar_target(200, 0, true, false, false, &balanced, false),
            (1.0, 7.0)
        );
        assert_eq!(
            compute_scrollbar_target(200, 0, false, true, false, &balanced, false),
            (1.0, 7.0)
        );
        // Low-End / Off / reduce_motion -> static crisp 5px bar.
        assert_eq!(
            compute_scrollbar_target(200, 0, false, false, false, &low_end, false),
            (1.0, 5.0)
        );
        assert_eq!(
            compute_scrollbar_target(200, 0, true, false, false, &off, false),
            (1.0, 5.0)
        );
        assert_eq!(
            compute_scrollbar_target(200, 0, true, false, false, &balanced, true),
            (1.0, 5.0)
        );
    }

    #[test]
    fn smooth_scroll_line_offset_and_hit_test_math_match_policy() {
        // Balanced / Ultra allow smooth scrolling; Low-End / Minimal / Off do not.
        assert!(MotionPolicy::ultra().allows_smooth_scrolling());
        assert!(MotionPolicy::balanced().allows_smooth_scrolling());
        assert!(!MotionPolicy::low_end().allows_smooth_scrolling());
        assert!(!MotionPolicy::minimal().allows_smooth_scrolling());
        assert!(!MotionPolicy::instant().allows_smooth_scrolling());

        // Sub-pixel pixel_to_cell inverse: when scrolled by +9px (half of 18px line height),
        // subtracting scroll_offset_y maps the shifted row back to row 0.
        let metrics = CellMetrics {
            cell_width: 9.0,
            line_height: 18.0,
            font_size: 14.0,
        };
        let padding = 6.0;
        let scroll_offset_y = 9.0;
        let local_on_row0 = point(px(padding + 2.0), px(padding + scroll_offset_y + 2.0));
        let adjusted = point(local_on_row0.x, local_on_row0.y - px(scroll_offset_y));
        assert_eq!(pixel_to_cell(adjusted, metrics, padding, 80, 24), (0, 0));

        let local_on_row1 = point(
            px(padding + 10.0),
            px(padding + scroll_offset_y + metrics.line_height + 2.0),
        );
        let adjusted_row1 = point(local_on_row1.x, local_on_row1.y - px(scroll_offset_y));
        assert_eq!(
            pixel_to_cell(adjusted_row1, metrics, padding, 80, 24),
            (1, 1)
        );
    }

    #[test]
    fn context_menu_backdrop_blur_sync_triggers_only_when_menu_open_and_acrylic_enabled() {
        assert!(!should_sync_context_menu_backdrop_blur(false, false));
        assert!(!should_sync_context_menu_backdrop_blur(false, true));
        assert!(!should_sync_context_menu_backdrop_blur(true, false));
        assert!(should_sync_context_menu_backdrop_blur(true, true));
    }
}
