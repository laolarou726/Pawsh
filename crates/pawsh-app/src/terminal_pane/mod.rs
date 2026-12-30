//! Isolated per-pane GPUI entity (`TerminalPaneView`) decoupling high-frequency terminal
//! rendering, PTY dirty wakeups, cursor blink, mouse selection, and scrolling from root
//! workbench chrome.

pub mod canvas;
pub mod effects;
pub mod font_plan;
pub mod ghost_text;
pub mod graphics;
pub mod hyperlinks;
pub mod input;
pub mod modes;
pub mod paste_guard;
pub mod prep;
pub mod prompt_ticks;
pub mod reconnect;
pub mod timestamp_gutter;
pub mod vector_glyphs;
pub mod visual_bell;

mod a11y_sync;
mod context_menu;
mod dnd;
mod modal_input;
mod mouse;
mod scroll;

pub use a11y_sync::{A11yEventCallback, PaneA11yEvent, visible_blocks_fingerprint};
pub use dnd::shell_quote_local_path;
pub use scroll::compute_scrollbar_target;

use a11y_sync::{
    CursorSignature, MinimapSignature, compute_cursor_signature, snapshot_minimap_signature,
};
use canvas::{GridShapedSegment, SelectionEndCallback, TerminalCanvas};
use context_menu::PaneContextMenuState;
use effects::{CursorTrailTracker, TerminalVisualEffects, render_wallpaper_layer};
use font_plan::{CellMetrics, FontConfigKey, ResolvedFontBundle, pixel_to_cell};
use gpui_kit::{
    Bounds, Context, ElementId, ExternalPaths, InteractiveElement, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, div, point, px,
};
use hyperlinks::HoveredLink;
use input::{
    KeyInputPolicy, ScrollAccumulator, key_down_to_terminal_input_with_policy,
    key_up_to_terminal_input_with_policy,
};
use modal_input::resolve_vi_key_event;
use modes::{is_hints_mode_toggle_shortcut, is_vi_mode_toggle_shortcut, vi_cursor_viewport_pos};
use mouse::PendingClickCursorMove;
use paste_guard::{PendingPastePrompt, is_protected_environment};
use pawsh_config::{ClipboardReadPolicy, TerminalSettings};
use pawsh_core::{
    ClipboardLoadRequest, ConnectionState, CursorBlinkStyle, EnvironmentVisualStyle, KeyCode,
    KeyEventKind, KittyKeyboardFlags, Modifiers as TermModifiers, MouseButton as TermMouseButton,
    PaneId, RgbColor, RowHighlighter, SessionId, SessionReconnectUpdate, SessionWatermark,
    TerminalInputEvent, TerminalModeFlags, TerminalSize, TerminalSnapshot, f32_to_u16_clamped,
    f32_to_usize_clamped, global_i18n,
};
use pawsh_motion::{PresenceSlot, SmoothScrollAxis, SpringPreset, SpringValue};
use pawsh_plugin_api::{HookFlags, HostAction, SearchOverlayStore};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_term::{HintSession, PromptSnapshot, ViModeState};
use pawsh_ui::{HostActionSink, MotionPolicy, ResolvedTheme, WhenExt, rgb_to_hsla};
use prep::TerminalCanvasCache;
use scroll::scroll_line_delta;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Debounce delay before forwarding interactive window/pane resizes to PTY (`SIGWINCH`),
/// eliminating multi-frame prompt-staircase storms during drags and sidebar transitions.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(85);

/// Maximum queued OSC 52 clipboard-read confirmation requests retained per pane.
pub(super) const MAX_PENDING_CLIPBOARD_LOADS: usize = 8;

/// Auto-dismiss duration for transient in-pane feedback pills (copy/yank/link/hint status).
const FEEDBACK_BANNER_TTL: Duration = Duration::from_millis(2200);

/// Minimum cadence for content-only minimap overlay syncs during high-throughput PTY floods
/// (scroll-position changes always sync immediately).
pub(super) const MINIMAP_CONTENT_SYNC_MIN_INTERVAL: Duration = Duration::from_millis(120);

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
            if !motion.allows_smooth_cursor()
                || matches!(
                    motion.preset,
                    pawsh_motion::MotionPreset::LowEnd
                        | pawsh_motion::MotionPreset::Minimal
                        | pawsh_motion::MotionPreset::Off
                ) =>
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

/// Optional callback notifying the workbench only when a pane's committed grid size changes.
pub type ResizeNotifyCallback = Rc<dyn Fn(SessionId, TerminalSize, &mut gpui_kit::App)>;

/// Optional callback notifying the workbench when external files hover or leave a remote pane.
pub type FileHoverCallback =
    Rc<dyn Fn(PaneId, SessionId, bool, usize, &mut Window, &mut gpui_kit::App)>;

/// Lightweight callback requesting a workbench chrome/overlay repaint when pane-anchored
/// overlays (OSC 133 Command Blocks or IntelliSense cursor prompt) change.
pub type OverlaySyncCallback = Rc<dyn Fn(&mut gpui_kit::App)>;

#[inline]
pub(super) fn gpui_to_term_modifiers(m: gpui_kit::Modifiers) -> pawsh_core::Modifiers {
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
    window_active: bool,
    reduce_motion: bool,
    sidebar_animating: bool,
    suppress_scroll: bool,

    // Cached font bundle & metrics (rebuilt ONLY on font chain / size / line-height / DPI changes)
    font_dirty: bool,
    font_scale_bits: u32,
    font_key: Option<FontConfigKey>,
    font_bundle: Option<Arc<ResolvedFontBundle>>,

    // Cached resolved background watermark (recomputed only when watermark/env/theme changes)
    resolved_watermark: Option<(SharedString, gpui_kit::Hsla)>,
    resolved_watermark_scale: f32,

    // Per-pane two-tier render cache, GPU inline graphics texture cache, viewport bounds & cursor anchor geometry
    cache: Rc<RefCell<TerminalCanvasCache<GridShapedSegment>>>,
    graphics_cache: Rc<RefCell<graphics::InlineGraphicsTextureCache>>,
    bounds_cell: Rc<Cell<Bounds<Pixels>>>,
    cursor_rect_cell: Rc<Cell<Bounds<Pixels>>>,
    highlighter: Option<Arc<dyn RowHighlighter>>,
    active_env_style: Option<EnvironmentVisualStyle>,
    session_watermark: Option<SessionWatermark>,
    search_overlay_store: Option<Arc<SearchOverlayStore>>,
    search_available: bool,
    custom_scrollbar_active: bool,
    custom_scrollbar_inset_px: f32,
    custom_scrollbar_visual_width_px: f32,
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
    pending_click_cursor_move: Option<PendingClickCursorMove>,
    drag_autoscroll_dir: i32,
    drag_autoscroll_task: Option<Task<()>>,
    reported_mouse_button: Option<TermMouseButton>,
    last_reported_mouse_cell: Option<(u16, u16)>,
    last_reported_mouse_pixel: Option<(u16, u16)>,
    kitty_anim_task: Option<(Instant, Task<()>)>,
    pane_context_menu: PresenceSlot<PaneContextMenuState>,
    pane_context_menu_seq: u64,
    host_renders_context_menu: bool,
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
    blink_interval: Option<Duration>,
    blink_task: Option<Task<()>>,
    dirty_pump_task: Option<Task<()>>,

    // Deferred action channel back to workbench (focus, close popover, resize status sync)
    action_sink: HostActionSink,
    on_size_changed: Option<ResizeNotifyCallback>,
    on_file_hover: Option<FileHoverCallback>,
    on_overlay_sync: Option<OverlaySyncCallback>,
    on_a11y_event: Option<A11yEventCallback>,
    a11y_active_hint: Arc<AtomicBool>,
    last_a11y_sync_fp: u64,
    gpui_a11y_cache: Option<(
        u64,
        Arc<pawsh_ui::a11y::TerminalTextIndex>,
        Arc<pawsh_ui::a11y::TerminalCursorA11ySummary>,
    )>,
    command_blocks_overlay_active: bool,
    last_blocks_fp: u64,
    last_cursor_sig: CursorSignature,
    last_minimap_sig: MinimapSignature,
    last_minimap_content_sync: Option<Instant>,
    minimap_sync_task: Option<Task<()>>,
    last_blur_sync_gen: u64,
    last_overlay_scroll_pos: f32,

    // Wave 2: VT query metric sync, clickable hyperlinks, OSC 52 prompt, paste guard, Vi & Hints
    last_synced_theme_gen: u64,
    last_synced_cell_px: Option<(u16, u16)>,
    hovered_link: Option<HoveredLink>,
    last_hover_cell: Option<(u16, u16)>,
    last_hover_mod: bool,
    pending_clipboard_loads: VecDeque<ClipboardLoadRequest>,
    pending_paste: Option<PendingPastePrompt>,
    pub(super) paste_focused_a11y_node: Option<pawsh_ui::a11y::A11yNodeId>,
    explicit_protected_env: bool,
    vi_state: Option<ViModeState>,
    vi_search_status: Option<(bool, usize)>,
    vi_search_matches: Option<Arc<pawsh_core::SearchMatchSnapshot>>,
    hint_session: Option<HintSession>,
    pane_feedback_banner: Option<SharedString>,
    feedback_clear_task: Option<Task<()>>,

    // P2.5 Wallpaper & Visual Shader Effects (empty / zero-overhead by default)
    visual_effects: TerminalVisualEffects,
    cursor_trail: CursorTrailTracker,
    cursor_trail_task: Option<Task<()>>,

    // P1.8 Motion-aware per-pane visual bell highlight (0 timers / 0 elements when idle)
    visual_bell: visual_bell::VisualBellState,
    visual_bell_task: Option<Task<()>>,

    // P2.4 Pawsh command history fish-style inline ghost text state
    history_service: Option<Arc<pawsh_core::HistoryService>>,
    ghost_text_enabled: bool,
    history_host: String,
    active_ghost: Option<pawsh_core::GhostSuggestion>,
    last_ghost_key: Option<(u64, u64)>,

    // Per-pane connection & auto-reconnect status overlay (0 timers when connected/idle)
    connection_state: ConnectionState,
    connection_banner: reconnect::PaneConnectionBannerState,
    connection_banner_task: Option<Task<()>>,
}

impl TerminalPaneView {
    #[allow(
        clippy::too_many_arguments,
        reason = "terminal pane view constructor threads IDs, initial size, theme, settings, motion, and callbacks"
    )]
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
            window_active: true,
            reduce_motion,
            sidebar_animating: false,
            suppress_scroll: false,
            font_dirty: true,
            font_scale_bits: 0,
            font_key: None,
            font_bundle: None,
            resolved_watermark: None,
            resolved_watermark_scale: 1.0,
            cache: Rc::new(RefCell::new(TerminalCanvasCache::new())),
            graphics_cache: Rc::new(RefCell::new(graphics::InlineGraphicsTextureCache::default())),
            bounds_cell: Rc::new(Cell::new(Bounds::default())),
            cursor_rect_cell: Rc::new(Cell::new(Bounds::default())),
            highlighter: None,
            active_env_style: None,
            session_watermark: None,
            search_overlay_store: None,
            search_available: true,
            custom_scrollbar_active: false,
            custom_scrollbar_inset_px: 0.0,
            custom_scrollbar_visual_width_px: 0.0,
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
            pending_click_cursor_move: None,
            drag_autoscroll_dir: 0,
            drag_autoscroll_task: None,
            reported_mouse_button: None,
            last_reported_mouse_cell: None,
            last_reported_mouse_pixel: None,
            kitty_anim_task: None,
            pane_context_menu: PresenceSlot::for_popover(&motion),
            pane_context_menu_seq: 0,
            host_renders_context_menu: false,
            scrollbar_hovered: false,
            scrollbar_dragging: false,
            scrollbar_active: false,
            scrollbar_opacity: SpringValue::new(0.0, SpringPreset::Smooth),
            scrollbar_width: SpringValue::new(4.0, SpringPreset::Snappy),
            scrollbar_idle_task: None,
            initial_layout_done: false,
            pending_resize: None,
            cursor_phase_start: Instant::now(),
            blink_interval: None,
            blink_task: None,
            dirty_pump_task: None,
            action_sink,
            on_size_changed,
            on_file_hover: None,
            on_overlay_sync: None,
            on_a11y_event: None,
            a11y_active_hint: Arc::new(AtomicBool::new(false)),
            last_a11y_sync_fp: 0,
            gpui_a11y_cache: None,
            command_blocks_overlay_active: true,
            last_blocks_fp: 0,
            last_cursor_sig: initial_cursor_sig,
            last_minimap_sig: initial_minimap_sig,
            last_minimap_content_sync: None,
            minimap_sync_task: None,
            last_blur_sync_gen: 0,
            last_overlay_scroll_pos: 0.0,
            last_synced_theme_gen: 0,
            last_synced_cell_px: None,
            hovered_link: None,
            last_hover_cell: None,
            last_hover_mod: false,
            pending_clipboard_loads: VecDeque::new(),
            pending_paste: None,
            paste_focused_a11y_node: None,
            explicit_protected_env: false,
            vi_state: None,
            vi_search_status: None,
            vi_search_matches: None,
            hint_session: None,
            pane_feedback_banner: None,
            feedback_clear_task: None,
            visual_effects: TerminalVisualEffects::default(),
            cursor_trail: CursorTrailTracker::default(),
            cursor_trail_task: None,
            visual_bell: visual_bell::VisualBellState::default(),
            visual_bell_task: None,
            history_service: None,
            ghost_text_enabled: true,
            history_host: "local".to_string(),
            active_ghost: None,
            last_ghost_key: None,
            connection_state: ConnectionState::Connected,
            connection_banner: reconnect::PaneConnectionBannerState::from_initial_state(
                &ConnectionState::Connected,
            ),
            connection_banner_task: None,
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
    pub fn timestamp_gutter_layout(&self) -> Option<timestamp_gutter::TimestampGutterLayout> {
        timestamp_gutter::is_timestamp_gutter_active(
            self.terminal_settings.show_line_timestamps,
            self.snapshot.mode,
        )
        .then(|| {
            let metrics = self.current_metrics();
            let padding = self.theme.surface_style.terminal_padding;
            timestamp_gutter::compute_timestamp_gutter_layout(metrics.cell_width, padding)
        })
    }

    #[inline]
    pub(super) fn content_left_inset_px(&self) -> f32 {
        self.timestamp_gutter_layout()
            .map_or(0.0, |g| g.content_left_inset)
    }

    #[inline]
    pub(super) fn is_in_left_gutter_zone(&self, window_pos: Point<Pixels>) -> bool {
        let Some(layout) = self.timestamp_gutter_layout() else {
            return false;
        };
        let bounds = self.bounds_cell.get();
        let local_x = f32::from(window_pos.x - bounds.origin.x);
        local_x >= 0.0 && local_x < layout.grid_start_x
    }

    #[inline]
    pub fn cursor_rect(&self) -> Bounds<Pixels> {
        let bounds = self.bounds_cell.get();
        if bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
            let metrics = self.current_metrics();
            let padding = self.theme.surface_style.terminal_padding;
            let left_inset = self.content_left_inset_px();
            let cursor = self.snapshot.cursor;
            let cx_px = f32::from(bounds.origin.x)
                + padding
                + left_inset
                + cursor.col as f32 * metrics.cell_width;
            let cy_px = f32::from(bounds.origin.y)
                + padding
                + self.scroll_offset_y()
                + cursor.row as f32 * metrics.line_height;
            return Bounds::new(
                point(px(cx_px), px(cy_px)),
                gpui_kit::size(px(metrics.cell_width), px(metrics.line_height)),
            );
        }
        self.cursor_rect_cell.get()
    }

    #[inline]
    pub fn cell_metrics(&self) -> CellMetrics {
        self.current_metrics()
    }

    /// Returns `true` when this terminal pane is currently the active focused pane.
    #[inline]
    #[must_use]
    pub fn is_focused(&self) -> bool {
        self.is_focused
    }

    /// Returns `true` when this terminal pane is currently visible in the active tab.
    #[inline]
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    #[inline]
    pub fn is_file_drag_over(&self) -> bool {
        self.is_file_drag_over
    }

    #[inline]
    pub fn is_local(&self) -> bool {
        self.is_local
    }

    /// Returns `true` when this pane's bound worker is currently running an interactive remote
    /// command (`ssh`, `mosh`, `telnet`, `wsl`, `docker exec`, `kubectl exec`, etc.) inside a local shell.
    #[inline]
    pub fn is_running_remote_command(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(SessionWorkerHandle::is_running_remote_command)
    }

    /// Lock-free read of the resolved local shell executable reported by the bound transport.
    #[inline]
    pub fn resolved_shell_program(&self) -> Option<Arc<str>> {
        self.worker
            .as_ref()
            .and_then(SessionWorkerHandle::resolved_shell_program)
    }

    /// Lock-free read of the cached OS-level working directory (e.g. Linux `/proc/<pid>/cwd`
    /// or macOS `proc_pidinfo`) refreshed asynchronously by the worker.
    #[inline]
    pub fn cached_working_directory(&self) -> Option<Arc<str>> {
        self.worker
            .as_ref()
            .and_then(SessionWorkerHandle::cached_working_directory)
    }

    /// Returns `true` when an in-pane interactive mode (paste confirmation, Hints, or Vi mode)
    /// owns keyboard input on this pane.
    #[inline]
    #[must_use]
    pub fn pane_in_mode(&self) -> bool {
        self.has_pending_paste() || self.is_hints_mode() || self.is_vi_mode()
    }

    #[inline]
    pub fn in_alt_screen(&self) -> bool {
        if let Some(worker) = &self.worker {
            worker.mode_flags().contains(TerminalModeFlags::ALT_SCREEN)
        } else {
            self.snapshot.mode.contains(TerminalModeFlags::ALT_SCREEN)
        }
    }

    /// Reads the current prompt snapshot when waiting at a verified shell prompt (lock-free
    /// when IntelliSense hooks are subscribed, direct engine fallback otherwise).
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
        self.worker.as_ref()?.active_prompt_snapshot_any()
    }

    /// Arms echo-verified non-OSC-133 prompt command capture on this pane's session worker.
    /// Returns `false` when not on a verified primary-screen shell prompt.
    pub fn arm_prompt_command_capture(&self, input_started_with_space: bool) -> bool {
        let mode = self.snapshot.mode;
        if self.in_alt_screen()
            || self.pane_in_mode()
            || !mode.contains(TerminalModeFlags::SHOW_CURSOR)
            || mode.intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION,
            )
        {
            return false;
        }
        self.worker
            .as_ref()
            .is_some_and(|w| w.arm_prompt_command_capture(input_started_with_space))
    }

    /// Cancels any armed non-OSC-133 prompt command capture on this pane's session worker.
    pub fn cancel_prompt_command_capture(&self) {
        if let Some(worker) = &self.worker {
            worker.cancel_prompt_command_capture();
        }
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

    /// Returns the pane's current transport [`ConnectionState`].
    #[inline]
    #[must_use]
    pub fn connection_state(&self) -> &ConnectionState {
        &self.connection_state
    }

    /// Returns `true` when this pane is currently visible in the active tab.
    #[inline]
    #[must_use]
    pub const fn is_visible_pane(&self) -> bool {
        self.is_visible
    }

    /// Returns `true` when the pane currently displays an active connection/reconnect overlay.
    #[inline]
    #[must_use]
    pub const fn has_visible_connection_banner(&self) -> bool {
        self.connection_banner.is_banner_visible()
    }

    /// Initializes the pane's connection and optional reconnect state on creation or adoption.
    pub fn set_initial_connection_state(
        &mut self,
        state: ConnectionState,
        reconnect_update: Option<&SessionReconnectUpdate>,
        cx: &mut Context<Self>,
    ) {
        self.connection_banner = reconnect::PaneConnectionBannerState::from_initial_state(&state);
        self.connection_state = state;
        if let Some(update) = reconnect_update {
            let _ = self
                .connection_banner
                .on_reconnect_update(update, Instant::now());
        }
        self.sync_blink_timer(cx);
        self.sync_connection_banner_timer(cx);
    }

    /// Applies a transport [`ConnectionState`] transition to this pane's visual status overlay.
    pub fn set_connection_state(&mut self, state: ConnectionState, cx: &mut Context<Self>) {
        let state_changed = self.connection_state != state;
        let banner_changed = self
            .connection_banner
            .on_connection_state(&state, Instant::now());
        self.connection_state = state;
        if state_changed || banner_changed {
            self.sync_blink_timer(cx);
            self.sync_connection_banner_timer(cx);
            cx.notify();
        }
    }

    /// Applies a structured transport-agnostic [`SessionReconnectUpdate`] (attempt/max, backoff
    /// countdown, error reason, or recovery telemetry) to this pane's overlay.
    pub fn apply_reconnect_update(
        &mut self,
        update: &SessionReconnectUpdate,
        cx: &mut Context<Self>,
    ) {
        if self
            .connection_banner
            .on_reconnect_update(update, Instant::now())
        {
            self.sync_connection_banner_timer(cx);
            cx.notify();
        }
    }

    /// Marks the pane as beginning an explicit user-triggered reconnect/restart.
    pub fn on_manual_reconnect_started(
        &mut self,
        next_state: ConnectionState,
        cx: &mut Context<Self>,
    ) {
        let _ = self
            .connection_banner
            .on_manual_reconnect_started(&next_state, Instant::now());
        self.connection_state = next_state;
        self.sync_blink_timer(cx);
        self.sync_connection_banner_timer(cx);
        cx.notify();
    }

    /// Optimistically clears an active backoff countdown when the user clicks "Reconnect Now".
    pub fn mark_reconnect_attempting_now(&mut self, cx: &mut Context<Self>) {
        if self.connection_banner.mark_attempting_now() {
            self.sync_connection_banner_timer(cx);
            cx.notify();
        }
    }

    /// Dismisses a dismissible connection banner (`Disconnected`, `Failed`, or `Reconnected`).
    pub fn dismiss_connection_banner(&mut self, cx: &mut Context<Self>) {
        if self.connection_banner.dismiss() {
            self.sync_connection_banner_timer(cx);
            cx.notify();
        }
    }

    /// Schedules a single one-shot timer for active backoff countdowns or `"Reconnected"` TTL
    /// expiry ONLY while visible and window-active (zero idle wakeups otherwise).
    fn sync_connection_banner_timer(&mut self, cx: &mut Context<Self>) {
        if !self.is_visible || !self.window_active {
            self.connection_banner_task = None;
            return;
        }
        let now = Instant::now();
        if self.connection_banner.expire_elapsed(now) {
            cx.notify();
        }
        let Some(delay) = self.connection_banner.next_timer_delay(now) else {
            self.connection_banner_task = None;
            return;
        };
        let sleep_dur = delay.max(Duration::from_millis(50));
        self.connection_banner_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(sleep_dur).await;
            let _ = this.update(cx, |pane, cx| {
                pane.connection_banner_task = None;
                let now = Instant::now();
                let changed = pane.connection_banner.on_timer_tick(now);
                pane.sync_connection_banner_timer(cx);
                if changed {
                    cx.notify();
                }
            });
        }));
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

    /// Configures whether OSC 133 command-block overlays are active in the workbench.
    /// When `false`, command-block fingerprint changes do not trigger root workbench repaints.
    pub fn set_command_blocks_overlay_active(&mut self, active: bool) {
        self.command_blocks_overlay_active = active;
        if !active {
            self.last_blocks_fp = 0;
        }
    }

    /// Recomputes cached watermark `(SharedString, Hsla)` and scale factor whenever
    /// `session_watermark`, `active_env_style`, or `theme` changes (0 allocs per render).
    fn recompute_watermark(&mut self) {
        let (watermark, scale) = if let Some(session_wm) = &self.session_watermark {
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
        self.resolved_watermark = watermark;
        self.resolved_watermark_scale = scale;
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
            self.recompute_watermark();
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
            self.recompute_watermark();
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

    /// Updates whether the `pawsh.search` plugin is currently active so the terminal pane's
    /// right-click context menu hides the `Find` action whenever search is disabled.
    pub fn set_search_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.search_available != available {
            self.search_available = available;
            cx.notify();
        }
    }

    /// Returns whether the terminal context menu currently exposes the `Find` action.
    #[inline]
    #[must_use]
    pub const fn is_search_available(&self) -> bool {
        self.search_available
    }

    /// Attaches Pawsh's shared command [`pawsh_core::HistoryService`] for fish-style inline
    /// ghost text autosuggestions.
    pub fn set_history_service(
        &mut self,
        service: Option<Arc<pawsh_core::HistoryService>>,
        host: impl Into<String>,
        ghost_text_enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.history_service = service;
        self.history_host = host.into();
        self.ghost_text_enabled = ghost_text_enabled;
        self.last_ghost_key = None;
        if !ghost_text_enabled {
            self.active_ghost = None;
        }
        cx.notify();
    }

    /// Enables or disables fish-style inline ghost text on this pane.
    pub fn set_ghost_text_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.ghost_text_enabled != enabled {
            self.ghost_text_enabled = enabled;
            self.last_ghost_key = None;
            if !enabled {
                self.active_ghost = None;
            }
            cx.notify();
        }
    }

    /// Returns the currently displayed ghost-text suffix, if any.
    #[inline]
    #[must_use]
    pub fn active_ghost_suffix(&self) -> Option<&str> {
        self.active_ghost.as_ref().map(|g| g.suffix.as_str())
    }

    /// Recomputes fish-style ghost text from the active prompt buffer when `(snapshot.generation,
    /// history_revision)` advances. Strictly suppressed in alt-screen, scrollback, Vi/Hints/Paste
    /// modes, unfocused panes, or when the cursor is not at the end of the prompt line.
    fn refresh_ghost_text(&mut self) {
        if !self.ghost_text_enabled
            || !self.is_focused
            || !self.is_visible
            || self.in_alt_screen()
            || self.has_pending_paste()
            || self.is_hints_mode()
            || self.is_vi_mode()
            || self.snapshot.display_offset > 0
            || !self.snapshot.cursor.visible
        {
            self.active_ghost = None;
            self.last_ghost_key = None;
            return;
        }

        let (Some(service), Some(worker)) = (&self.history_service, &self.worker) else {
            self.active_ghost = None;
            return;
        };

        let key = (self.snapshot.generation, service.revision());
        if self.last_ghost_key == Some(key) {
            return;
        }
        self.last_ghost_key = Some(key);

        let Some(prompt) = worker.active_prompt_snapshot_any() else {
            self.active_ghost = None;
            return;
        };
        let cursor_at_end = prompt.line_after_cursor.is_empty();
        if !cursor_at_end || prompt.input.trim().is_empty() || prompt.input.starts_with(' ') {
            self.active_ghost = None;
            return;
        }

        let cwd = self
            .snapshot
            .cwd
            .as_deref()
            .or(prompt.cwd_hint.as_deref())
            .or_else(|| worker.cached_working_directory().as_deref().map(|_| ""))
            .filter(|s| !s.is_empty());
        let cached_os_cwd = if cwd.is_none() {
            worker.cached_working_directory()
        } else {
            None
        };
        let effective_cwd = cwd.or(cached_os_cwd.as_deref());
        let now_ms = i64::try_from(pawsh_core::unix_epoch_ms()).unwrap_or(i64::MAX);

        self.active_ghost = service.ghost_suggestion(&pawsh_core::GhostTextContext {
            prompt_input: &prompt.input,
            cursor_at_end,
            in_alt_screen: false,
            cwd: effective_cwd,
            host: Some(self.history_host.as_str()),
            now_ms,
        });
    }

    /// Attempts to accept active fish-style ghost text on `Right`, `End` (full suffix) or
    /// `Alt+Right` (next word). Returns the accepted text sent to the PTY if handled, or `None`
    /// so the keystroke falls through normally to the PTY (always `None` in alt-screen or mid-line).
    pub fn try_accept_ghost_key(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.ghost_text_enabled
            || !self.is_focused
            || self.in_alt_screen()
            || self.has_pending_paste()
            || self.is_hints_mode()
            || self.is_vi_mode()
            || self.snapshot.display_offset > 0
        {
            return None;
        }
        self.refresh_ghost_text();
        let kind = ghost_text::resolve_ghost_key_accept(
            keystroke,
            self.in_alt_screen(),
            self.active_ghost.is_some(),
        )?;

        // Double-check cursor is still at EOL before stealing Right/End from the PTY.
        let cursor_at_end = self
            .worker
            .as_ref()
            .and_then(SessionWorkerHandle::active_prompt_snapshot_any)
            .is_some_and(|p| p.line_after_cursor.is_empty());
        if !cursor_at_end {
            self.active_ghost = None;
            return None;
        }

        let suggestion = self.active_ghost.as_ref()?;
        let (accepted_slice, rest_slice) =
            ghost_text::split_ghost_acceptance(&suggestion.suffix, kind);
        if accepted_slice.is_empty() {
            return None;
        }
        let accepted = accepted_slice.to_string();
        let remaining = rest_slice.to_string();

        self.send_input_raw(&TerminalInputEvent::Text(accepted.clone()), cx);
        if remaining.is_empty() {
            self.active_ghost = None;
        } else if let Some(ref mut ghost) = self.active_ghost {
            ghost.suffix = remaining;
        }
        self.last_ghost_key = None;
        cx.notify();
        Some(accepted)
    }

    /// Triggers a lightweight repaint when search highlights for this session update.
    #[allow(
        clippy::unused_self,
        reason = "GPUI entity update method requires &mut self to invoke cx.notify()"
    )]
    pub fn notify_search_overlay_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// Pulls the latest snapshot from the bound worker immediately (e.g. after toggling an
    /// OSC 133 command block collapse state).
    pub fn refresh_snapshot_from_worker(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            let _ = worker.take_dirty();
            self.snapshot = worker.latest_snapshot();
            self.record_cursor_trail_if_active(cx);
            self.reconcile_external_snapshot_scroll();
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
            self.refresh_ghost_text();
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
            let os_cwd = worker.cached_working_directory();
            compute_cursor_signature(&self.snapshot, prompt.as_ref(), os_cwd.as_deref(), false)
        } else {
            None
        };
        self.last_minimap_sig = snapshot_minimap_signature(&self.snapshot);
        self.minimap_sync_task = None;
        self.last_overlay_scroll_pos = self.scroll_pos_lines();
        self.worker = Some(worker);
        self.initial_layout_done = false;
        self.pending_resize = None;
        self.last_synced_theme_gen = 0;
        self.last_synced_cell_px = None;
        self.hovered_link = None;
        self.last_hover_cell = None;
        let had_menu = self.pane_context_menu.is_visible();
        self.pane_context_menu.clear_immediate();
        if had_menu
            && self.host_renders_context_menu
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
        self.pending_clipboard_loads.clear();
        let had_pending_paste = self.pending_paste.take().is_some();
        self.vi_state = None;
        self.vi_search_status = None;
        self.vi_search_matches = None;
        self.hint_session = None;
        self.last_a11y_sync_fp = 0;
        self.cache.borrow_mut().clear();
        self.graphics_cache.borrow_mut().clear();
        self.sync_worker_protocol_metrics();
        if had_pending_paste {
            self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
        }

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
                            pane.sync_blink_timer(cx);
                            pane.sync_kitty_animation_timer(pane.reduce_motion, cx);
                            pane.record_cursor_trail_if_active(cx);
                            pane.reconcile_external_snapshot_scroll();
                            if pane.is_vi_mode() {
                                pane.refresh_vi_state_from_worker();
                            }
                            pane.sync_workbench_overlays_if_changed(cx);
                            pane.emit_a11y_snapshot_if_active(cx);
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
        self.sync_blink_timer(cx);
        self.sync_kitty_animation_timer(self.reduce_motion, cx);
        self.sync_connection_banner_timer(cx);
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

        let font_changed = self.terminal_settings.font_family != terminal_settings.font_family
            || self.terminal_settings.font_fallbacks != terminal_settings.font_fallbacks
            || self.terminal_settings.font_size.to_bits() != terminal_settings.font_size.to_bits()
            || self.terminal_settings.line_height.to_bits()
                != terminal_settings.line_height.to_bits()
            || self.terminal_settings.font_ligatures != terminal_settings.font_ligatures
            || self.terminal_settings.font_features != terminal_settings.font_features;
        let terminal_theme_changed = self.theme.terminal_theme_gen != theme.terminal_theme_gen;
        let line_timestamps_changed =
            self.terminal_settings.show_line_timestamps != terminal_settings.show_line_timestamps;

        self.theme = theme;
        self.motion = motion;
        self.terminal_settings = terminal_settings;
        self.bold_as_bright = bold_as_bright;
        self.reduce_motion = next_reduce_motion;
        if font_changed {
            self.font_dirty = true;
        }
        if line_timestamps_changed {
            self.hovered_link = None;
            self.last_hover_cell = None;
        }
        if terminal_theme_changed {
            self.recompute_watermark();
        }

        if !self.motion.allows_smooth_scrolling() || self.reduce_motion {
            let max_history = self.snapshot.history_size;
            let snapped = f32_to_usize_clamped(self.scroll_axis.target.round(), 0, max_history);
            if snapped != self.snapshot.display_offset
                && let Some(worker) = &self.worker
            {
                let delta = scroll_line_delta(snapped, self.snapshot.display_offset);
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

        if (!self.motion.should_animate_overlay() || self.reduce_motion)
            && self.pane_context_menu.is_exiting()
        {
            self.pane_context_menu.clear_immediate();
            if self.host_renders_context_menu
                && let Some(cb) = &self.on_overlay_sync
            {
                cb(cx);
            }
        }

        if !self.terminal_settings.visual_bell
            || ((self.reduce_motion
                || self.motion.effective_reduced_motion
                || !self.motion.enabled)
                && self.visual_bell.mode() == Some(visual_bell::VisualBellMode::Animated))
        {
            self.clear_visual_bell();
        }

        if blink_changed {
            self.cursor_phase_start = Instant::now();
            self.sync_blink_timer(cx);
            self.sync_kitty_animation_timer(self.reduce_motion, cx);
        }
        self.sync_worker_protocol_metrics();
        match self.terminal_settings.clipboard_read_policy {
            ClipboardReadPolicy::Disabled => {
                self.pending_clipboard_loads.clear();
            }
            ClipboardReadPolicy::Allow => {
                while !self.pending_clipboard_loads.is_empty() {
                    let _ = self.approve_pending_clipboard_load(cx);
                }
            }
            ClipboardReadPolicy::Prompt => {}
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
                self.reconcile_external_snapshot_scroll();
            }
        }

        if !visible {
            self.clear_visual_bell();
            self.minimap_sync_task = None;
        }

        if focused {
            self.cursor_phase_start = Instant::now();
        } else {
            let _ = self.close_context_menu(cx);
        }
        if changed {
            if focused && visible {
                self.last_cursor_sig = None;
            }
            self.sync_blink_timer(cx);
            self.sync_kitty_animation_timer(self.reduce_motion, cx);
            self.sync_connection_banner_timer(cx);
            if became_visible {
                self.sync_workbench_overlays_if_changed(cx);
            }
            cx.notify();
        }
    }

    /// Returns whether the owning OS window is currently active/foreground.
    #[inline]
    #[must_use]
    pub const fn is_window_active(&self) -> bool {
        self.window_active
    }

    /// Updates whether the owning OS window is active/foreground, cancelling cursor blink
    /// timers whenever the window loses focus or is minimized (dropping idle wakeups to 0 Hz).
    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active {
            self.pending_click_cursor_move = None;
        }
        if active && self.is_focused {
            self.cursor_phase_start = Instant::now();
        }
        self.sync_blink_timer(cx);
        self.sync_kitty_animation_timer(self.reduce_motion, cx);
        self.sync_connection_banner_timer(cx);
        cx.notify();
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

    /// Triggers a motion-aware visual bell flash on this specific terminal pane when
    /// `[terminal].visual_bell` is enabled and the pane is visible.
    ///
    /// Returns `true` if a visual bell pulse was started, extended, or coalesced.
    pub fn trigger_visual_bell(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.terminal_settings.visual_bell || !self.is_visible {
            return false;
        }
        let reduce_motion = cx.reduce_motion();
        self.reduce_motion = reduce_motion;
        let now = cx.background_executor().now();
        let schedule = self.visual_bell.trigger(now, &self.motion, reduce_motion);
        match schedule {
            visual_bell::VisualBellSchedule::OneShot {
                duration,
                generation,
            } => {
                self.visual_bell_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(duration).await;
                    let _ = this.update(cx, |pane, cx| {
                        if pane.visual_bell.clear_if_generation(generation) {
                            pane.visual_bell_task = None;
                            cx.notify();
                        }
                    });
                }));
                cx.notify();
            }
            visual_bell::VisualBellSchedule::Animate {
                interval,
                generation,
            } => {
                self.visual_bell_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(interval).await;
                        let keep_going = this
                            .update(cx, |pane, cx| {
                                if pane.visual_bell.generation() != Some(generation) {
                                    return false;
                                }
                                let reduced = cx.reduce_motion();
                                pane.reduce_motion = reduced;
                                if !pane.terminal_settings.visual_bell
                                    || !pane.is_visible
                                    || reduced
                                    || pane.motion.effective_reduced_motion
                                    || !pane.motion.enabled
                                {
                                    pane.visual_bell.clear();
                                    pane.visual_bell_task = None;
                                    cx.notify();
                                    return false;
                                }
                                let now = cx.background_executor().now();
                                let still_active = pane.visual_bell.advance(now);
                                if !still_active {
                                    pane.visual_bell_task = None;
                                }
                                cx.notify();
                                still_active
                            })
                            .unwrap_or(false);
                        if !keep_going {
                            break;
                        }
                    }
                }));
                cx.notify();
            }
            visual_bell::VisualBellSchedule::Coalesced => {}
        }
        true
    }

    /// Immediately cancels any active visual bell highlight and drops its timer task.
    pub fn clear_visual_bell(&mut self) {
        self.visual_bell.clear();
        self.visual_bell_task = None;
    }

    /// Returns `true` while this pane currently has an active visual bell pulse.
    #[inline]
    #[must_use]
    pub const fn is_visual_bell_active(&self) -> bool {
        self.visual_bell.is_active()
    }

    #[cfg(test)]
    pub(crate) fn visual_bell_mode_for_test(&self) -> Option<visual_bell::VisualBellMode> {
        self.visual_bell.mode()
    }

    #[cfg(test)]
    pub(crate) fn has_visual_bell_task_for_test(&self) -> bool {
        self.visual_bell_task.is_some()
    }

    /// Updates wallpaper and visual shader effects pushed from `pawsh.window_effects`.
    ///
    /// Zero overhead when empty (`TerminalVisualEffects::default()`).
    pub fn set_visual_effects(&mut self, effects: TerminalVisualEffects, cx: &mut Context<Self>) {
        if self.visual_effects == effects {
            return;
        }
        self.visual_effects = effects;
        if self.visual_effects.cursor_trail_params().is_none() || self.reduce_motion {
            self.cursor_trail.clear();
            self.cursor_trail_task = None;
        }
        cx.notify();
    }

    /// Records the active cursor cell into [`CursorTrailTracker`] ONLY when the `CursorTrail`
    /// shader preset is active and motion is enabled, driving a self-stopping fade loop.
    fn record_cursor_trail_if_active(&mut self, cx: &mut Context<Self>) {
        if self.reduce_motion
            || !self.is_visible
            || !self.is_focused
            || self.snapshot.display_offset > 0
            || !self.snapshot.cursor.visible
        {
            return;
        }
        let Some((decay_ms, _)) = self.visual_effects.cursor_trail_params() else {
            return;
        };
        let moved = self.cursor_trail.record_cursor(
            self.snapshot.cursor.col,
            self.snapshot.cursor.row,
            Instant::now(),
        );
        if moved && self.cursor_trail_task.is_none() {
            let interval = self
                .motion
                .frame_interval()
                .unwrap_or(Duration::from_millis(16))
                .max(Duration::from_millis(16));
            self.cursor_trail_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(interval).await;
                    let keep_going = this
                        .update(cx, |pane, cx| {
                            if pane.reduce_motion
                                || !pane.is_visible
                                || pane.visual_effects.cursor_trail_params().is_none()
                            {
                                pane.cursor_trail.clear();
                                pane.cursor_trail_task = None;
                                return false;
                            }
                            let active =
                                pane.cursor_trail.snapshot_active(Instant::now(), decay_ms);
                            cx.notify();
                            if active.is_empty() {
                                pane.cursor_trail_task = None;
                                false
                            } else {
                                true
                            }
                        })
                        .unwrap_or(false);
                    if !keep_going {
                        break;
                    }
                }
            }));
        }
    }

    /// Synchronizes the active [`pawsh_core::ThemePalette`] and measured cell pixel size into
    /// the bound [`SessionWorkerHandle`] for VT queries (OSC 10/11/12 & CSI 14t/16t/18t).
    fn sync_worker_protocol_metrics(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        if self.last_synced_theme_gen != self.theme.terminal_theme_gen {
            worker.set_theme_palette(&self.theme.palette);
            self.last_synced_theme_gen = self.theme.terminal_theme_gen;
        }
        let metrics = self.current_metrics();
        let cw = f32_to_u16_clamped(metrics.cell_width.round(), 1, u16::MAX);
        let ch = f32_to_u16_clamped(metrics.line_height.round(), 1, u16::MAX);
        if self.last_synced_cell_px != Some((cw, ch)) {
            worker.set_cell_pixel_size(cw, ch);
            self.last_synced_cell_px = Some((cw, ch));
        }
    }

    /// Shows a lightweight auto-dismissing in-pane status banner (e.g. copy/yank/link status).
    pub(super) fn show_feedback_banner(
        &mut self,
        msg: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.pane_feedback_banner = Some(msg.into());
        self.feedback_clear_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FEEDBACK_BANNER_TTL).await;
            let _ = this.update(cx, |pane, cx| {
                pane.pane_feedback_banner = None;
                pane.feedback_clear_task = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Configures whether this pane is running inside a protected environment (e.g. `PROD`/`STAGING`)
    /// for multi-line paste safety guards.
    pub fn set_protected_env(&mut self, protected: bool) {
        self.explicit_protected_env = protected;
    }

    /// Returns `true` when this pane is in a protected environment (`PROD`/`STAGING` or explicit flag).
    #[inline]
    #[must_use]
    pub fn is_protected_env(&self) -> bool {
        is_protected_environment(self.active_env_style.as_ref(), self.explicit_protected_env)
    }

    /// Handles a raw GPUI [`KeyDownEvent`], supporting Kitty repeat (`is_held`) and platform
    /// Vi (`Cmd/Ctrl+Shift+Space`) & Quick Select Hints (`Cmd/Ctrl+Shift+O`) toggle chords.
    pub fn send_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let ks = &event.keystroke;
        let mods = gpui_to_term_modifiers(ks.modifiers);
        let key_lower = ks.key.as_str();
        if !event.is_held {
            if key_lower == "space" && is_vi_mode_toggle_shortcut(KeyCode::Char(' '), mods) {
                self.toggle_vi_mode(cx);
                return true;
            }
            if key_lower.eq_ignore_ascii_case("o")
                && is_hints_mode_toggle_shortcut(KeyCode::Char('o'), mods)
            {
                self.toggle_hints_mode(cx);
                return true;
            }
        }
        let policy = KeyInputPolicy::for_keystroke_on_current_platform(
            self.terminal_settings.option_as_alt,
            ks.modifiers.alt,
        );
        if let Some(input_ev) = key_down_to_terminal_input_with_policy(event, policy) {
            self.send_input(&input_ev, cx);
            true
        } else {
            false
        }
    }

    /// Forwards a GPUI [`KeyUpEvent`] as a Kitty `KeyEventKind::Release` event when the bound
    /// session has enabled `KittyKeyboardFlags::REPORT_EVENT_TYPES`.
    pub fn send_key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) -> bool {
        if self.pending_paste.is_some() || self.hint_session.is_some() || self.is_vi_mode() {
            return false;
        }
        let Some(worker) = &self.worker else {
            return false;
        };
        if !worker
            .kitty_keyboard_flags()
            .contains(KittyKeyboardFlags::REPORT_EVENT_TYPES)
        {
            return false;
        }
        let policy = KeyInputPolicy::for_keystroke_on_current_platform(
            self.terminal_settings.option_as_alt,
            event.keystroke.modifiers.alt,
        );
        if let Some(input_ev) = key_up_to_terminal_input_with_policy(event, policy) {
            self.send_input_raw(&input_ev, cx);
            true
        } else {
            false
        }
    }

    /// Encodes and forwards a keyboard/text/paste/mouse event to the live PTY worker,
    /// intercepting in-pane Vi/Copy Mode, Quick Select Hints, and Multi-Line Paste Safety Guard.
    ///
    /// Lock-free on the hot path (`display_offset == 0`): reads the mirrored `TermMode`
    /// atomics directly via [`SessionWorkerHandle::encode_input`] without touching the
    /// engine mutex even during high-bandwidth output floods!
    pub fn send_input(&mut self, event: &TerminalInputEvent, cx: &mut Context<Self>) {
        if !matches!(event, TerminalInputEvent::Mouse { .. }) {
            self.pending_click_cursor_move = None;
        }
        // 1. Check in-pane Vi / Hints toggle chords (Ctrl+Shift+Space / Ctrl+Shift+O).
        match event {
            TerminalInputEvent::Key { code, modifiers } => {
                if is_vi_mode_toggle_shortcut(*code, *modifiers) {
                    self.toggle_vi_mode(cx);
                    return;
                }
                if is_hints_mode_toggle_shortcut(*code, *modifiers) {
                    self.toggle_hints_mode(cx);
                    return;
                }
            }
            TerminalInputEvent::KeyEvent(ev) if ev.kind == KeyEventKind::Press => {
                if is_vi_mode_toggle_shortcut(ev.code, ev.modifiers) {
                    self.toggle_vi_mode(cx);
                    return;
                }
                if is_hints_mode_toggle_shortcut(ev.code, ev.modifiers) {
                    self.toggle_hints_mode(cx);
                    return;
                }
            }
            _ => {}
        }

        // 2. Active multi-line paste confirmation modal absorbs keyboard input.
        if self.pending_paste.is_some() {
            self.dispatch_paste_modal_input(event, cx);
            return;
        }

        // 3. Active Quick Select / Hints overlay absorbs keyboard input.
        if self.hint_session.is_some() {
            self.dispatch_hints_input(event, cx);
            return;
        }

        // 4. Active Vi / Copy Mode absorbs keyboard & printable text input.
        if self.is_vi_mode() {
            match event {
                TerminalInputEvent::Text(text) => {
                    for ch in text.chars() {
                        self.dispatch_vi_key(KeyCode::Char(ch), TermModifiers::empty(), cx);
                        if !self.is_vi_mode() {
                            break;
                        }
                    }
                    return;
                }
                TerminalInputEvent::Key { code, modifiers } => {
                    self.dispatch_vi_key(*code, *modifiers, cx);
                    return;
                }
                TerminalInputEvent::KeyEvent(ev) => {
                    if ev.kind != KeyEventKind::Release {
                        let (code, mods) = resolve_vi_key_event(ev);
                        self.dispatch_vi_key(code, mods, cx);
                    }
                    return;
                }
                _ => {}
            }
        }

        // 5. Multi-Line Paste Safety Guard interception for every paste entry point.
        if let TerminalInputEvent::Paste(text) = event {
            let bracketed = self
                .worker
                .as_ref()
                .is_some_and(|w| w.mode_flags().contains(TerminalModeFlags::BRACKETED_PASTE));
            let protected = self.is_protected_env();
            if self
                .terminal_settings
                .paste_safety
                .should_confirm(text, bracketed, protected)
            {
                let prompt = PendingPastePrompt::new(text.clone(), bracketed, protected);
                let line_count = prompt.line_count;
                let char_count = prompt.text.chars().count();
                self.pending_paste = Some(prompt);
                self.emit_a11y_event(
                    PaneA11yEvent::PasteConfirmOpened {
                        line_count,
                        char_count,
                    },
                    cx,
                );
                self.sync_workbench_overlays_if_changed(cx);
                cx.notify();
                return;
            }
        }

        self.send_input_raw(event, cx);
    }

    /// Returns `true` when the active session has bracketed paste mode (`DECSET 2004`) enabled.
    #[inline]
    #[must_use]
    pub fn bracketed_paste_enabled(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|w| w.mode_flags().contains(TerminalModeFlags::BRACKETED_PASTE))
    }

    /// Sends an input event directly to the PTY without triggering the interactive multi-line
    /// paste confirmation dialog (used when Ctrl+R History Search explicitly inserts a chosen
    /// command via `TerminalInputEvent::Paste` so bracketed paste protects multiline lines).
    pub fn send_input_bypassing_paste_guard(
        &mut self,
        event: &TerminalInputEvent,
        cx: &mut Context<Self>,
    ) {
        self.send_input_raw(event, cx);
    }

    fn send_input_raw(&mut self, event: &TerminalInputEvent, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let resets_scroll = match event {
            TerminalInputEvent::Key { .. }
            | TerminalInputEvent::Text(_)
            | TerminalInputEvent::Paste(_)
            | TerminalInputEvent::RawBytes(_) => true,
            TerminalInputEvent::KeyEvent(ev) => ev.kind != KeyEventKind::Release,
            _ => false,
        };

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

    /// Zero-allocation fast path for committed keyboard/IME text (`j`/`k` repeat, normal typing).
    ///
    /// Preserves paste-guard, hints, Vi-mode, Kitty `REPORT_ALL_KEYS_AS_ESC`, and scrollback
    /// snap-to-bottom semantics while avoiding `String` / `Vec<u8>` / `Bytes` allocations and
    /// Tokio write-pump hops on standard UTF-8 terminal typing.
    pub fn send_committed_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.pending_click_cursor_move = None;
        if self.pending_paste.is_some() || self.hint_session.is_some() || self.is_vi_mode() {
            let ev = TerminalInputEvent::Text(text.to_string());
            self.send_input(&ev, cx);
            return;
        }
        let Some(worker) = self.worker.clone() else {
            return;
        };
        if worker
            .kitty_keyboard_flags()
            .contains(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC)
        {
            let ev = TerminalInputEvent::Text(text.to_string());
            self.send_input_raw(&ev, cx);
            return;
        }

        let had_subpixel_scroll = self.scroll_axis.current > 0.0 || self.scroll_axis.target > 0.0;
        let scrolled_back = if self.snapshot.display_offset > 0 || had_subpixel_scroll {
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

        self.cursor_phase_start = Instant::now();
        self.scroll_axis.snap(0.0);
        self.scroll_last_step_at = None;
        self.scroll_wake_task = None;
        self.last_synced_display_offset = 0;
        self.overscan_top_cache = None;
        self.last_overlay_scroll_y = 0.0;

        worker.write_slice(text.as_bytes());

        if scrolled_back || had_subpixel_scroll {
            if scrolled_back {
                self.snapshot = worker.latest_snapshot();
            }
            self.snap_scroll_to_snapshot();
            self.sync_workbench_overlays_if_changed(cx);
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

    /// Returns `true` when the cursor blink timer should actively run for this pane.
    #[inline]
    fn should_run_blink_timer(&self, reduce_motion: bool) -> bool {
        self.is_focused
            && self.is_visible
            && self.window_active
            && self.connection_state.is_connected()
            && !reduce_motion
            && !self.motion.effective_reduced_motion
            && self.snapshot.display_offset == 0
            && self.snapshot.cursor.visible
            && self.effective_blink_style(reduce_motion).is_blinking()
    }

    /// Starts or cancels the per-pane cursor blink timer.
    ///
    /// Runs ONLY when this pane is focused, visible, the owning OS window is active,
    /// `display_offset == 0`, `cursor.visible == true`, `effective_blink_style()` is blinking
    /// (`Solid` schedules **0** background timers), and OS/policy `reduce_motion` is disabled.
    fn sync_blink_timer(&mut self, cx: &mut Context<Self>) {
        if !self.should_run_blink_timer(self.reduce_motion) {
            self.blink_task = None;
            self.blink_interval = None;
            return;
        }

        let style = self.effective_blink_style(self.reduce_motion);
        let rate_ms = self.terminal_settings.cursor_blink_rate_ms;
        let Some(interval) = resolve_cursor_tick_interval(style, rate_ms, &self.motion) else {
            // `CursorBlinkStyle::Solid` -> 0 idle wakeups!
            self.blink_task = None;
            self.blink_interval = None;
            return;
        };

        if self.blink_task.is_some() && self.blink_interval == Some(interval) {
            return;
        }
        self.blink_interval = Some(interval);

        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |pane, cx| {
                        let reduced = cx.reduce_motion();
                        if !pane.should_run_blink_timer(reduced) {
                            pane.blink_task = None;
                            pane.blink_interval = None;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.blink_task = Some(task);
    }

    fn ensure_font_bundle(&mut self, window: &Window) -> Arc<ResolvedFontBundle> {
        let scale_bits = window.scale_factor().to_bits();
        if !self.font_dirty
            && self.font_scale_bits == scale_bits
            && let Some(bundle) = &self.font_bundle
        {
            return Arc::clone(bundle);
        }

        let chain = self.terminal_settings.font_chain();
        let key = FontConfigKey::with_ligatures(
            chain,
            self.terminal_settings.font_size,
            self.terminal_settings.line_height,
            self.terminal_settings.font_ligatures,
            self.terminal_settings.font_features.clone(),
        );
        if self.font_key.as_ref() == Some(&key)
            && self.font_scale_bits == scale_bits
            && let Some(bundle) = &self.font_bundle
        {
            self.font_dirty = false;
            return Arc::clone(bundle);
        }

        let bundle = ResolvedFontBundle::resolve_cached(&key, window);
        self.font_key = Some(key);
        self.font_bundle = Some(Arc::clone(&bundle));
        self.font_dirty = false;
        self.font_scale_bits = scale_bits;
        self.sync_worker_protocol_metrics();
        bundle
    }

    fn current_metrics(&self) -> CellMetrics {
        if !self.font_dirty
            && let Some(bundle) = &self.font_bundle
        {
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
        let left_inset = self.content_left_inset_px();
        let local = point(
            window_pos.x - bounds.origin.x - px(left_inset),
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

    /// Computes exact pixel coordinates `(x, y)` relative to the terminal grid origin
    /// for DECSET 1016 (SGR-Pixel) mouse reporting.
    pub(super) fn local_pixel_for_window_pos(&self, window_pos: Point<Pixels>) -> (u16, u16) {
        let bounds = self.bounds_cell.get();
        let padding = self.theme.surface_style.terminal_padding;
        let left_inset = self.content_left_inset_px();
        let gx = f32::from(window_pos.x - bounds.origin.x) - padding - left_inset;
        let gy = f32::from(window_pos.y - bounds.origin.y) - padding - self.scroll_offset_y();
        let clamped_x = if gx.is_finite() {
            gx.round().clamp(0.0, f32::from(u16::MAX))
        } else {
            0.0
        };
        let clamped_y = if gy.is_finite() {
            gy.round().clamp(0.0, f32::from(u16::MAX))
        } else {
            0.0
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped finite pixel coordinate strictly within 0..=u16::MAX"
        )]
        {
            (clamped_x as u16, clamped_y as u16)
        }
    }

    /// Schedules a one-shot wakeup for active Kitty graphics animations ONLY while visible,
    /// active, non-reduced-motion, and an animation is actively playing (zero idle wakeups).
    fn sync_kitty_animation_timer(&mut self, reduce_motion: bool, cx: &mut Context<Self>) {
        if !self.is_visible
            || !self.window_active
            || reduce_motion
            || self.motion.effective_reduced_motion
            || !self
                .snapshot
                .mode
                .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
        {
            self.kitty_anim_task = None;
            return;
        }
        let Some(deadline) = self
            .worker
            .as_ref()
            .and_then(SessionWorkerHandle::next_animation_deadline)
        else {
            self.kitty_anim_task = None;
            return;
        };
        if self
            .kitty_anim_task
            .as_ref()
            .is_some_and(|(scheduled, _)| *scheduled == deadline)
        {
            return;
        }
        let delay = deadline
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(8));
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |pane, cx| {
                pane.kitty_anim_task = None;
                let reduced = cx.reduce_motion();
                pane.reduce_motion = reduced;
                if !pane.is_visible
                    || !pane.window_active
                    || reduced
                    || pane.motion.effective_reduced_motion
                {
                    return;
                }
                let advanced = pane
                    .worker
                    .as_ref()
                    .is_some_and(|w| w.advance_animations(Instant::now()));
                if advanced && let Some(worker) = &pane.worker {
                    pane.snapshot = worker.latest_snapshot();
                    cx.notify();
                }
                pane.sync_kitty_animation_timer(reduced, cx);
            });
        });
        self.kitty_anim_task = Some((deadline, task));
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
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
            if let Some(cb) = &self.on_size_changed {
                cb(self.session_id, measured, cx);
            }
            cx.notify();
        }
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
    pub(crate) fn terminal_settings_for_test(&self) -> &TerminalSettings {
        &self.terminal_settings
    }

    #[cfg(test)]
    pub(crate) fn theme_for_test(&self) -> &Arc<ResolvedTheme> {
        &self.theme
    }

    #[cfg(test)]
    pub(crate) fn visual_effects_for_test(&self) -> &TerminalVisualEffects {
        &self.visual_effects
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
        let prev_line_height = self.font_bundle.as_ref().map(|b| b.metrics.line_height);
        let font_bundle = self.ensure_font_bundle(window);
        let line_height_changed = prev_line_height
            .is_some_and(|prev| (prev - font_bundle.metrics.line_height).abs() > 0.05);
        let reduce_motion = cx.reduce_motion();
        self.reduce_motion = reduce_motion;
        if self.should_run_blink_timer(reduce_motion) != self.blink_task.is_some() {
            self.sync_blink_timer(cx);
        }
        self.sync_kitty_animation_timer(reduce_motion, cx);
        self.emit_a11y_snapshot_if_active(cx);
        self.refresh_ghost_text();
        let active_ghost_text = self
            .active_ghost
            .as_ref()
            .filter(|g| !g.suffix.is_empty())
            .map(|g| SharedString::from(g.suffix.clone()));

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

        if self.is_visible && self.on_overlay_sync.is_some() {
            if line_height_changed && self.command_blocks_overlay_active && self.last_blocks_fp != 0
            {
                defer_overlay_sync = true;
            }
            if ((self.command_blocks_overlay_active && self.last_blocks_fp != 0)
                || self.custom_scrollbar_active)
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
        }

        let blink_style = self.effective_blink_style(reduce_motion);
        let cursor_blink_active = self.window_active && blink_style.is_blinking();
        let cursor_alpha = if cursor_blink_active {
            blink_style.opacity_at(
                self.cursor_phase_start.elapsed().as_secs_f32(),
                self.terminal_settings.cursor_blink_rate_ms,
                reduce_motion || self.motion.effective_reduced_motion,
            )
        } else {
            1.0
        };

        let weak = cx.weak_entity();
        let app_handle = cx.to_async();

        let watermark = self.resolved_watermark.clone();
        let watermark_scale = self.resolved_watermark_scale;

        let search_matches = self.vi_search_matches.clone().or_else(|| {
            self.search_overlay_store
                .as_ref()
                .and_then(|store| store.get(self.session_id))
        });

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
                    Rc::new(move |_window: &mut Window, cx: &mut gpui_kit::App| {
                        let _ = end_weak.update(cx, |pane, cx| {
                            pane.finish_selection(cx);
                        });
                    });
                cb
            });

        let hovered_link_span = self.hovered_link.as_ref().map(|h| {
            (
                h.link.row,
                h.link.start_col,
                h.link.end_col,
                h.modifier_active,
            )
        });
        let vi_cursor = self
            .vi_state
            .as_ref()
            .and_then(|st| vi_cursor_viewport_pos(st, &self.snapshot));

        let has_wallpaper = self.visual_effects.has_wallpaper();
        let active_shader = self
            .visual_effects
            .shader
            .filter(effects::ShaderEffectsSpec::is_active);
        let cursor_trail_samples = if let Some((decay_ms, _)) =
            self.visual_effects.cursor_trail_params()
            && !self.reduce_motion
            && self.is_visible
            && self.snapshot.display_offset == 0
        {
            let samples = self.cursor_trail.snapshot_active(Instant::now(), decay_ms);
            if samples.is_empty() {
                self.cursor_trail_task = None;
            }
            samples
        } else {
            Vec::new()
        };

        let visible_images = if self
            .snapshot
            .mode
            .contains(TerminalModeFlags::HAS_INLINE_GRAPHICS)
        {
            self.worker.as_ref().map_or_else(
                pawsh_core::empty_visible_images,
                SessionWorkerHandle::latest_visible_images,
            )
        } else {
            pawsh_core::empty_visible_images()
        };

        let canvas = TerminalCanvas::new(
            ElementId::from(("terminal-canvas", self.pane_id.as_u64())),
            Arc::clone(&self.snapshot),
            Arc::clone(&self.theme),
            font_bundle,
            self.terminal_settings.cursor_style,
            cursor_blink_active,
            self.bold_as_bright,
            Rc::clone(&self.cache),
            Rc::clone(&self.bounds_cell),
        )
        .focused(self.is_focused && self.connection_state.is_connected())
        .minimum_contrast(self.terminal_settings.effective_minimum_contrast())
        .experimental_bidi(self.terminal_settings.experimental_bidi)
        .show_line_timestamps(self.terminal_settings.show_line_timestamps)
        .cursor_opacity(cursor_alpha)
        .cursor_rect_cell(Rc::clone(&self.cursor_rect_cell))
        .highlighter(self.highlighter.clone())
        .watermark(watermark)
        .watermark_scale(watermark_scale)
        .content_right_inset(self.custom_scrollbar_inset_px)
        .hide_scrollbar(self.custom_scrollbar_active)
        .search_matches(search_matches)
        .hovered_link(hovered_link_span)
        .vi_cursor(vi_cursor)
        .skip_base_bg(has_wallpaper)
        .shader(active_shader)
        .cursor_trail(cursor_trail_samples)
        .visible_images(visible_images)
        .graphics_cache(Rc::clone(&self.graphics_cache))
        .ghost_text(active_ghost_text)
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
        let pointer_link_active = self
            .hovered_link
            .as_ref()
            .is_some_and(|h| h.modifier_active);

        let locale = global_i18n().locale();
        let pane_a11y_label = self
            .snapshot
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || {
                    pawsh_ui::a11y::A11yKey::TerminalDefaultLabel
                        .resolve(locale)
                        .to_string()
                },
                ToString::to_string,
            );
        let gpui_a11y_snapshot = if window.is_a11y_active() {
            use std::hash::{Hash, Hasher};
            let mut hasher = rustc_hash::FxHasher::default();
            self.snapshot.generation.hash(&mut hasher);
            self.snapshot.display_offset.hash(&mut hasher);
            self.snapshot.cursor.row.hash(&mut hasher);
            self.snapshot.cursor.col.hash(&mut hasher);
            self.snapshot.mode.bits().hash(&mut hasher);
            if let Some(sel) = self.snapshot.selection {
                sel.start.line.hash(&mut hasher);
                sel.start.col.hash(&mut hasher);
                sel.end.line.hash(&mut hasher);
                sel.end.col.hash(&mut hasher);
                sel.block.hash(&mut hasher);
            }
            self.vi_state.is_some().hash(&mut hasher);
            self.hint_session
                .as_ref()
                .map(|h| h.hints().len())
                .hash(&mut hasher);
            self.hovered_link
                .as_ref()
                .map(|h| h.display_target.as_str())
                .hash(&mut hasher);
            locale.hash(&mut hasher);
            pane_a11y_label.hash(&mut hasher);
            let cache_key = hasher.finish();

            let (index, summary) = match self.gpui_a11y_cache.as_ref() {
                Some((cached_key, idx, sum)) if *cached_key == cache_key => {
                    (Arc::clone(idx), Arc::clone(sum))
                }
                _ => {
                    let mode_state = self.a11y_mode_state(Some(pane_a11y_label.clone()));
                    let (idx, sum) = pawsh_ui::a11y::TerminalA11yAdapter::extract_index_and_summary(
                        locale,
                        &self.snapshot,
                        &mode_state,
                    );
                    let idx = Arc::new(idx);
                    let sum = Arc::new(sum);
                    self.gpui_a11y_cache = Some((cache_key, Arc::clone(&idx), Arc::clone(&sum)));
                    (idx, sum)
                }
            };
            let bounds = pawsh_ui::a11y::A11yBounds::from_gpui(self.bounds_cell.get());
            Some((index, summary, bounds))
        } else {
            self.gpui_a11y_cache = None;
            None
        };

        let mut root = div()
            .id(ElementId::from(("terminal-pane", self.pane_id.as_u64())))
            .role(gpui_kit::Role::Terminal)
            .aria_label(pane_a11y_label)
            .when_some(gpui_a11y_snapshot, |d, (index, summary, bounds)| {
                d.a11y_synthetic_children(move |builder| {
                    pawsh_ui::a11y::populate_gpui_terminal_subtree(
                        builder,
                        &index,
                        Some(&summary),
                        bounds,
                    );
                })
            })
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor(if self.scrollbar_hovered || self.scrollbar_dragging {
                gpui_kit::CursorStyle::Arrow
            } else if pointer_link_active {
                gpui_kit::CursorStyle::PointingHand
            } else {
                gpui_kit::CursorStyle::IBeam
            })
            .can_drop(|value, _, _| value.is::<ExternalPaths>())
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(drag_bg_tint))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &gpui_kit::DragMoveEvent<ExternalPaths>, window, cx| {
                    let count = event.drag(cx).paths().len();
                    this.on_external_paths_hover(count, window, cx);
                },
            ))
            .on_drop::<ExternalPaths>(cx.listener(Self::on_external_paths_drop))
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                let mut dirty = false;
                if !*hovered && this.scrollbar_hovered && !this.scrollbar_dragging {
                    this.scrollbar_hovered = false;
                    this.sync_scrollbar_targets(cx);
                    dirty = true;
                }
                if !*hovered && this.hovered_link.take().is_some() {
                    this.last_hover_cell = None;
                    this.emit_a11y_snapshot_if_active(cx);
                    dirty = true;
                }
                if dirty {
                    cx.notify();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _window, cx| {
                this.send_key_up(event, cx);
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
            .when(has_wallpaper, |d| d.bg(self.theme.term_bg))
            .when_some(
                has_wallpaper
                    .then_some(self.visual_effects.wallpaper.as_ref())
                    .flatten(),
                |d, wp| d.child(render_wallpaper_layer(wp)),
            )
            .child(canvas);

        if let Some(veil) =
            reconnect::render_pane_dim_veil(self.pane_id, &self.connection_banner, &self.theme)
        {
            root = root.child(veil);
        }

        if let Some(session) = &self.hint_session {
            root = root.child(self.render_hints_overlay(session, scroll_offset_y, cx));
        } else if let Some(vi_state) = &self.vi_state
            && vi_state.active
        {
            root = root.child(self.render_vi_status_overlay(vi_state));
        } else if let Some(hovered) = &self.hovered_link {
            root = root.child(self.render_hovered_link_tooltip(hovered));
        }

        if let Some(msg) = &self.pane_feedback_banner {
            root = root.child(self.render_feedback_banner(msg.clone()));
        }

        let minimap_right_inset = self.minimap_right_inset_px();
        if self.connection_banner.is_banner_visible() {
            let i18n = global_i18n().snapshot();
            let weak_retry = cx.weak_entity();
            let retry_sink = Rc::clone(&self.action_sink);
            let retry_sid = self.session_id;
            let cancel_sink = Rc::clone(&self.action_sink);
            let cancel_sid = self.session_id;
            let weak_dismiss = cx.weak_entity();
            let callbacks = reconnect::PaneConnectionBannerCallbacks {
                reconnect_now: Rc::new(move |window, cx| {
                    let _ = weak_retry.update(cx, Self::mark_reconnect_attempting_now);
                    retry_sink(HostAction::ReconnectSession(retry_sid), window, cx);
                }),
                cancel_reconnect: Rc::new(move |window, cx| {
                    cancel_sink(
                        reconnect::cancel_reconnect_host_action(cancel_sid),
                        window,
                        cx,
                    );
                }),
                dismiss: Rc::new(move |_window, cx| {
                    let _ = weak_dismiss.update(cx, Self::dismiss_connection_banner);
                }),
            };
            if let Some(banner) = reconnect::render_pane_connection_banner(
                self.pane_id,
                self.session_id,
                self.is_local,
                &self.connection_banner,
                Instant::now(),
                minimap_right_inset,
                &self.theme,
                self.motion,
                &i18n,
                callbacks,
            ) {
                root = root.child(banner);
            }
        }

        if !self.pending_clipboard_loads.is_empty() {
            root = root.child(self.render_osc52_prompt_banner(cx));
        }

        if let Some(prompt) = &self.pending_paste {
            root = root.child(self.render_paste_guard_modal(prompt, cx));
        }

        if !self.host_renders_context_menu {
            let menu_was_visible = self.pane_context_menu.is_visible();
            let context_menu_progress = if self.pane_context_menu.rendered().is_some() {
                self.pane_context_menu
                    .tick_with_cx(window, cx, &self.motion)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            if menu_was_visible
                && !self.pane_context_menu.is_visible()
                && self.theme.components.acrylic_blur
                && let Some(cb) = self.on_overlay_sync.clone()
            {
                window.defer(cx, move |_, cx| {
                    cb(cx);
                });
            }
            if let Some(menu) = self.pane_context_menu.rendered().cloned() {
                let phase = self.pane_context_menu.phase();
                root = root.child(self.render_context_menu(
                    &menu,
                    phase,
                    context_menu_progress,
                    window,
                    cx,
                ));
            }
        }

        // Non-layout visual bell perimeter highlight (0 elements / 0 timers when idle).
        if self.terminal_settings.visual_bell
            && self.is_visible
            && let Some(frame) = self.visual_bell.frame_at(cx.background_executor().now())
        {
            let style = visual_bell::resolve_visual_bell_style(&self.theme, frame);
            root = root.child(visual_bell::render_visual_bell_overlay_with_right_inset(
                self.pane_id,
                style,
                minimap_right_inset,
            ));
        }

        // Non-layout 2px perimeter drop highlight overlay (avoids shrinking canvas & triggering SIGWINCH).
        if self.is_file_drag_over {
            let bw = px(2.0);
            root = root.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right(px(minimap_right_inset))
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
                    ),
            );
        }

        root
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod overlay_sync_tests;
