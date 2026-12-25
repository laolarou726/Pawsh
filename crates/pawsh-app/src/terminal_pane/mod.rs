//! Isolated per-pane GPUI entity (`TerminalPaneView`) decoupling high-frequency terminal
//! rendering, PTY dirty wakeups, cursor blink, mouse selection, and scrolling from root
//! workbench chrome.

use pawsh_ui::ui_rem;
pub mod canvas;
pub mod effects;
pub mod font_plan;
pub mod graphics;
pub mod hyperlinks;
pub mod input;
pub mod modes;
pub mod paste_guard;
pub mod prep;
pub mod vector_glyphs;

use crate::i18n::WorkbenchKey;
use canvas::{SelectionEndCallback, TerminalCanvas};
use effects::{CursorTrailTracker, TerminalVisualEffects, render_wallpaper_layer};
use font_plan::{CellMetrics, FontConfigKey, ResolvedFontBundle, pixel_to_cell};
use gpui_kit::{
    Bounds, ClipboardItem, Context, ElementId, ExternalPaths, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent, ShapedLine,
    SharedString, StatefulInteractiveElement, Styled, Task, TouchPhase, Window, div, point, px,
};
use hyperlinks::{HoveredLink, format_link_target, is_link_activation_modifier, open_link_target};
use input::{ScrollAccumulator, key_down_to_terminal_input, key_up_to_terminal_input};
use modes::{
    hint_match_to_openable_target, is_hints_mode_toggle_shortcut, is_vi_mode_toggle_shortcut,
    vi_cursor_viewport_pos, vi_mode_pill_label,
};
use paste_guard::{PendingPastePrompt, is_protected_environment};
use pawsh_components::{Badge, Button, ButtonVariant, ControlSize, Tone};
use pawsh_config::{
    ClickToMoveCursorMode, ClipboardReadPolicy, RightClickAction, TerminalSettings,
};
use pawsh_core::{
    ClipboardLoadRequest, CommandBlockVisualSpan, CursorBlinkStyle, EnvironmentVisualStyle,
    HyperlinkSpec, KeyCode, KeyEventKind, KittyKeyboardFlags, Modifiers as TermModifiers,
    MouseButton as TermMouseButton, MouseEventKind, PaneId, RgbColor, RowHighlighter, SessionId,
    SessionWatermark, TerminalInputEvent, TerminalKeyEvent, TerminalModeFlags,
    TerminalProtocolEvent, TerminalSize, TerminalSnapshot, global_i18n,
};
use pawsh_motion::{
    MotionTokens, PopoverEdge, PrepaintMotionElement, PresencePhase, PresenceSlot,
    SmoothScrollAxis, SmoothScrollExt, SpringPreset, SpringValue, lerp_hsla, schedule_frame_wake,
    with_hover_motion_cx,
};
use pawsh_plugin_api::{CommandId, HookFlags, HostAction, SearchOverlayStore};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_term::{
    DetectedLink, HintInputOutcome, HintMatch, HintScanConfig, HintSession, LinkTarget,
    PromptSnapshot, ViKeyOutcome, ViModeState, ViSearchDirection, ViSelectionMode, link_at_cell,
    scan_viewport_hints,
};
use pawsh_ui::a11y::TerminalA11yModeState;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, I18nUiExt, IconName, MotionPolicy,
    ResolvedTheme, WhenExt, render_icon, rgb_to_hsla,
};
use prep::TerminalCanvasCache;
use rustc_hash::FxHasher;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Debounce delay before forwarding interactive window/pane resizes to PTY (`SIGWINCH`),
/// eliminating multi-frame prompt-staircase storms during drags and sidebar transitions.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(85);

/// Delay before the overlay scrollbar auto-fades when idle at the bottom of scrollback.
const SCROLLBAR_IDLE_FADE_DELAY: Duration = Duration::from_millis(900);

/// Hit-strip width (px) along the right edge of the terminal canvas for scrollbar hover/drag.
const SCROLLBAR_HIT_WIDTH_PX: f32 = 14.0;

/// Maximum queued OSC 52 clipboard-read confirmation requests retained per pane.
const MAX_PENDING_CLIPBOARD_LOADS: usize = 8;

/// Auto-dismiss duration for transient in-pane feedback pills (copy/yank/link/hint status).
const FEEDBACK_BANNER_TTL: Duration = Duration::from_millis(2200);

/// Minimum cadence for content-only minimap overlay syncs during high-throughput PTY floods
/// (scroll-position changes always sync immediately).
const MINIMAP_CONTENT_SYNC_MIN_INTERVAL: Duration = Duration::from_millis(120);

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
pub type ResizeNotifyCallback = Rc<dyn Fn(SessionId, TerminalSize, &mut gpui_kit::App)>;

/// Optional callback notifying the workbench when external files hover or leave a remote pane.
pub type FileHoverCallback =
    Rc<dyn Fn(PaneId, SessionId, bool, usize, &mut Window, &mut gpui_kit::App)>;

/// Lightweight callback requesting a workbench chrome/overlay repaint when pane-anchored
/// overlays (OSC 133 Command Blocks or IntelliSense cursor prompt) change.
pub type OverlaySyncCallback = Rc<dyn Fn(&mut gpui_kit::App)>;

/// Lightweight accessibility notification emitted by [`TerminalPaneView`] toward its owning
/// workbench without ever triggering a root workbench re-render (`cx.notify()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneA11yEvent {
    /// Active pane snapshot, cursor, selection, bounds, or hovered hyperlink updated.
    SnapshotOrStateChanged,
    /// Interactive Vi / Copy Mode or Quick Select Hints mode transitioned.
    ModeTransition,
    /// Multi-line paste safety confirmation modal opened with `(line_count, char_count)`.
    PasteConfirmOpened {
        line_count: usize,
        char_count: usize,
    },
    /// Multi-line paste safety confirmation modal closed (confirmed or cancelled).
    PasteConfirmClosed,
}

/// Optional callback forwarding pane accessibility events to [`pawsh_ui::a11y::A11yController`].
pub type A11yEventCallback = Rc<dyn Fn(PaneId, PaneA11yEvent, &mut gpui_kit::App)>;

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
fn gpui_to_term_modifiers(m: gpui_kit::Modifiers) -> pawsh_core::Modifiers {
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
    os_cwd: Option<&str>,
    pane_in_mode: bool,
) -> CursorSignature {
    if pane_in_mode {
        return None;
    }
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
    0xff_u8.hash(&mut input_hasher);
    p.line_after_cursor.hash(&mut input_hasher);
    let mut cwd_hasher = FxHasher::default();
    snap.cwd.as_deref().hash(&mut cwd_hasher);
    0xff_u8.hash(&mut cwd_hasher);
    os_cwd.hash(&mut cwd_hasher);
    0xff_u8.hash(&mut cwd_hasher);
    p.cwd_hint.as_deref().hash(&mut cwd_hasher);
    Some((
        snap.cursor.row,
        snap.cursor.col,
        input_hasher.finish(),
        cwd_hasher.finish(),
    ))
}

/// Snapshot of an open or exiting terminal right-click context menu.
#[derive(Clone, Debug, PartialEq)]
struct PaneContextMenuState {
    open_seq: u64,
    local_pos: Point<Pixels>,
    link: Option<DetectedLink>,
}

/// Tracks an in-progress single left-click eligible to move the terminal cursor on mouse-up
/// when released on the same cell without dragging a text selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingClickCursorMove {
    col: u16,
    row: u16,
    alt: bool,
    moved: bool,
}

/// Returns `true` when a single left-click with `modifiers` is eligible for click-to-move-cursor
/// under the configured [`ClickToMoveCursorMode`].
#[inline]
#[must_use]
fn click_to_move_cursor_eligible(
    mode: ClickToMoveCursorMode,
    click_count: usize,
    modifiers: gpui_kit::Modifiers,
) -> bool {
    if click_count > 1 || modifiers.shift || modifiers.control || modifiers.platform {
        return false;
    }
    match mode {
        ClickToMoveCursorMode::Off => false,
        ClickToMoveCursorMode::AltClick => modifiers.alt,
        ClickToMoveCursorMode::Click => true,
    }
}

/// Determines whether the context menu unfolds downward from the cursor (`Top`) or upward
/// when clamped against the bottom edge of the pane (`Bottom`).
#[inline]
fn context_menu_anchor_edge(local_y: f32, clamped_y: f32, menu_h: f32) -> PopoverEdge {
    if local_y > clamped_y + menu_h * 0.5 {
        PopoverEdge::Bottom
    } else {
        PopoverEdge::Top
    }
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

/// Resolves a [`TerminalKeyEvent`] into the `(KeyCode, Modifiers)` expected by
/// `TerminalEngine::vi_handle_key`, preserving shifted punctuation (`$`, `^`, `?`, `_`, etc.)
/// and associated single-character text emitted by `keystroke_to_terminal_key_event`.
#[must_use]
fn resolve_vi_key_event(ev: &TerminalKeyEvent) -> (KeyCode, TermModifiers) {
    if !ev
        .modifiers
        .intersects(TermModifiers::CTRL | TermModifiers::ALT | TermModifiers::SUPER)
        && let KeyCode::Char(base_ch) = ev.code
    {
        let single_text_char = ev.text.as_deref().and_then(|t| {
            let mut chars = t.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if !ch.is_control() => Some(ch),
                _ => None,
            }
        });
        let resolved_ch = if ev.modifiers.contains(TermModifiers::SHIFT) {
            ev.shifted_key.or(single_text_char).unwrap_or_else(|| {
                if base_ch.is_ascii_lowercase() {
                    base_ch.to_ascii_uppercase()
                } else {
                    base_ch
                }
            })
        } else {
            single_text_char.unwrap_or(base_ch)
        };
        return (
            KeyCode::Char(resolved_ch),
            ev.modifiers.difference(TermModifiers::SHIFT),
        );
    }
    (ev.code, ev.modifiers)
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
    cache: Rc<RefCell<TerminalCanvasCache<ShapedLine>>>,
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
    command_blocks_overlay_active: bool,
    last_blocks_fp: u64,
    last_cursor_sig: CursorSignature,
    last_minimap_sig: MinimapSignature,
    last_minimap_content_sync: Option<Instant>,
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
    explicit_protected_env: bool,
    vi_state: Option<ViModeState>,
    vi_search_status: Option<(bool, usize)>,
    hint_session: Option<HintSession>,
    pane_feedback_banner: Option<SharedString>,
    feedback_clear_task: Option<Task<()>>,

    // P2.5 Wallpaper & Visual Shader Effects (empty / zero-overhead by default)
    visual_effects: TerminalVisualEffects,
    cursor_trail: CursorTrailTracker,
    cursor_trail_task: Option<Task<()>>,
}

#[inline]
fn f32_to_usize_clamped(v: f32, max: usize) -> usize {
    if !v.is_finite() || v <= 0.0 {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and non-negative; upper bound is enforced by `.min(max)`"
    )]
    let idx = v as usize;
    idx.min(max)
}

#[inline]
fn f32_to_u16_min1(v: f32) -> u16 {
    if !v.is_finite() {
        return 1;
    }
    let clamped = v.round().clamp(1.0, f32::from(u16::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded pixel dimension is clamped into 1..=u16::MAX"
    )]
    {
        clamped as u16
    }
}

#[inline]
fn scroll_line_delta(target: usize, current: usize) -> i32 {
    if target >= current {
        i32::try_from(target - current).unwrap_or(i32::MAX)
    } else {
        let mag = i32::try_from(current - target).unwrap_or(i32::MAX);
        -mag
    }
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
            command_blocks_overlay_active: true,
            last_blocks_fp: 0,
            last_cursor_sig: initial_cursor_sig,
            last_minimap_sig: initial_minimap_sig,
            last_minimap_content_sync: None,
            last_blur_sync_gen: 0,
            last_overlay_scroll_pos: 0.0,
            last_synced_theme_gen: 0,
            last_synced_cell_px: None,
            hovered_link: None,
            last_hover_cell: None,
            last_hover_mod: false,
            pending_clipboard_loads: VecDeque::new(),
            pending_paste: None,
            explicit_protected_env: false,
            vi_state: None,
            vi_search_status: None,
            hint_session: None,
            pane_feedback_banner: None,
            feedback_clear_task: None,
            visual_effects: TerminalVisualEffects::default(),
            cursor_trail: CursorTrailTracker::default(),
            cursor_trail_task: None,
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
        self.pane_context_menu.target().is_some()
    }

    #[inline]
    pub fn has_visible_context_menu(&self) -> bool {
        self.pane_context_menu.is_visible()
    }

    /// Configures whether the parent workbench hosts and paints the pane context menu above
    /// per-pane overlays (command blocks, search, intellisense) and custom scrollbars (minimap).
    #[inline]
    pub fn set_host_renders_context_menu(&mut self, hosted: bool) {
        self.host_renders_context_menu = hosted;
    }

    /// Ticks and renders the right-click context menu for host-level mounting above pane
    /// overlays and custom scrollbars (minimap).
    pub fn render_hosted_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        self.pane_context_menu.rendered()?;
        let progress = self
            .pane_context_menu
            .tick_with_cx(window, cx, &self.motion)
            .clamp(0.0, 1.0);
        let menu = self.pane_context_menu.rendered().cloned()?;
        let phase = self.pane_context_menu.phase();
        Some(self.render_context_menu(&menu, phase, progress, window, cx))
    }

    fn open_context_menu(
        &mut self,
        local_pos: Point<Pixels>,
        link: Option<DetectedLink>,
        cx: &mut Context<Self>,
    ) {
        self.pane_context_menu_seq = self.pane_context_menu_seq.wrapping_add(1);
        let next = PaneContextMenuState {
            open_seq: self.pane_context_menu_seq,
            local_pos,
            link,
        };
        let now = cx.background_executor().now();
        self.pane_context_menu
            .set_target(Some(next), now, &self.motion);
        if (self.host_renders_context_menu
            || should_sync_context_menu_backdrop_blur(true, self.theme.components.acrylic_blur))
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
        cx.notify();
    }

    fn close_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pane_context_menu.target().is_none() {
            return false;
        }
        let now = cx.background_executor().now();
        self.pane_context_menu.set_target(None, now, &self.motion);
        if self.host_renders_context_menu
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
        }
        cx.notify();
        true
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
                gpui_kit::size(px(metrics.cell_width), px(metrics.line_height)),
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

    /// Configures whether OSC 133 command-block overlays are active in the workbench.
    /// When `false`, command-block fingerprint changes do not trigger root workbench repaints.
    pub fn set_command_blocks_overlay_active(&mut self, active: bool) {
        self.command_blocks_overlay_active = active;
        if !active {
            self.last_blocks_fp = 0;
        }
    }

    /// Registers an accessibility event callback paired with an O(1) atomic active-client hint
    /// so inactive sessions incur zero hashing, allocation, or callback overhead on output bursts.
    pub fn set_on_a11y_event(
        &mut self,
        active_hint: Arc<AtomicBool>,
        cb: Option<A11yEventCallback>,
    ) {
        self.a11y_active_hint = active_hint;
        self.on_a11y_event = cb;
        self.last_a11y_sync_fp = 0;
    }

    /// Builds [`TerminalA11yModeState`] reflecting this pane's live Vi Mode, Quick Select Hints,
    /// and hovered clickable hyperlink state for [`pawsh_ui::a11y::A11yController::sync_terminal`].
    #[must_use]
    pub fn a11y_mode_state(&self, session_label: Option<String>) -> TerminalA11yModeState {
        let active_hyperlink =
            self.hovered_link
                .as_ref()
                .map(|hovered| match &hovered.link.target {
                    LinkTarget::Osc8 { id, uri } => HyperlinkSpec {
                        id: id.clone(),
                        uri: Arc::clone(uri),
                    },
                    LinkTarget::Url(url) => HyperlinkSpec::new(url.as_str()),
                    LinkTarget::FilePath { .. } => {
                        HyperlinkSpec::new(hovered.display_target.as_str())
                    }
                });
        TerminalA11yModeState {
            vi_mode: self.is_vi_mode(),
            hints_mode: self.is_hints_mode(),
            hints_count: self.hint_session.as_ref().map_or(0, |s| s.hints().len()),
            active_hyperlink,
            session_label,
        }
    }

    /// Returns `true` when the multi-line paste confirmation modal's inline editor is active.
    #[inline]
    #[must_use]
    pub fn is_paste_editing(&self) -> bool {
        self.pending_paste.as_ref().is_some_and(|p| p.editing)
    }

    /// Returns `(line_count, char_count)` when a multi-line paste confirmation modal is open.
    #[inline]
    #[must_use]
    pub fn pending_paste_metrics(&self) -> Option<(usize, usize)> {
        self.pending_paste
            .as_ref()
            .map(|p| (p.line_count, p.text.chars().count()))
    }

    #[inline]
    fn emit_a11y_event(&self, event: PaneA11yEvent, cx: &mut Context<Self>) {
        if let Some(cb) = &self.on_a11y_event {
            cb(self.pane_id, event, cx);
        }
    }

    fn a11y_sync_fingerprint(&self) -> u64 {
        let mut hasher = FxHasher::default();
        self.snapshot.generation.hash(&mut hasher);
        self.snapshot.cursor.row.hash(&mut hasher);
        self.snapshot.cursor.col.hash(&mut hasher);
        self.snapshot.cursor.visible.hash(&mut hasher);
        self.snapshot.display_offset.hash(&mut hasher);
        if let Some(sel) = &self.snapshot.selection {
            let (start, end) = sel.ordered();
            true.hash(&mut hasher);
            start.line.hash(&mut hasher);
            start.col.hash(&mut hasher);
            end.line.hash(&mut hasher);
            end.col.hash(&mut hasher);
            sel.block.hash(&mut hasher);
        } else {
            false.hash(&mut hasher);
        }
        self.is_vi_mode().hash(&mut hasher);
        if let Some(vi) = &self.vi_state {
            vi.cursor.line.hash(&mut hasher);
            vi.cursor.col.hash(&mut hasher);
        }
        self.is_hints_mode().hash(&mut hasher);
        self.hint_session
            .as_ref()
            .map_or(0, |s| s.hints().len())
            .hash(&mut hasher);
        self.hovered_link
            .as_ref()
            .map(|h| h.display_target.as_str())
            .hash(&mut hasher);
        let b = self.bounds_cell.get();
        f32::from(b.origin.x).to_bits().hash(&mut hasher);
        f32::from(b.origin.y).to_bits().hash(&mut hasher);
        f32::from(b.size.width).to_bits().hash(&mut hasher);
        f32::from(b.size.height).to_bits().hash(&mut hasher);
        self.is_focused.hash(&mut hasher);
        hasher.finish().max(1)
    }

    #[inline]
    fn emit_a11y_snapshot_if_active(&mut self, cx: &mut Context<Self>) {
        if !self.is_focused || !self.is_visible || !self.a11y_active_hint.load(Ordering::Relaxed) {
            return;
        }
        let fp = self.a11y_sync_fingerprint();
        if fp != self.last_a11y_sync_fp {
            self.last_a11y_sync_fp = fp;
            self.emit_a11y_event(PaneA11yEvent::SnapshotOrStateChanged, cx);
        }
    }

    /// Evaluates whether pane-anchored overlays (OSC 133 command blocks, focused IntelliSense
    /// prompt cursor, minimap scrollbar, or open context-menu acrylic blur) changed meaningfully
    /// for this visible pane, avoiding redundant root workbench repaints.
    fn evaluate_overlay_sync_dirty(&mut self) -> bool {
        if self.on_overlay_sync.is_none() || !self.is_visible {
            return false;
        }

        let blocks_changed = if self.command_blocks_overlay_active {
            let blocks_fp = visible_blocks_fingerprint(&self.snapshot.visible_blocks);
            let changed = blocks_fp != self.last_blocks_fp;
            self.last_blocks_fp = blocks_fp;
            changed
        } else {
            false
        };

        let intellisense_active = self.is_focused
            && self
                .worker
                .as_ref()
                .is_some_and(|w| (w.active_hooks_bits() & HookFlags::ON_INTELLISENSE.bits()) != 0);
        let cursor_sig = if intellisense_active {
            let prompt = self
                .worker
                .as_ref()
                .and_then(SessionWorkerHandle::latest_prompt_snapshot);
            let os_cwd = self.cached_working_directory();
            compute_cursor_signature(
                &self.snapshot,
                prompt.as_ref(),
                os_cwd.as_deref(),
                self.pane_in_mode(),
            )
        } else {
            None
        };
        let cursor_changed = intellisense_active && cursor_sig != self.last_cursor_sig;
        self.last_cursor_sig = cursor_sig;

        let minimap_changed = if self.custom_scrollbar_active {
            let minimap_sig = snapshot_minimap_signature(&self.snapshot);
            if minimap_sig == self.last_minimap_sig {
                false
            } else if minimap_sig.0 != self.last_minimap_sig.0 {
                // Scroll position changed: update minimap viewport indicator immediately.
                self.last_minimap_sig = minimap_sig;
                self.last_minimap_content_sync = Some(Instant::now());
                true
            } else {
                // Content-only / history-growth churn during PTY output floods: coalesce to ~8 Hz.
                let now = Instant::now();
                let due = self.last_minimap_content_sync.is_none_or(|prev| {
                    now.saturating_duration_since(prev) >= MINIMAP_CONTENT_SYNC_MIN_INTERVAL
                });
                if due {
                    self.last_minimap_sig = minimap_sig;
                    self.last_minimap_content_sync = Some(now);
                    true
                } else {
                    false
                }
            }
        } else {
            false
        };

        let context_menu_blur_active = should_sync_context_menu_backdrop_blur(
            self.pane_context_menu.is_visible(),
            self.theme.components.acrylic_blur,
        ) && self.snapshot.generation != self.last_blur_sync_gen;
        if context_menu_blur_active {
            self.last_blur_sync_gen = self.snapshot.generation;
        }

        blocks_changed || cursor_changed || minimap_changed || context_menu_blur_active
    }

    /// Checks whether the latest `self.snapshot` changed pane-anchored overlays, notifying the
    /// workbench ONLY on real overlay deltas.
    fn sync_workbench_overlays_if_changed(&mut self, cx: &mut Context<Self>) {
        if self.evaluate_overlay_sync_dirty()
            && let Some(cb) = &self.on_overlay_sync
        {
            cb(cx);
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

    /// Triggers a lightweight repaint when search highlights for this session update.
    #[allow(
        clippy::unused_self,
        reason = "GPUI entity update method requires &mut self to invoke cx.notify()"
    )]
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
            self.record_cursor_trail_if_active(cx);
            self.reconcile_external_snapshot_scroll();
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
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
                            pane.record_cursor_trail_if_active(cx);
                            pane.reconcile_external_snapshot_scroll();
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
        let theme_changed = self.theme.theme_gen != theme.theme_gen;

        self.theme = theme;
        self.motion = motion;
        self.terminal_settings = terminal_settings;
        self.bold_as_bright = bold_as_bright;
        self.reduce_motion = next_reduce_motion;
        if font_changed {
            self.font_dirty = true;
        }
        if theme_changed {
            self.recompute_watermark();
        }

        if !self.motion.allows_smooth_scrolling() || self.reduce_motion {
            let max_history = self.snapshot.history_size;
            let snapped = f32_to_usize_clamped(self.scroll_axis.target.round(), max_history);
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

        if blink_changed {
            self.cursor_phase_start = Instant::now();
            self.sync_blink_timer(cx);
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
            }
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
        if self.last_synced_theme_gen != self.theme.theme_gen {
            worker.set_theme_palette(&self.theme.palette);
            self.last_synced_theme_gen = self.theme.theme_gen;
        }
        let metrics = self.current_metrics();
        let cw = f32_to_u16_min1(metrics.cell_width);
        let ch = f32_to_u16_min1(metrics.line_height);
        if self.last_synced_cell_px != Some((cw, ch)) {
            worker.set_cell_pixel_size(cw, ch);
            self.last_synced_cell_px = Some((cw, ch));
        }
    }

    /// Shows a lightweight auto-dismissing in-pane status banner (e.g. copy/yank/link status).
    fn show_feedback_banner(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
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

    /// Handles a typed [`TerminalProtocolEvent`] delivered for this pane's session.
    ///
    /// Returns `true` if handled directly by this pane (e.g. `ClipboardLoad`).
    pub fn handle_protocol_event(
        &mut self,
        event: &TerminalProtocolEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if let TerminalProtocolEvent::ClipboardLoad(req) = event {
            self.handle_clipboard_load_request(req.clone(), cx);
            true
        } else {
            false
        }
    }

    /// Enforces `TerminalSettings.clipboard_read_policy` for an incoming OSC 52 clipboard read query.
    pub fn handle_clipboard_load_request(
        &mut self,
        request: ClipboardLoadRequest,
        cx: &mut Context<Self>,
    ) {
        match self.terminal_settings.clipboard_read_policy {
            ClipboardReadPolicy::Disabled => {
                tracing::debug!(
                    session_id = %self.session_id,
                    request_id = request.id,
                    target = ?request.target,
                    "dropped OSC 52 clipboard read request (clipboard_read_policy = disabled)"
                );
            }
            ClipboardReadPolicy::Allow => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if let Some(worker) = &self.worker {
                    worker.respond_clipboard_load(&request, &text);
                }
            }
            ClipboardReadPolicy::Prompt => {
                if self.pending_clipboard_loads.len() >= MAX_PENDING_CLIPBOARD_LOADS {
                    self.pending_clipboard_loads.pop_front();
                }
                self.pending_clipboard_loads.push_back(request);
                cx.notify();
            }
        }
    }

    /// Returns `true` when an OSC 52 clipboard-read confirmation prompt is awaiting user approval.
    #[inline]
    #[must_use]
    pub fn has_pending_clipboard_load(&self) -> bool {
        !self.pending_clipboard_loads.is_empty()
    }

    /// Approves the oldest queued OSC 52 clipboard-read prompt once and sends clipboard text to PTY.
    pub fn approve_pending_clipboard_load(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.pending_clipboard_loads.pop_front() else {
            return false;
        };
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        if let Some(worker) = &self.worker {
            worker.respond_clipboard_load(&request, &text);
        }
        cx.notify();
        true
    }

    /// Denies and discards the oldest queued OSC 52 clipboard-read prompt.
    pub fn deny_pending_clipboard_load(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.pending_clipboard_loads.pop_front() else {
            return false;
        };
        tracing::debug!(
            session_id = %self.session_id,
            request_id = request.id,
            "user denied OSC 52 clipboard read request"
        );
        cx.notify();
        true
    }

    /// Returns `true` when a multi-line paste confirmation modal is currently displayed.
    #[inline]
    #[must_use]
    pub fn has_pending_paste(&self) -> bool {
        self.pending_paste.is_some()
    }

    /// Confirms and forwards the pending multi-line paste verbatim to the PTY.
    pub fn confirm_pending_paste(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.pending_paste.take() else {
            return false;
        };
        if !prompt.text.is_empty() {
            self.send_input_raw(&TerminalInputEvent::Paste(prompt.text), cx);
        }
        self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Confirms and forwards the pending multi-line paste joined cleanly onto a single line.
    pub fn confirm_pending_paste_single_line(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.pending_paste.take() else {
            return false;
        };
        let single = prompt.single_line_text();
        if !single.is_empty() {
            self.send_input_raw(&TerminalInputEvent::Paste(single), cx);
        }
        self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Cancels and discards the pending multi-line paste modal without writing to the PTY.
    pub fn cancel_pending_paste(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending_paste.take().is_some() {
            self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns `true` when Vi / Copy Mode is active in this pane.
    #[inline]
    #[must_use]
    pub fn is_vi_mode(&self) -> bool {
        self.vi_state.as_ref().is_some_and(|s| s.active)
            || self
                .worker
                .as_ref()
                .is_some_and(SessionWorkerHandle::is_vi_mode)
    }

    /// Enters Vi / Copy Mode on this pane.
    pub fn enter_vi_mode(&mut self, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            return;
        };
        self.hint_session = None;
        let _ = self.close_context_menu(cx);
        worker.enter_vi_mode();
        self.snapshot = worker.latest_snapshot();
        self.vi_state = Some(worker.vi_state());
        self.vi_search_status = None;
        self.snap_scroll_to_snapshot();
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
    }

    /// Exits Vi / Copy Mode on this pane.
    pub fn exit_vi_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = self.worker.clone() {
            worker.exit_vi_mode();
            self.snapshot = worker.latest_snapshot();
        }
        self.vi_state = None;
        self.vi_search_status = None;
        self.snap_scroll_to_snapshot();
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
    }

    /// Toggles Vi / Copy Mode and returns the resulting active state.
    pub fn toggle_vi_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_vi_mode() {
            self.exit_vi_mode(cx);
            false
        } else {
            self.enter_vi_mode(cx);
            self.is_vi_mode()
        }
    }

    /// Returns `true` when Quick Select / Hints overlay mode is active in this pane.
    #[inline]
    #[must_use]
    pub fn is_hints_mode(&self) -> bool {
        self.hint_session.is_some()
    }

    /// Scans the visible viewport for URLs/IPs/paths/SHAs/UUIDs and activates Quick Select / Hints mode.
    pub fn enter_hints_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_vi_mode() {
            self.exit_vi_mode(cx);
        }
        let _ = self.close_context_menu(cx);
        let hints =
            scan_viewport_hints(&self.snapshot, &HintScanConfig::default()).unwrap_or_default();
        if hints.is_empty() {
            let msg = global_i18n()
                .snapshot()
                .msg_shared(WorkbenchKey::PaneHintsNoneInViewport);
            self.show_feedback_banner(msg, cx);
            return false;
        }
        self.hint_session = Some(HintSession::new(hints));
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Exits Quick Select / Hints overlay mode.
    pub fn exit_hints_mode(&mut self, cx: &mut Context<Self>) {
        if self.hint_session.take().is_some() {
            self.last_a11y_sync_fp = 0;
            self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    /// Toggles Quick Select / Hints overlay mode and returns whether it is now active.
    pub fn toggle_hints_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.hint_session.is_some() {
            self.exit_hints_mode(cx);
            false
        } else {
            self.enter_hints_mode(cx)
        }
    }

    fn activate_hint_match(
        &mut self,
        hint: &HintMatch,
        open_if_link: bool,
        cx: &mut Context<Self>,
    ) {
        self.hint_session = None;
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        let i18n = global_i18n().snapshot();
        if open_if_link && let Some(target) = hint_match_to_openable_target(hint) {
            let cwd = self.active_cwd();
            match open_link_target(&target, cwd.as_deref()) {
                Ok(()) => {
                    let msg = i18n.fmt_shared(WorkbenchKey::pane_hints_opened(hint.text.as_str()));
                    self.show_feedback_banner(msg, cx);
                    return;
                }
                Err(err) => {
                    tracing::warn!(error = %err, text = %hint.text, "failed to open hint link");
                }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(hint.text.clone()));
        let msg = i18n.fmt_shared(WorkbenchKey::pane_hints_copied(hint.text.as_str()));
        self.show_feedback_banner(msg, cx);
    }

    fn active_cwd(&self) -> Option<String> {
        self.snapshot
            .cwd
            .as_deref()
            .map(str::to_string)
            .or_else(|| self.worker.as_ref().and_then(SessionWorkerHandle::cwd))
    }

    fn dispatch_vi_key(&mut self, code: KeyCode, mods: TermModifiers, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            return;
        };
        let outcome = worker.vi_handle_key(code, mods);
        self.snapshot = worker.latest_snapshot();
        self.snap_scroll_to_snapshot();
        match outcome {
            ViKeyOutcome::Yanked(text) => {
                self.vi_state = None;
                self.vi_search_status = None;
                self.last_a11y_sync_fp = 0;
                self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
                if text.is_empty() {
                    cx.notify();
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    let msg = global_i18n()
                        .snapshot()
                        .msg_shared(WorkbenchKey::PaneViYankedBanner);
                    self.show_feedback_banner(msg, cx);
                }
            }
            ViKeyOutcome::Exited => {
                self.vi_state = None;
                self.vi_search_status = None;
                self.last_a11y_sync_fp = 0;
                self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
                cx.notify();
            }
            ViKeyOutcome::SearchPromptOpened(_) => {
                self.vi_state = Some(worker.vi_state());
                self.vi_search_status = None;
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
            ViKeyOutcome::SearchExecuted { found, match_count } => {
                self.vi_state = Some(worker.vi_state());
                self.vi_search_status = Some((found, match_count));
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
            ViKeyOutcome::Handled | ViKeyOutcome::Ignored => {
                let state = worker.vi_state();
                self.vi_state = state.active.then_some(state);
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
        }
    }

    fn dispatch_hints_input(&mut self, event: &TerminalInputEvent, cx: &mut Context<Self>) {
        match event {
            TerminalInputEvent::Text(text) => {
                for ch in text.chars() {
                    if ch == '\x1b' {
                        self.exit_hints_mode(cx);
                        return;
                    }
                    let shift_held = ch.is_ascii_uppercase();
                    let outcome = self.hint_session.as_mut().map(|s| s.push_char(ch));
                    match outcome {
                        Some(HintInputOutcome::Matched(hint)) => {
                            self.activate_hint_match(&hint, shift_held, cx);
                            return;
                        }
                        Some(HintInputOutcome::Narrowed(_) | HintInputOutcome::NoMatch) => {
                            cx.notify();
                        }
                        None => return,
                    }
                }
            }
            TerminalInputEvent::Key { code, modifiers } => {
                self.dispatch_hints_key(*code, *modifiers, cx);
            }
            TerminalInputEvent::KeyEvent(ev) if ev.kind != KeyEventKind::Release => {
                self.dispatch_hints_key(ev.code, ev.modifiers, cx);
            }
            _ => {}
        }
    }

    fn dispatch_hints_key(&mut self, code: KeyCode, mods: TermModifiers, cx: &mut Context<Self>) {
        match code {
            KeyCode::Escape => self.exit_hints_mode(cx),
            KeyCode::Backspace => {
                if let Some(session) = &mut self.hint_session {
                    session.pop_char();
                    cx.notify();
                }
            }
            KeyCode::Char(ch) if !mods.intersects(TermModifiers::CTRL | TermModifiers::ALT) => {
                let shift_held = mods.contains(TermModifiers::SHIFT) || ch.is_ascii_uppercase();
                let outcome = self.hint_session.as_mut().map(|s| s.push_char(ch));
                match outcome {
                    Some(HintInputOutcome::Matched(hint)) => {
                        self.activate_hint_match(&hint, shift_held, cx);
                    }
                    Some(HintInputOutcome::Narrowed(_) | HintInputOutcome::NoMatch) => {
                        cx.notify();
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    fn dispatch_paste_modal_input(&mut self, event: &TerminalInputEvent, cx: &mut Context<Self>) {
        let editing = self.pending_paste.as_ref().is_some_and(|p| p.editing);
        match event {
            TerminalInputEvent::Text(text) => {
                if editing && let Some(prompt) = &mut self.pending_paste {
                    prompt.push_str(text);
                    cx.notify();
                }
            }
            TerminalInputEvent::Key { code, modifiers } => {
                self.dispatch_paste_modal_key(*code, *modifiers, None, None, cx);
            }
            TerminalInputEvent::KeyEvent(ev) if ev.kind != KeyEventKind::Release => {
                self.dispatch_paste_modal_key(
                    ev.code,
                    ev.modifiers,
                    ev.shifted_key,
                    ev.text.as_deref(),
                    cx,
                );
            }
            _ => {}
        }
    }

    fn dispatch_paste_modal_key(
        &mut self,
        code: KeyCode,
        mods: TermModifiers,
        shifted_key: Option<char>,
        text: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let editing = self.pending_paste.as_ref().is_some_and(|p| p.editing);
        match code {
            KeyCode::Escape => {
                self.cancel_pending_paste(cx);
            }
            KeyCode::Enter if !editing || mods.contains(TermModifiers::CTRL) => {
                self.confirm_pending_paste(cx);
            }
            KeyCode::Enter if editing => {
                if let Some(prompt) = &mut self.pending_paste {
                    prompt.push_str("\n");
                    cx.notify();
                }
            }
            KeyCode::Backspace if editing => {
                if let Some(prompt) = &mut self.pending_paste
                    && prompt.pop_char()
                {
                    cx.notify();
                }
            }
            KeyCode::Char(ch)
                if editing
                    && !mods.intersects(
                        TermModifiers::CTRL | TermModifiers::ALT | TermModifiers::SUPER,
                    ) =>
            {
                if let Some(text) = text
                    && !text.is_empty()
                    && !text.chars().any(char::is_control)
                {
                    if let Some(prompt) = &mut self.pending_paste {
                        prompt.push_str(text);
                        cx.notify();
                    }
                } else {
                    let resolved = if mods.contains(TermModifiers::SHIFT) {
                        shifted_key.unwrap_or_else(|| {
                            if ch.is_ascii_lowercase() {
                                ch.to_ascii_uppercase()
                            } else {
                                ch
                            }
                        })
                    } else {
                        ch
                    };
                    if !resolved.is_control()
                        && let Some(prompt) = &mut self.pending_paste
                    {
                        let mut buf = [0u8; 4];
                        prompt.push_str(resolved.encode_utf8(&mut buf));
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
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
        if let Some(input_ev) = key_down_to_terminal_input(event) {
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
        if let Some(input_ev) = key_up_to_terminal_input(event) {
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

    /// Dismisses the active inline pane overlay (context menu -> paste confirmation ->
    /// OSC 52 clipboard read banner -> Quick Select Hints -> Vi / Copy Mode `Escape`).
    pub fn dismiss_context_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.close_context_menu(cx) {
            return true;
        }
        if self.cancel_pending_paste(cx) {
            return true;
        }
        if self.deny_pending_clipboard_load(cx) {
            return true;
        }
        if self.hint_session.take().is_some() {
            self.last_a11y_sync_fp = 0;
            self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
            cx.notify();
            return true;
        }
        if self.is_vi_mode() {
            self.dispatch_vi_key(KeyCode::Escape, TermModifiers::empty(), cx);
            return true;
        }
        false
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
    fn sync_engine_to_scroll_floor_inner(&mut self) -> bool {
        let Some(worker) = self.worker.clone() else {
            return false;
        };
        let max_history = self.snapshot.history_size;
        let base = f32_to_usize_clamped(self.scroll_axis.current.floor(), max_history);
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

        self.evaluate_overlay_sync_dirty()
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
        if self.worker.is_none() {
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
        let target_offset =
            f32_to_usize_clamped(((1.0 - frac) * max_offset as f32).round(), max_offset);
        let current_offset = self.snapshot.display_offset;
        let delta = scroll_line_delta(target_offset, current_offset);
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

    /// Returns `true` when the cursor blink timer should actively run for this pane.
    #[inline]
    fn should_run_blink_timer(&self, reduce_motion: bool) -> bool {
        self.is_focused
            && self.is_visible
            && self.window_active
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
        self.pending_click_cursor_move = None;
        let _ = self.close_context_menu(cx);
        (self.action_sink)(HostAction::FocusPane(self.pane_id), window, cx);
        (self.action_sink)(HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        // Cmd+Click (macOS) / Ctrl+Click (Windows/Linux) opens OSC 8 links, bare URLs, or file paths.
        if is_link_activation_modifier(event.modifiers)
            && !self.is_in_scrollbar_zone(event.position)
            && let Some(link) = link_at_cell(&self.snapshot, col as usize, row as usize)
        {
            let cwd = self.active_cwd();
            if let Err(err) = open_link_target(&link.target, cwd.as_deref()) {
                tracing::warn!(error = %err, target = %format_link_target(&link.target), "rejected or failed hyperlink open");
                let err_str = err.to_string();
                let msg = global_i18n()
                    .snapshot()
                    .fmt_shared(WorkbenchKey::pane_link_open_failed(err_str.as_str()));
                self.show_feedback_banner(msg, cx);
            }
            return;
        }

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
        if !self.is_vi_mode()
            && self.hint_session.is_none()
            && self.pending_paste.is_none()
            && click_to_move_cursor_eligible(
                self.terminal_settings.click_to_move_cursor,
                event.click_count,
                event.modifiers,
            )
        {
            self.pending_click_cursor_move = Some(PendingClickCursorMove {
                col,
                row,
                alt: event.modifiers.alt,
                moved: false,
            });
        }
        self.snapshot = worker.latest_snapshot();
        cx.notify();
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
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
            let _ = self.close_context_menu(cx);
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
                let link = link_at_cell(&self.snapshot, col as usize, row as usize);
                self.open_context_menu(local, link, cx);
            }
            RightClickAction::QuickCopyPaste => {
                let _ = self.close_context_menu(cx);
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
                let _ = self.close_context_menu(cx);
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
        self.pending_click_cursor_move = None;
        let _ = self.close_context_menu(cx);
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
            let mut dirty = false;
            let hovered = self.is_in_scrollbar_zone(event.position);
            if hovered != self.scrollbar_hovered {
                self.scrollbar_hovered = hovered;
                self.sync_scrollbar_targets(cx);
                dirty = true;
            }

            // Track hovered clickable hyperlink cell span (cached per cell + modifier to stay O(0) on intra-cell moves).
            let mod_active = is_link_activation_modifier(event.modifiers);
            if hovered {
                if self.hovered_link.take().is_some() {
                    self.last_hover_cell = None;
                    self.emit_a11y_snapshot_if_active(cx);
                    dirty = true;
                }
            } else {
                let cell = self.local_cell_for_window_pos(event.position);
                if self.last_hover_cell != Some(cell) || self.last_hover_mod != mod_active {
                    self.last_hover_cell = Some(cell);
                    self.last_hover_mod = mod_active;
                    let next_hover = link_at_cell(&self.snapshot, cell.0 as usize, cell.1 as usize)
                        .map(|link| {
                            let display_target = format_link_target(&link.target);
                            HoveredLink {
                                link,
                                display_target,
                                modifier_active: mod_active,
                            }
                        });
                    if self.hovered_link != next_hover {
                        self.hovered_link = next_hover;
                        self.emit_a11y_snapshot_if_active(cx);
                        dirty = true;
                    }
                }
            }

            if dirty {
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
        if let Some(pending) = &mut self.pending_click_cursor_move {
            pending.moved = true;
        }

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

    fn try_move_cursor_to_click(
        &mut self,
        col: u16,
        row: u16,
        explicit_alt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_vi_mode()
            || self.hint_session.is_some()
            || self.pending_paste.is_some()
            || self.has_selection()
        {
            return false;
        }
        let Some(worker) = self.worker.clone() else {
            return false;
        };
        let Some(bytes) =
            worker.encode_click_cursor_move(usize::from(col), usize::from(row), explicit_alt)
        else {
            return false;
        };
        worker.with_engine(pawsh_term::TerminalEngine::clear_selection);
        self.snapshot = worker.latest_snapshot();
        self.send_input_raw(&TerminalInputEvent::RawBytes(bytes), cx);
        cx.notify();
        true
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let pending_click = self.pending_click_cursor_move.take();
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
        if let Some(click) = pending_click
            && !click.moved
            && self.local_cell_for_window_pos(event.position) == (click.col, click.row)
        {
            let _ = self.try_move_cursor_to_click(click.col, click.row, click.alt, cx);
        }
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
        menu: &PaneContextMenuState,
        phase: PresencePhase,
        progress: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let i18n = global_i18n().snapshot();
        let bounds = self.bounds_cell.get();
        let pane_w = f32::from(bounds.size.width).max(220.0);
        let pane_h = f32::from(bounds.size.height).max(200.0);
        let scale = (f32::from(window.rem_size()) / 16.0).clamp(0.75, 2.0);
        let has_link = menu.link.is_some();
        let menu_w = (264.0 * scale).min((pane_w - 12.0).max(180.0));
        let base_h = if self.search_available {
            232.0f32
        } else {
            204.0f32
        };
        let menu_h = (if has_link { base_h + 54.0f32 } else { base_h }) * scale;

        let x = f32::from(menu.local_pos.x).clamp(6.0, (pane_w - menu_w - 6.0).max(6.0));
        let y = f32::from(menu.local_pos.y).clamp(6.0, (pane_h - menu_h - 6.0).max(6.0));
        let interactive = !phase.is_exiting();

        let has_sel = self.has_selection();
        let (copy_hint, paste_hint, find_hint, vi_hint, hints_hint) = if cfg!(target_os = "macos") {
            ("⌘C", "⌘V", "⌘F", "⌘⇧Space", "⌘⇧O")
        } else {
            (
                "Ctrl+Shift+C",
                "Ctrl+Shift+V",
                "Ctrl+Shift+F",
                "Ctrl+Shift+Space",
                "Ctrl+Shift+O",
            )
        };

        let copy_row = context_menu_item(
            ("pane-ctx-copy", self.pane_id.as_u64()),
            IconName::Copy,
            i18n.msg_shared(WorkbenchKey::ContextMenuCopy),
            Some(copy_hint),
            has_sel,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                if let Some(text) = this.copy_selection_and_clear(cx) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                cx.notify();
            }),
        );

        let paste_row = context_menu_item(
            ("pane-ctx-paste", self.pane_id.as_u64()),
            IconName::ClipboardPaste,
            i18n.msg_shared(WorkbenchKey::ContextMenuPaste),
            Some(paste_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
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
            IconName::CheckSquare,
            i18n.msg_shared(WorkbenchKey::ContextMenuSelectAll),
            None,
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.select_all(cx);
            }),
        );

        let find_row = self.search_available.then(|| {
            context_menu_item(
                ("pane-ctx-find", self.pane_id.as_u64()),
                IconName::Search,
                i18n.msg_shared(WorkbenchKey::ContextMenuFind),
                Some(find_hint),
                true,
                interactive,
                theme,
                cx.listener(|this, _, window, cx| {
                    let _ = this.close_context_menu(cx);
                    (this.action_sink)(
                        HostAction::InvokeCommand(CommandId::new("search.open")),
                        window,
                        cx,
                    );
                    cx.notify();
                }),
            )
        });

        let vi_row = context_menu_item(
            ("pane-ctx-vi", self.pane_id.as_u64()),
            IconName::Keyboard,
            i18n.msg_shared(WorkbenchKey::PaneViMenuLabel),
            Some(vi_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.toggle_vi_mode(cx);
            }),
        );

        let hints_row = context_menu_item(
            ("pane-ctx-hints", self.pane_id.as_u64()),
            IconName::MousePointerClick,
            i18n.msg_shared(WorkbenchKey::PaneHintsMenuLabel),
            Some(hints_hint),
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.toggle_hints_mode(cx);
            }),
        );

        let clear_row = context_menu_item(
            ("pane-ctx-clear", self.pane_id.as_u64()),
            IconName::Trash,
            i18n.msg_shared(WorkbenchKey::ContextMenuClearScrollback),
            None,
            true,
            interactive,
            theme,
            cx.listener(|this, _, _, cx| {
                let _ = this.close_context_menu(cx);
                this.clear_scrollback(cx);
            }),
        );

        let ct = &theme.components;
        let mut surface = div()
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
            .when(interactive, |d| {
                d.cursor_default()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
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
            });

        if let Some(link) = menu.link.clone() {
            let link_open = link.clone();
            let link_copy = format_link_target(&link.target);
            let open_row = context_menu_item(
                ("pane-ctx-open-link", self.pane_id.as_u64()),
                IconName::ExternalLink,
                i18n.msg_shared(WorkbenchKey::PaneLinkOpen),
                None,
                true,
                interactive,
                theme,
                cx.listener(move |this, _, _, cx| {
                    let _ = this.close_context_menu(cx);
                    let cwd = this.active_cwd();
                    if let Err(err) = open_link_target(&link_open.target, cwd.as_deref()) {
                        let err_str = err.to_string();
                        let msg = global_i18n()
                            .snapshot()
                            .fmt_shared(WorkbenchKey::pane_link_open_failed(err_str.as_str()));
                        this.show_feedback_banner(msg, cx);
                    }
                    cx.notify();
                }),
            );
            let copy_link_row = context_menu_item(
                ("pane-ctx-copy-link", self.pane_id.as_u64()),
                IconName::Link,
                i18n.msg_shared(WorkbenchKey::PaneLinkCopy),
                None,
                true,
                interactive,
                theme,
                cx.listener(move |this, _, _, cx| {
                    let _ = this.close_context_menu(cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(link_copy.clone()));
                    cx.notify();
                }),
            );
            surface = surface
                .child(open_row)
                .child(copy_link_row)
                .child(div().w_full().h(px(1.0)).my(px(3.0)).bg(ct.border_divider));
        }

        surface = surface
            .child(copy_row)
            .child(paste_row)
            .child(select_all_row)
            .child(div().w_full().h(px(1.0)).my(px(3.0)).bg(ct.border_divider))
            .when_some(find_row, ParentElement::child)
            .child(vi_row)
            .child(hints_row)
            .child(clear_row);

        let p = progress.clamp(0.0, 1.0);
        let travel = if self.motion.should_animate_overlay() && self.motion.page_slide_motion {
            MotionTokens::DEFAULT.slide_sm
        } else {
            0.0
        };
        let edge = context_menu_anchor_edge(f32::from(menu.local_pos.y), y, menu_h);
        let (dx, dy) = edge.enter_offset(travel);
        let inv = 1.0 - p;
        let animated_surface = PrepaintMotionElement::new(
            surface.opacity(p),
            point(px(dx * inv), px(dy * inv)),
            false,
        );

        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .child(animated_surface)
            .into_any_element()
    }

    fn render_hovered_link_tooltip(&self, hovered: &HoveredLink) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let hint = i18n.msg_shared(if hovered.modifier_active {
            WorkbenchKey::PaneLinkHintClickOpen
        } else {
            WorkbenchKey::PaneLinkHintModClickOpen
        });
        let bounds = self.bounds_cell.get();
        let pane_h = f32::from(bounds.size.height);
        let metrics = self.current_metrics();
        let padding = theme.surface_style.terminal_padding;
        let link_y = padding + hovered.link.row as f32 * metrics.line_height;
        // Anchor at bottom-left unless the hovered link sits near the bottom edge.
        let place_top = pane_h > 80.0 && link_y > pane_h - 56.0;

        let pill = div()
            .max_w(ui_rem(460.0))
            .overflow_hidden()
            .px(ui_rem(8.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(6.0))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(if hovered.modifier_active {
                theme.accent
            } else {
                ct.border_overlay
            })
            .shadow(ct.popover_shadow(&self.motion))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(hovered.display_target.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if hovered.modifier_active {
                        theme.accent
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .child(hint),
            );

        let mut wrapper = div().absolute().left(px(10.0)).right(px(10.0)).flex();
        if place_top {
            wrapper = wrapper.top(px(8.0));
        } else {
            wrapper = wrapper.bottom(px(8.0));
        }
        wrapper.child(pill).into_any_element()
    }

    fn render_osc52_prompt_banner(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let queued = self.pending_clipboard_loads.len();

        let weak_allow = cx.weak_entity();
        let allow_btn = Button::new(
            ("osc52-allow", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PaneOsc52AllowOnce),
            ct,
        )
        .variant(ButtonVariant::Primary)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_allow.update(cx, |this, cx| {
                let _ = this.approve_pending_clipboard_load(cx);
            });
        });

        let weak_deny = cx.weak_entity();
        let deny_btn = Button::new(
            ("osc52-deny", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PaneOsc52Deny),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_deny.update(cx, |this, cx| {
                let _ = this.deny_pending_clipboard_load(cx);
            });
        });

        let mut title_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(render_icon(IconName::ShieldAlert, 13.0, ct.warning))
            .child(
                div()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(i18n.msg_shared(WorkbenchKey::PaneOsc52Title)),
            );
        if queued > 1 {
            title_row = title_row.child(Badge::new(format!("+{queued}"), ct).tone(Tone::Warning));
        }

        div()
            .absolute()
            .top(px(10.0))
            .left(px(12.0))
            .right(px(12.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .id(("osc52-prompt-banner", self.pane_id.as_u64()))
                    .w_full()
                    .max_w(ui_rem(520.0))
                    .px(ui_rem(12.0))
                    .py(ui_rem(9.0))
                    .rounded(ui_rem(ct.radius_md))
                    .bg(ct.popover_bg)
                    .border_1()
                    .border_color(ct.warning)
                    .shadow(ct.popover_shadow(&self.motion))
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(12.0))
                    .child(div().flex_1().min_w(px(0.0)).child(title_row))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(deny_btn)
                            .child(allow_btn),
                    ),
            )
            .into_any_element()
    }

    fn render_paste_guard_modal(
        &self,
        prompt: &PendingPastePrompt,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let line_badge =
            i18n.fmt_shared(WorkbenchKey::pane_paste_guard_line_count(prompt.line_count));
        let accent_tone = if prompt.protected_env {
            Tone::Danger
        } else {
            Tone::Warning
        };
        let header_color = if prompt.protected_env {
            ct.danger
        } else {
            ct.warning
        };

        let mut header_badges = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(Badge::new(line_badge, ct).tone(accent_tone));
        if prompt.protected_env {
            header_badges = header_badges.child(
                Badge::new(
                    i18n.msg_shared(WorkbenchKey::PanePasteGuardProtectedBadge),
                    ct,
                )
                .tone(Tone::Danger),
            );
        }

        let weak_edit = cx.weak_entity();
        let edit_btn = Button::new(
            ("paste-guard-edit", self.pane_id.as_u64()),
            i18n.msg_shared(if prompt.editing {
                WorkbenchKey::PanePasteGuardEditOn
            } else {
                WorkbenchKey::PanePasteGuardEditOff
            }),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_edit.update(cx, |this, cx| {
                if let Some(p) = &mut this.pending_paste {
                    p.editing = !p.editing;
                    cx.notify();
                }
            });
        });

        let weak_cancel = cx.weak_entity();
        let cancel_btn = Button::new(
            ("paste-guard-cancel", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PanePasteGuardCancel),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_cancel.update(cx, |this, cx| {
                let _ = this.cancel_pending_paste(cx);
            });
        });

        let weak_single = cx.weak_entity();
        let single_btn = Button::new(
            ("paste-guard-single", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PanePasteGuardPasteSingle),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_single.update(cx, |this, cx| {
                let _ = this.confirm_pending_paste_single_line(cx);
            });
        });

        let weak_paste = cx.weak_entity();
        let paste_btn = Button::new(
            ("paste-guard-confirm", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PanePasteGuardPaste),
            ct,
        )
        .variant(if prompt.protected_env {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Primary
        })
        .size(ControlSize::Sm)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_paste.update(cx, |this, cx| {
                let _ = this.confirm_pending_paste(cx);
            });
        });

        let preview_display = if prompt.editing {
            format!("{}▏", prompt.text)
        } else {
            prompt.text.clone()
        };

        let preview_box = div()
            .id(("paste-guard-preview", self.pane_id.as_u64()))
            .w_full()
            .min_w(ui_rem(0.0))
            .max_h(ui_rem(180.0))
            .overflow_y_scroll()
            .overflow_x_scroll()
            .p(px(9.0))
            .rounded(px(6.0))
            .bg(rgb_to_hsla(theme.palette.colors.term_bg, 0.96))
            .border_1()
            .border_color(if prompt.editing {
                theme.accent
            } else {
                theme.subtle_border
            })
            .text_size(ui_rem(11.5))
            .text_color(theme.text)
            .child(preview_display)
            .smooth_scroll();

        let single_preview = div()
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(WorkbenchKey::PanePasteGuardSingleLineLabel)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(prompt.single_line_preview.clone()),
            );

        let card = div()
            .id(("paste-guard-modal", self.pane_id.as_u64()))
            .w_full()
            .max_w(ui_rem(540.0))
            .max_h_full()
            .overflow_y_scroll()
            .p(ui_rem(14.0))
            .rounded(ui_rem(10.0))
            .bg(theme.modal_bg)
            .border_1()
            .border_color(if prompt.protected_env {
                ct.danger
            } else {
                theme.overlay_border
            })
            .shadow(ct.modal_shadow(&self.motion))
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui_rem(7.0))
                            .child(render_icon(IconName::ShieldAlert, 15.0, header_color))
                            .child(
                                div()
                                    .text_size(ui_rem(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(i18n.msg_shared(WorkbenchKey::PanePasteGuardTitle)),
                            )
                            .child(header_badges),
                    )
                    .child(edit_btn),
            )
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(if prompt.protected_env {
                        WorkbenchKey::PanePasteGuardSubtitleProtected
                    } else {
                        WorkbenchKey::PanePasteGuardSubtitleNormal
                    })),
            )
            .child(preview_box)
            .child(single_preview)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(ui_rem(6.0))
                    .child(cancel_btn)
                    .child(single_btn)
                    .child(paste_btn),
            );

        div()
            .id(("paste-guard-scrim", self.pane_id.as_u64()))
            .absolute()
            .inset_0()
            .px(px(16.0))
            .py(px(16.0))
            .bg(theme.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = this.cancel_pending_paste(cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
            .into_any_element()
    }

    fn render_vi_status_overlay(&self, state: &ViModeState) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let pill_label = vi_mode_pill_label(state.selection_mode);
        let pill_tone = match state.selection_mode {
            ViSelectionMode::None => Tone::Accent,
            ViSelectionMode::Char | ViSelectionMode::Line | ViSelectionMode::Block => Tone::Warning,
        };

        let mut bar = div()
            .w_full()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(theme.accent)
            .shadow(ct.popover_shadow(&self.motion))
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0));

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w(px(0.0))
            .flex_1()
            .child(Badge::new(pill_label, ct).tone(pill_tone));

        if state.search_input_active {
            let prefix = match state.search_direction {
                ViSearchDirection::Forward => "/",
                ViSearchDirection::Backward => "?",
            };
            left = left.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.accent)
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(format!("{prefix}{}▏", state.search_query)),
            );
        } else {
            if let Some(count) = state.count_prefix {
                left = left.child(Badge::new(format!("{count}"), ct).tone(Tone::Neutral));
            }
            if let Some((found, match_count)) = self.vi_search_status
                && !state.search_query.is_empty()
            {
                let status_str = if found {
                    i18n.fmt_shared(WorkbenchKey::pane_vi_search_matches(
                        state.search_query.as_str(),
                        match_count,
                    ))
                } else {
                    i18n.fmt_shared(WorkbenchKey::pane_vi_search_not_found(
                        state.search_query.as_str(),
                    ))
                };
                left = left.child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(if found { theme.accent } else { ct.danger })
                        .whitespace_nowrap()
                        .truncate()
                        .child(status_str),
                );
            } else {
                left = left.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.msg_shared(WorkbenchKey::PaneViHelp)),
                );
            }
        }

        let coords = format!("Ln {}, Col {}", state.cursor.line + 1, state.cursor.col + 1);
        bar = bar.child(left).child(
            div()
                .flex_shrink_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(coords),
        );

        div()
            .absolute()
            .left(px(8.0))
            .right(px(8.0))
            .bottom(px(8.0))
            .child(bar)
            .into_any_element()
    }

    fn render_hints_overlay(
        &self,
        session: &HintSession,
        scroll_offset_y: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let title = i18n.msg_shared(WorkbenchKey::PaneHintsBadge);
        let help = i18n.msg_shared(WorkbenchKey::PaneHintsHelp);
        let metrics = self.current_metrics();
        let padding = theme.surface_style.terminal_padding;
        let typed = session.typed();
        let matching = session.matching_hints();
        let match_count = matching.len();

        let badge_bg = rgb_to_hsla(theme.palette.ansi.yellow, 0.96);
        let badge_fg = rgb_to_hsla(RgbColor::new(16, 18, 24), 1.0);
        let typed_fg = rgb_to_hsla(theme.palette.ansi.red, 1.0);
        let span_hl = rgb_to_hsla(theme.palette.colors.accent, 0.18);

        let mut layer = div().absolute().inset_0();

        for (idx, hint) in matching.into_iter().enumerate() {
            let hx = padding + hint.start_col as f32 * metrics.cell_width;
            let hy = padding + scroll_offset_y + hint.row as f32 * metrics.line_height;
            let span_w = ((hint.end_col.saturating_sub(hint.start_col)).max(1) as f32
                * metrics.cell_width)
                .max(metrics.cell_width);

            // Subtle highlight behind matched token
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(hx))
                    .top(px(hy))
                    .w(px(span_w))
                    .h(px(metrics.line_height))
                    .rounded(px(2.0))
                    .bg(span_hl),
            );

            // High-contrast 1–2 letter hint badge positioned at token start
            let remaining = hint.label.strip_prefix(typed).unwrap_or(&hint.label);
            let hint_owned = hint.clone();
            let badge = div()
                .id((
                    "pane-hint-badge",
                    (self.pane_id.as_u64() << 16) | idx as u64,
                ))
                .absolute()
                .left(px(hx))
                .top(px((hy - 1.0).max(0.0)))
                .px(px(4.0))
                .h(px(metrics.line_height.max(15.0)))
                .rounded(px(3.0))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_fg.alpha(0.35))
                .flex()
                .items_center()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.activate_hint_match(&hint_owned, ev.modifiers.shift, cx);
                    }),
                )
                .when(!typed.is_empty(), |d| {
                    d.child(div().text_color(typed_fg).child(typed.to_ascii_uppercase()))
                })
                .child(
                    div()
                        .text_color(badge_fg)
                        .child(remaining.to_ascii_uppercase()),
                );

            layer = layer.child(badge);
        }

        // Bottom hints mode status pill
        let prefix_display = if typed.is_empty() {
            format!("{match_count}")
        } else {
            format!("\"{}\" ({match_count})", typed.to_ascii_uppercase())
        };
        layer = layer.child(
            div()
                .absolute()
                .left(px(8.0))
                .right(px(8.0))
                .bottom(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(ct.popover_bg)
                .border_1()
                .border_color(theme.accent)
                .shadow(ct.popover_shadow(&self.motion))
                .occlude()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .flex_1()
                        .child(Badge::new(title, ct).tone(Tone::Warning))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(help),
                        ),
                )
                .child(Badge::new(prefix_display, ct).tone(Tone::Neutral)),
        );

        layer.into_any_element()
    }

    fn render_feedback_banner(&self, message: SharedString) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        div()
            .absolute()
            .top(ui_rem(10.0))
            .left(ui_rem(12.0))
            .right(ui_rem(12.0))
            .flex()
            .justify_end()
            .child(
                div()
                    .max_w(ui_rem(360.0))
                    .px(ui_rem(10.0))
                    .py(ui_rem(5.0))
                    .rounded(ui_rem(6.0))
                    .bg(ct.popover_bg)
                    .border_1()
                    .border_color(theme.accent)
                    .shadow(ct.popover_shadow(&self.motion))
                    .occlude()
                    .cursor_default()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(message),
            )
            .into_any_element()
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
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
    pub(crate) fn terminal_settings_for_test(&self) -> &TerminalSettings {
        &self.terminal_settings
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
        if self.should_run_blink_timer(reduce_motion) != self.blink_task.is_some() {
            self.sync_blink_timer(cx);
        }
        self.emit_a11y_snapshot_if_active(cx);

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
        .focused(self.is_focused)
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

        let mut root = div()
            .id(ElementId::from(("terminal-pane", self.pane_id.as_u64())))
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

#[allow(
    clippy::too_many_arguments,
    reason = "context menu item builder pairs identity, visuals, enabled/interactive flags, and click handler"
)]
fn context_menu_item(
    id: (&'static str, u64),
    icon: IconName,
    label: impl Into<SharedString>,
    shortcut: Option<&'static str>,
    enabled: bool,
    interactive: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> impl IntoElement {
    let label: SharedString = label.into();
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

    with_hover_motion_cx(id, enabled && interactive, move |hover_t| {
        let mut row = div()
            .id("ctx-item-body")
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(render_icon(icon, 13.0, icon_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            );

        if let Some(hint) = shortcut {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(10.5))
                    .text_color(text_muted)
                    .child(hint),
            );
        }

        if enabled && interactive {
            row = row.cursor_pointer().on_click(on_click);
        } else if !enabled {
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

    #[test]
    fn resolve_vi_key_event_preserves_shifted_punctuation_and_ctrl_chords() {
        // `$` normalized by keystroke_to_terminal_key_event -> Char('4') + SHIFT + shifted_key('$')
        let dollar = TerminalKeyEvent::press(KeyCode::Char('4'), TermModifiers::SHIFT)
            .with_shifted_key('$')
            .with_text("$");
        assert_eq!(
            resolve_vi_key_event(&dollar),
            (KeyCode::Char('$'), TermModifiers::empty())
        );

        // `?` with shifted_key only (no text) -> Char('?') with SHIFT cleared
        let question =
            TerminalKeyEvent::press(KeyCode::Char('/'), TermModifiers::SHIFT).with_shifted_key('?');
        assert_eq!(
            resolve_vi_key_event(&question),
            (KeyCode::Char('?'), TermModifiers::empty())
        );

        // `^` with text only (no shifted_key) -> Char('^') with SHIFT cleared
        let caret =
            TerminalKeyEvent::press(KeyCode::Char('6'), TermModifiers::SHIFT).with_text("^");
        assert_eq!(
            resolve_vi_key_event(&caret),
            (KeyCode::Char('^'), TermModifiers::empty())
        );

        // Uppercase letter without shifted_key or text still uppercases
        let shift_g = TerminalKeyEvent::press(KeyCode::Char('g'), TermModifiers::SHIFT);
        assert_eq!(
            resolve_vi_key_event(&shift_g),
            (KeyCode::Char('G'), TermModifiers::empty())
        );

        // Unshifted digit stays digit even if alternate shifted_key metadata is present
        let digit_4 = TerminalKeyEvent::press(KeyCode::Char('4'), TermModifiers::empty())
            .with_shifted_key('$');
        assert_eq!(
            resolve_vi_key_event(&digit_4),
            (KeyCode::Char('4'), TermModifiers::empty())
        );

        // Ctrl chords pass through untouched
        let ctrl_v = TerminalKeyEvent::press(KeyCode::Char('v'), TermModifiers::CTRL);
        assert_eq!(
            resolve_vi_key_event(&ctrl_v),
            (KeyCode::Char('v'), TermModifiers::CTRL)
        );

        // Non-char keys pass through untouched
        let shift_enter = TerminalKeyEvent::press(KeyCode::Enter, TermModifiers::SHIFT);
        assert_eq!(
            resolve_vi_key_event(&shift_enter),
            (KeyCode::Enter, TermModifiers::SHIFT)
        );
    }

    #[gpui_kit::test]
    fn pane_handles_key_event_paste_modal_editing_and_vi_shifted_punctuation(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{Keystroke, size};
        use parking_lot::Mutex;
        use pawsh_core::{
            LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
            TransportStreams,
        };
        use pawsh_term::worker::WorkerConfig;
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::atomic::AtomicU64;
        use tokio::sync::mpsc;

        struct CaptureTransport {
            session_id: SessionId,
            target: SessionTarget,
            out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
            ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
            writes: Arc<Mutex<Vec<Vec<u8>>>>,
        }

        impl SessionTransport for CaptureTransport {
            fn session_id(&self) -> SessionId {
                self.session_id
            }
            fn target(&self) -> &SessionTarget {
                &self.target
            }
            fn start<'life0, 'async_trait>(
                &'life0 mut self,
                _initial_size: TerminalSize,
            ) -> Pin<
                Box<
                    dyn Future<Output = Result<TransportStreams, TransportError>>
                        + Send
                        + 'async_trait,
                >,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                let out_rx = self.out_rx.lock().take();
                let ctrl_rx = self.ctrl_rx.lock().take();
                Box::pin(async move {
                    Ok(TransportStreams {
                        output_rx: out_rx.ok_or(TransportError::Closed)?,
                        control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                    })
                })
            }
            fn write<'life0, 'life1, 'async_trait>(
                &'life0 self,
                data: &'life1 [u8],
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                self.writes.lock().push(data.to_vec());
                Box::pin(async { Ok(()) })
            }
            fn resize<'life0, 'async_trait>(
                &'life0 self,
                _size: TerminalSize,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn close<'life0, 'async_trait>(
                &'life0 self,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
        }

        fn key_down(key: &str, key_char: Option<&str>, ctrl: bool, shift: bool) -> KeyDownEvent {
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: gpui_kit::Modifiers {
                        control: ctrl,
                        alt: false,
                        shift,
                        platform: false,
                        function: false,
                    },
                    key: key.to_string(),
                    key_char: key_char.map(str::to_string),
                },
                is_held: false,
                prefer_character_input: false,
            }
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");

        let sid = SessionId::new();
        let pid = PaneId::new();
        let (out_tx, out_rx) = mpsc::channel(16);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let transport = Box::new(CaptureTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            writes: Arc::clone(&writes),
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let dirty_notify = Arc::new(Notify::new());
        let dn_clone = Arc::clone(&dirty_notify);
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 12),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(move || dn_clone.notify_one()),
            event_tx,
        );

        worker.with_engine(|eng| {
            eng.process_bytes(b"  alpha world_123 tail\r\nsecond line\r\n");
        });

        let sink: HostActionSink = Rc::new(|_, _, _| {});
        let theme = Arc::new(ResolvedTheme::core_default());
        let settings = TerminalSettings::default();
        let worker_for_pane = worker.clone();
        let notify_for_pane = Arc::clone(&dirty_notify);
        let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
            let mut pane = TerminalPaneView::new(
                pid,
                sid,
                TerminalSize::new(80, 12),
                Arc::clone(&theme),
                settings.clone(),
                true,
                MotionPolicy::instant(),
                true,
                true,
                sink,
                None,
                cx,
            );
            pane.bind_worker(worker_for_pane, notify_for_pane, cx);
            pane
        });
        cx.run_until_parked();

        // 1. Regression test: paste modal inline editing handles KeyEvent & Key printable chars.
        pane_window
            .update(cx, |pane, _win, cx| {
                pane.paste_text("echo one\necho two".to_string(), cx);
                assert!(pane.has_pending_paste());
                pane.pending_paste.as_mut().expect("pending paste").editing = true;

                assert!(pane.send_key_down(&key_down("space", Some(" "), false, false), cx));
                assert!(pane.send_key_down(&key_down("$", Some("$"), false, true), cx));
                assert!(pane.send_key_down(&key_down("a", Some("a"), false, false), cx));
                // KeyEvent with shifted_key only (no text)
                pane.send_input(
                    &TerminalInputEvent::KeyEvent(
                        TerminalKeyEvent::press(KeyCode::Char('/'), TermModifiers::SHIFT)
                            .with_shifted_key('?'),
                    ),
                    cx,
                );
                // Plain Key events (shifted and unshifted)
                pane.send_input(
                    &TerminalInputEvent::Key {
                        code: KeyCode::Char('x'),
                        modifiers: TermModifiers::SHIFT,
                    },
                    cx,
                );
                pane.send_input(
                    &TerminalInputEvent::Key {
                        code: KeyCode::Char('y'),
                        modifiers: TermModifiers::empty(),
                    },
                    cx,
                );
                // Ctrl chord & Release events must NOT append characters
                pane.send_input(
                    &TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                        KeyCode::Char('c'),
                        TermModifiers::CTRL,
                    )),
                    cx,
                );
                pane.send_input(
                    &TerminalInputEvent::KeyEvent(
                        TerminalKeyEvent::press(KeyCode::Char('z'), TermModifiers::empty())
                            .with_kind(KeyEventKind::Release)
                            .with_text("z"),
                    ),
                    cx,
                );
                assert_eq!(
                    pane.pending_paste.as_ref().map(|p| p.text.as_str()),
                    Some("echo one\necho two $a?Xy")
                );

                // Backspace pops last char, Enter appends newline, Ctrl+Enter confirms edited paste
                assert!(pane.send_key_down(&key_down("backspace", None, false, false), cx));
                assert!(pane.send_key_down(&key_down("enter", None, false, false), cx));
                assert_eq!(
                    pane.pending_paste.as_ref().map(|p| p.text.as_str()),
                    Some("echo one\necho two $a?X\n")
                );
                assert!(pane.send_key_down(&key_down("enter", None, true, false), cx));
                assert!(!pane.has_pending_paste());
            })
            .unwrap();

        // 2. Regression test: Vi mode KeyEvent preserves shifted `$`, `^`, `?`, and search chars.
        pane_window
            .update(cx, |pane, _win, cx| {
                assert!(pane.toggle_vi_mode(cx));
                assert!(pane.is_vi_mode());

                // Jump to top line and column 0
                assert!(pane.send_key_down(&key_down("g", Some("g"), false, false), cx));
                assert!(pane.send_key_down(&key_down("0", Some("0"), false, false), cx));
                assert_eq!(pane.vi_state.as_ref().map(|s| s.cursor.col), Some(0));

                // Shifted `$` via send_key_down must jump to line end (NOT count prefix `4`)
                assert!(pane.send_key_down(&key_down("$", Some("$"), false, true), cx));
                let after_dollar = pane.vi_state.as_ref().expect("vi state after $");
                assert_eq!(after_dollar.count_prefix, None);
                assert!(
                    after_dollar.cursor.col >= 20,
                    "expected `$` to jump to line end, got col {}",
                    after_dollar.cursor.col
                );

                // Also verify base-key + shifted key_char form (`4` + Shift + `$`)
                assert!(pane.send_key_down(&key_down("0", Some("0"), false, false), cx));
                assert!(pane.send_key_down(&key_down("4", Some("$"), false, true), cx));
                let after_shift4 = pane.vi_state.as_ref().expect("vi state after Shift+4");
                assert_eq!(after_shift4.count_prefix, None);
                assert!(
                    after_shift4.cursor.col >= 20,
                    "expected Shift+4 (`$`) to jump to line end, got col {}",
                    after_shift4.cursor.col
                );

                // Shifted `^` via send_key_down must jump to first non-blank col 2 (NOT count `6`)
                assert!(pane.send_key_down(&key_down("^", Some("^"), false, true), cx));
                let after_caret = pane.vi_state.as_ref().expect("vi state after ^");
                assert_eq!(after_caret.count_prefix, None);
                assert_eq!(after_caret.cursor.col, 2);

                // Move down a line and press shifted `?` to open Backward search (NOT Forward `/`)
                assert!(pane.send_key_down(&key_down("j", Some("j"), false, false), cx));
                assert!(pane.send_key_down(&key_down("?", Some("?"), false, true), cx));
                let after_q = pane.vi_state.as_ref().expect("vi state after ?");
                assert!(after_q.search_input_active);
                assert_eq!(after_q.search_direction, ViSearchDirection::Backward);

                // Type query containing shifted `_` via send_key_down and execute search
                for (k, ch, shift) in [
                    ("d", "d", false),
                    ("_", "_", true),
                    ("1", "1", false),
                    ("2", "2", false),
                ] {
                    assert!(pane.send_key_down(&key_down(k, Some(ch), false, shift), cx));
                }
                assert_eq!(
                    pane.vi_state.as_ref().map(|s| s.search_query.as_str()),
                    Some("d_12")
                );
                assert!(pane.send_key_down(&key_down("enter", None, false, false), cx));
                assert_eq!(pane.vi_search_status, Some((true, 1)));
                assert_eq!(pane.vi_state.as_ref().map(|s| s.cursor.col), Some(12));

                // Exit Vi mode cleanly
                assert!(pane.send_key_down(&key_down("q", Some("q"), false, false), cx));
                assert!(!pane.is_vi_mode());
            })
            .unwrap();

        std::thread::sleep(Duration::from_millis(60));
        let all_written: Vec<u8> = writes.lock().iter().flatten().copied().collect();
        let written_str = String::from_utf8_lossy(&all_written);
        assert!(
            written_str.contains("echo one\recho two $a?X\r"),
            "expected edited paste payload in transport writes, got: {written_str:?}"
        );

        drop(out_tx);
        worker.close();
    }

    #[gpui_kit::test]
    fn pane_handles_osc52_policies_paste_guard_vi_mode_and_hints_end_to_end(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::size;
        use parking_lot::Mutex;
        use pawsh_core::{
            ClipboardTarget, LocalShellConfig, SessionControlEvent, SessionTarget,
            SessionTransport, TransportError, TransportStreams,
        };
        use pawsh_term::worker::WorkerConfig;
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::atomic::AtomicU64;
        use tokio::sync::mpsc;

        struct CaptureTransport {
            session_id: SessionId,
            target: SessionTarget,
            out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
            ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
            writes: Arc<Mutex<Vec<Vec<u8>>>>,
        }

        impl SessionTransport for CaptureTransport {
            fn session_id(&self) -> SessionId {
                self.session_id
            }
            fn target(&self) -> &SessionTarget {
                &self.target
            }
            fn start<'life0, 'async_trait>(
                &'life0 mut self,
                _initial_size: TerminalSize,
            ) -> Pin<
                Box<
                    dyn Future<Output = Result<TransportStreams, TransportError>>
                        + Send
                        + 'async_trait,
                >,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                let out_rx = self.out_rx.lock().take();
                let ctrl_rx = self.ctrl_rx.lock().take();
                Box::pin(async move {
                    Ok(TransportStreams {
                        output_rx: out_rx.ok_or(TransportError::Closed)?,
                        control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                    })
                })
            }
            fn write<'life0, 'life1, 'async_trait>(
                &'life0 self,
                data: &'life1 [u8],
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                self.writes.lock().push(data.to_vec());
                Box::pin(async { Ok(()) })
            }
            fn resize<'life0, 'async_trait>(
                &'life0 self,
                _size: TerminalSize,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn close<'life0, 'async_trait>(
                &'life0 self,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");

        let sid = SessionId::new();
        let pid = PaneId::new();
        let (out_tx, out_rx) = mpsc::channel(16);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let transport = Box::new(CaptureTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            writes: Arc::clone(&writes),
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let dirty_notify = Arc::new(Notify::new());
        let dn_clone = Arc::clone(&dirty_notify);
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 12),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(move || dn_clone.notify_one()),
            event_tx,
        );

        // Seed viewport content with a URL & text for Vi/Hints testing.
        worker.with_engine(|eng| {
            eng.process_bytes(b"hello world https://pawsh.dev/docs\r\nsecond line\r\n");
        });

        let sink: HostActionSink = Rc::new(|_, _, _| {});
        let theme = Arc::new(ResolvedTheme::core_default());
        let settings = TerminalSettings {
            clipboard_read_policy: ClipboardReadPolicy::Prompt,
            ..TerminalSettings::default()
        };

        let worker_for_pane = worker.clone();
        let notify_for_pane = Arc::clone(&dirty_notify);
        let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
            let mut pane = TerminalPaneView::new(
                pid,
                sid,
                TerminalSize::new(80, 12),
                Arc::clone(&theme),
                settings.clone(),
                true,
                MotionPolicy::instant(),
                true,
                true,
                sink,
                None,
                cx,
            );
            pane.bind_worker(worker_for_pane, notify_for_pane, cx);
            pane
        });
        cx.run_until_parked();

        // 1. Multi-line paste safety guard intercepts paste and supports single-line confirmation.
        pane_window
            .update(cx, |pane, _win, cx| {
                pane.paste_text("echo one\necho two\n".to_string(), cx);
                assert!(pane.has_pending_paste());
                assert!(pane.confirm_pending_paste_single_line(cx));
                assert!(!pane.has_pending_paste());
            })
            .unwrap();

        // 2. OSC 52 ClipboardLoad under Prompt policy queues banner and replies only on approval.
        cx.write_to_clipboard(ClipboardItem::new_string("secret-clip".to_string()));
        let req = ClipboardLoadRequest::new(
            7,
            ClipboardTarget::Clipboard,
            Arc::new(|txt| format!("\x1b]52;c;{txt}\x07")),
        );
        pane_window
            .update(cx, |pane, _win, cx| {
                assert!(
                    pane.handle_protocol_event(
                        &TerminalProtocolEvent::ClipboardLoad(req.clone()),
                        cx,
                    )
                );
                assert!(pane.has_pending_clipboard_load());
                assert!(pane.approve_pending_clipboard_load(cx));
                assert!(!pane.has_pending_clipboard_load());
            })
            .unwrap();

        // 3. Vi / Copy Mode toggle, selection, yank to clipboard & exit.
        pane_window
            .update(cx, |pane, _win, cx| {
                assert!(pane.toggle_vi_mode(cx));
                assert!(pane.is_vi_mode());
                pane.send_input(&TerminalInputEvent::Text("gg".to_string()), cx);
                pane.send_input(&TerminalInputEvent::Text("v".to_string()), cx);
                pane.send_input(&TerminalInputEvent::Text("llll".to_string()), cx);
                pane.send_input(&TerminalInputEvent::Text("y".to_string()), cx);
                assert!(!pane.is_vi_mode());
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("hello")
        );

        // 4. Quick Select / Hints Mode scans viewport URL, typing hint label copies & exits.
        pane_window
            .update(cx, |pane, _win, cx| {
                assert!(pane.toggle_hints_mode(cx));
                assert!(pane.is_hints_mode());
                let first_label = pane
                    .hint_session
                    .as_ref()
                    .and_then(|s| s.hints().first())
                    .map(|h| h.label.clone())
                    .expect("expected URL hint");
                pane.send_input(&TerminalInputEvent::Text(first_label), cx);
                assert!(!pane.is_hints_mode());
            })
            .unwrap();
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("https://pawsh.dev/docs")
        );

        // Drain background worker writes cleanly before closing.
        std::thread::sleep(Duration::from_millis(60));
        let all_written: Vec<u8> = writes.lock().iter().flatten().copied().collect();
        let written_str = String::from_utf8_lossy(&all_written);
        assert!(
            written_str.contains("echo one echo two"),
            "expected single-line paste write, got: {written_str:?}"
        );
        assert!(
            written_str.contains("\x1b]52;c;secret-clip\x07"),
            "expected OSC 52 reply write, got: {written_str:?}"
        );

        drop(out_tx);
        worker.close();
    }

    #[gpui_kit::test]
    fn set_window_active_scrollback_and_font_cache_gate_blink_and_bundle_rebuilds(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::size;
        use std::sync::atomic::AtomicUsize;

        let sid = SessionId::new();
        let pid1 = PaneId::new();
        let pid2 = PaneId::new();
        let sink: HostActionSink = Rc::new(|_, _, _| {});
        let theme = ResolvedTheme::core_default();
        let settings = TerminalSettings {
            cursor_blink: true,
            cursor_blink_style: CursorBlinkStyle::StepBlink,
            ..TerminalSettings::default()
        };
        let motion = MotionPolicy::balanced();
        let overlay_sync_hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&overlay_sync_hits);

        let pane1_win = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
            let mut pane = TerminalPaneView::new(
                pid1,
                sid,
                TerminalSize::new(80, 24),
                Arc::clone(&theme),
                settings.clone(),
                true,
                motion,
                true,
                true,
                sink,
                None,
                cx,
            );
            pane.set_on_overlay_sync(Some(Rc::new(move |_| {
                hits_clone.fetch_add(1, Ordering::Relaxed);
            })));
            pane
        });
        cx.run_until_parked();

        // Active, focused, visible pane at live bottom with visible cursor runs blink timer.
        let bundle1 = pane1_win
            .update(cx, |pane, win, cx| {
                assert!(pane.is_window_active());
                assert!(pane.blink_task.is_some());

                // Backgrounding window cancels blink timer immediately (0 Hz idle wakeups).
                pane.set_window_active(false, cx);
                assert!(!pane.is_window_active());
                assert!(pane.blink_task.is_none());

                // Reactivating window restores blink timer.
                pane.set_window_active(true, cx);
                assert!(pane.blink_task.is_some());

                // Scrolling into scrollback cancels blink timer.
                let mut scrolled = (*pane.snapshot).clone();
                scrolled.display_offset = 5;
                pane.snapshot = Arc::new(scrolled);
                pane.sync_blink_timer(cx);
                assert!(pane.blink_task.is_none());

                // Returning to live bottom restores blink timer; hiding cursor cancels it.
                let mut hidden_cursor = (*pane.snapshot).clone();
                hidden_cursor.display_offset = 0;
                hidden_cursor.cursor.visible = false;
                pane.snapshot = Arc::new(hidden_cursor);
                pane.sync_blink_timer(cx);
                assert!(pane.blink_task.is_none());

                // Font bundle resolves once and `font_dirty` skips re-resolution on subsequent calls.
                let b1 = pane.ensure_font_bundle(win);
                assert!(!pane.font_dirty);
                let b2 = pane.ensure_font_bundle(win);
                assert!(Arc::ptr_eq(&b1, &b2));

                // Disabling command-block overlays suppresses block-only overlay syncs.
                pane.set_command_blocks_overlay_active(false);
                pane.sync_workbench_overlays_if_changed(cx);
                assert_eq!(overlay_sync_hits.load(Ordering::Relaxed), 0);

                b1
            })
            .unwrap();

        // A second pane with identical font settings hits the process-wide `ResolvedFontBundle` cache.
        let sink2: HostActionSink = Rc::new(|_, _, _| {});
        let theme2 = ResolvedTheme::core_default();
        let settings2 = TerminalSettings {
            cursor_blink: true,
            cursor_blink_style: CursorBlinkStyle::StepBlink,
            ..TerminalSettings::default()
        };
        let pane2_win = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
            TerminalPaneView::new(
                pid2,
                SessionId::new(),
                TerminalSize::new(80, 24),
                theme2,
                settings2,
                true,
                MotionPolicy::instant(),
                true,
                true,
                sink2,
                None,
                cx,
            )
        });
        cx.run_until_parked();

        let bundle2 = pane2_win
            .update(cx, |pane, win, _cx| pane.ensure_font_bundle(win))
            .unwrap();
        assert!(Arc::ptr_eq(&bundle1, &bundle2));
    }

    #[test]
    fn context_menu_anchor_edge_flips_upward_when_clamped_near_bottom() {
        // Click near top/middle: menu unfolds downward from cursor.
        assert_eq!(
            context_menu_anchor_edge(80.0, 80.0, 232.0),
            PopoverEdge::Top
        );
        // Click near bottom edge so menu is clamped upward: unfolds upward from cursor.
        assert_eq!(
            context_menu_anchor_edge(380.0, 162.0, 232.0),
            PopoverEdge::Bottom
        );
    }

    #[gpui_kit::test]
    fn context_menu_animates_enter_exit_reposition_and_snaps_when_motion_off(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::size;

        let make_pane = |motion: MotionPolicy, cx: &mut Context<TerminalPaneView>| {
            let sink: HostActionSink = Rc::new(|_, _, _| {});
            TerminalPaneView::new(
                PaneId::new(),
                SessionId::new(),
                TerminalSize::new(80, 24),
                ResolvedTheme::core_default(),
                TerminalSettings::default(),
                true,
                motion,
                true,
                true,
                sink,
                None,
                cx,
            )
        };

        // 1. Balanced preset: spring-driven enter and click-through exit.
        let win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
            make_pane(MotionPolicy::balanced(), cx)
        });
        cx.run_until_parked();

        win.update(cx, |pane, _, cx| {
            assert!(!pane.has_context_menu());
            assert!(!pane.has_visible_context_menu());
            pane.open_context_menu(point(px(120.0), px(90.0)), None, cx);
            assert!(pane.has_context_menu());
            assert!(pane.has_visible_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
        })
        .unwrap();
        cx.run_until_parked();

        // Advance mid-flight enter and verify smooth intermediate progress.
        cx.executor().advance_clock(Duration::from_millis(32));
        let enter_ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(enter_ran > 0, "expected context menu enter animation frame");
        cx.run_until_parked();

        let mid_enter = win
            .update(cx, |pane, _, _| pane.pane_context_menu.progress())
            .unwrap();
        assert!(
            mid_enter > 0.05 && mid_enter < 0.99,
            "expected mid-flight enter progress, got {mid_enter}"
        );

        // Settle open.
        for _ in 0..40 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let ran = win
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            if ran == 0 {
                break;
            }
        }
        win.update(cx, |pane, _, _| {
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
            assert_eq!(pane.pane_context_menu.progress(), 1.0);
        })
        .unwrap();

        // Right-clicking at a new position restarts the entrance cleanly.
        win.update(cx, |pane, _, cx| {
            pane.open_context_menu(point(px(260.0), px(150.0)), None, cx);
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
            assert_eq!(pane.pane_context_menu.progress(), 0.0);
        })
        .unwrap();
        cx.run_until_parked();
        for _ in 0..40 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let ran = win
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            if ran == 0 {
                break;
            }
        }

        // Dismiss transitions to click-through Exiting while staying mounted until settled.
        win.update(cx, |pane, _, cx| {
            assert!(pane.dismiss_context_menu(cx));
            assert!(!pane.has_context_menu());
            assert!(pane.has_visible_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Exiting);
            // Second dismiss returns false because target is already cleared.
            assert!(!pane.dismiss_context_menu(cx));
        })
        .unwrap();
        cx.run_until_parked();

        cx.executor().advance_clock(Duration::from_millis(32));
        let exit_ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert!(exit_ran > 0, "expected context menu exit animation frame");
        cx.run_until_parked();

        let mid_exit = win
            .update(cx, |pane, _, _| pane.pane_context_menu.progress())
            .unwrap();
        assert!(
            mid_exit > 0.01 && mid_exit < 0.99,
            "expected mid-flight exit progress, got {mid_exit}"
        );

        for _ in 0..40 {
            cx.executor().advance_clock(Duration::from_millis(16));
            let ran = win
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            if ran == 0 {
                break;
            }
        }
        win.update(cx, |pane, _, _| {
            assert!(!pane.has_visible_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Hidden);
            assert!(pane.pane_context_menu.rendered().is_none());
        })
        .unwrap();

        // 2. Low-End preset: opacity-only transition using 30fps timer cap (zero vsync RAFs).
        let low_win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
            make_pane(MotionPolicy::low_end(), cx)
        });
        cx.run_until_parked();
        // Drain initial TerminalCanvas IME cursor-coordinate sync callback from first paint.
        let _ = low_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();

        low_win
            .update(cx, |pane, _, cx| {
                pane.open_context_menu(point(px(120.0), px(90.0)), None, cx);
                assert!(pane.has_context_menu());
                assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
            })
            .unwrap();
        cx.run_until_parked();
        let low_vsync_raf = low_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            low_vsync_raf, 0,
            "Low-End max_fps cap should schedule timer wakeups instead of vsync RAF"
        );
        cx.executor().advance_clock(Duration::from_millis(45));
        cx.run_until_parked();
        let low_mid = low_win
            .update(cx, |pane, _, _| pane.pane_context_menu.progress())
            .unwrap();
        assert!(
            low_mid > 0.1 && low_mid < 1.0,
            "expected mid-flight Low-End fade progress, got {low_mid}"
        );
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        low_win
            .update(cx, |pane, _, _| {
                assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
                assert_eq!(pane.pane_context_menu.progress(), 1.0);
            })
            .unwrap();

        // 3. Instant / Off policy snaps immediately with zero animation frames.
        let off_win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
            make_pane(MotionPolicy::instant(), cx)
        });
        cx.run_until_parked();
        // Drain initial TerminalCanvas IME cursor-coordinate sync callback from first paint.
        let _ = off_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();

        off_win
            .update(cx, |pane, _, cx| {
                pane.open_context_menu(point(px(100.0), px(80.0)), None, cx);
                assert!(pane.has_context_menu());
                assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
                assert_eq!(pane.pane_context_menu.progress(), 1.0);
            })
            .unwrap();
        cx.run_until_parked();
        let off_enter_raf = off_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(off_enter_raf, 0);

        off_win
            .update(cx, |pane, _, cx| {
                assert!(pane.dismiss_context_menu(cx));
                assert!(!pane.has_context_menu());
                assert!(!pane.has_visible_context_menu());
                assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Hidden);
            })
            .unwrap();
        cx.run_until_parked();
        let off_exit_raf = off_win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(off_exit_raf, 0);
    }

    #[gpui_kit::test]
    fn hosted_context_menu_notifies_overlay_sync_and_ticks_in_host_layer(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Entity, size};
        use std::sync::atomic::AtomicUsize;

        struct HostWrapperView {
            pane: Entity<TerminalPaneView>,
            rendered_menu_count: Rc<Cell<usize>>,
        }

        impl Render for HostWrapperView {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let ctx_menu = if self.pane.read(cx).has_visible_context_menu() {
                    self.pane
                        .update(cx, |pane, cx| pane.render_hosted_context_menu(window, cx))
                } else {
                    None
                };
                if ctx_menu.is_some() {
                    self.rendered_menu_count
                        .set(self.rendered_menu_count.get() + 1);
                }
                let mut wrapper = div()
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .child(self.pane.clone())
                    .child(div().absolute().top_0().bottom_0().right_0().w(px(64.0)));
                if let Some(menu) = ctx_menu {
                    wrapper = wrapper.child(menu);
                }
                wrapper
            }
        }

        let sync_hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&sync_hits);
        let rendered_menu_count = Rc::new(Cell::new(0usize));
        let rendered_clone = Rc::clone(&rendered_menu_count);

        let win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
            let host_weak = cx.weak_entity();
            let pane = cx.new(|cx| {
                let sink: HostActionSink = Rc::new(|_, _, _| {});
                let mut pane = TerminalPaneView::new(
                    PaneId::new(),
                    SessionId::new(),
                    TerminalSize::new(80, 24),
                    ResolvedTheme::core_default(),
                    TerminalSettings::default(),
                    true,
                    MotionPolicy::low_end(),
                    true,
                    true,
                    sink,
                    None,
                    cx,
                );
                pane.set_host_renders_context_menu(true);
                pane.set_on_overlay_sync(Some(Rc::new(move |cx| {
                    hits_clone.fetch_add(1, Ordering::Relaxed);
                    let host_weak = host_weak.clone();
                    cx.defer(move |cx| {
                        let _ = host_weak.update(cx, |_, cx| cx.notify());
                    });
                })));
                pane
            });
            HostWrapperView {
                pane,
                rendered_menu_count: rendered_clone,
            }
        });
        cx.run_until_parked();
        assert_eq!(rendered_menu_count.get(), 0);

        // Opening notifies host overlay sync even when acrylic blur is disabled and mounts above minimap.
        win.update(cx, |host, _, cx| {
            host.pane.update(cx, |pane, cx| {
                pane.open_context_menu(point(px(760.0), px(120.0)), None, cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert!(sync_hits.load(Ordering::Relaxed) >= 1);
        assert!(rendered_menu_count.get() >= 1);

        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        win.update(cx, |host, _, cx| {
            assert_eq!(
                host.pane.read(cx).pane_context_menu.phase(),
                PresencePhase::Entered
            );
        })
        .unwrap();

        let hits_before_close = sync_hits.load(Ordering::Relaxed);
        win.update(cx, |host, _, cx| {
            assert!(host.pane.update(cx, TerminalPaneView::dismiss_context_menu));
        })
        .unwrap();
        cx.run_until_parked();
        assert!(sync_hits.load(Ordering::Relaxed) > hits_before_close);
        win.update(cx, |host, _, cx| {
            assert!(!host.pane.read(cx).has_context_menu());
            assert!(host.pane.read(cx).has_visible_context_menu());
        })
        .unwrap();

        // Once the exit completes, the hosted menu unmounts cleanly.
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        win.update(cx, |host, _, cx| {
            assert!(!host.pane.read(cx).has_visible_context_menu());
            assert_eq!(
                host.pane.read(cx).pane_context_menu.phase(),
                PresencePhase::Hidden
            );
        })
        .unwrap();
    }

    #[test]
    fn click_to_move_cursor_eligibility_filters_modes_clicks_and_modifiers() {
        let plain = gpui_kit::Modifiers::none();
        let alt = gpui_kit::Modifiers::alt();
        let ctrl = gpui_kit::Modifiers::control();
        let shift = gpui_kit::Modifiers::shift();
        let cmd = gpui_kit::Modifiers::command();

        // Off mode rejects all clicks.
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Off,
            1,
            plain
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Off,
            1,
            alt
        ));

        // AltClick mode accepts only single Alt/Option clicks without other modifiers.
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::AltClick,
            1,
            plain
        ));
        assert!(click_to_move_cursor_eligible(
            ClickToMoveCursorMode::AltClick,
            1,
            alt
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::AltClick,
            2,
            alt
        ));

        // Click mode accepts single plain or Alt clicks, rejecting multi-clicks & Ctrl/Shift/Cmd.
        assert!(click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            1,
            plain
        ));
        assert!(click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            1,
            alt
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            2,
            plain
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            3,
            plain
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            1,
            ctrl
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            1,
            shift
        ));
        assert!(!click_to_move_cursor_eligible(
            ClickToMoveCursorMode::Click,
            1,
            cmd
        ));
    }

    #[gpui_kit::test]
    fn terminal_pane_click_moves_cursor_without_breaking_drag_or_alt_block_selection(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::size;
        use parking_lot::Mutex;
        use pawsh_core::{
            LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
            TransportStreams,
        };
        use pawsh_term::worker::{SessionWorkerHandle, WorkerConfig};
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::atomic::AtomicU64;
        use tokio::sync::mpsc;

        struct CaptureTransport {
            session_id: SessionId,
            target: SessionTarget,
            out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
            ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
            writes: Arc<Mutex<Vec<Vec<u8>>>>,
        }

        impl SessionTransport for CaptureTransport {
            fn session_id(&self) -> SessionId {
                self.session_id
            }
            fn target(&self) -> &SessionTarget {
                &self.target
            }
            fn start<'life0, 'async_trait>(
                &'life0 mut self,
                _initial_size: TerminalSize,
            ) -> Pin<
                Box<
                    dyn Future<Output = Result<TransportStreams, TransportError>>
                        + Send
                        + 'async_trait,
                >,
            >
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                let out_rx = self.out_rx.lock().take();
                let ctrl_rx = self.ctrl_rx.lock().take();
                Box::pin(async move {
                    Ok(TransportStreams {
                        output_rx: out_rx.ok_or(TransportError::Closed)?,
                        control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                    })
                })
            }
            fn write<'life0, 'life1, 'async_trait>(
                &'life0 self,
                data: &'life1 [u8],
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                'life1: 'async_trait,
                Self: 'async_trait,
            {
                self.writes.lock().push(data.to_vec());
                Box::pin(async { Ok(()) })
            }
            fn resize<'life0, 'async_trait>(
                &'life0 self,
                _size: TerminalSize,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
            fn close<'life0, 'async_trait>(
                &'life0 self,
            ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
            where
                'life0: 'async_trait,
                Self: 'async_trait,
            {
                Box::pin(async { Ok(()) })
            }
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");

        let sid = SessionId::new();
        let pid = PaneId::new();
        let (_out_tx, out_rx) = mpsc::channel(16);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let transport = Box::new(CaptureTransport {
            session_id: sid,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
            writes: Arc::clone(&writes),
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let dirty_notify = Arc::new(Notify::new());
        let dn_clone = Arc::clone(&dirty_notify);
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 12),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(move || dn_clone.notify_one()),
            event_tx,
        );

        // Prompt "$ echo hello world" -> cols 0..18, cursor at (col=18, row=0).
        worker.with_engine(|eng| {
            eng.process_bytes(b"$ echo hello world");
        });

        let sink: HostActionSink = Rc::new(|_, _, _| {});
        let theme = Arc::new(ResolvedTheme::core_default());
        let worker_for_pane = worker.clone();
        let notify_for_pane = Arc::clone(&dirty_notify);
        let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
            let mut pane = TerminalPaneView::new(
                pid,
                sid,
                TerminalSize::new(80, 12),
                Arc::clone(&theme),
                TerminalSettings::default(),
                true,
                MotionPolicy::instant(),
                true,
                true,
                sink,
                None,
                cx,
            );
            pane.bind_worker(worker_for_pane, notify_for_pane, cx);
            pane
        });
        cx.run_until_parked();

        // Helper to compute exact window pixel position inside cell (col, row).
        let cell_pos = |pane: &TerminalPaneView, col: usize, row: usize| -> Point<Pixels> {
            let bounds = pane.bounds_cell.get();
            let metrics = pane.current_metrics();
            let pad = pane.theme.surface_style.terminal_padding;
            point(
                px(f32::from(bounds.origin.x) + pad + (col as f32 + 0.5) * metrics.cell_width),
                px(f32::from(bounds.origin.y) + pad + (row as f32 + 0.5) * metrics.line_height),
            )
        };

        // 1. Plain single click on 'h' of "hello" (col 7) without dragging sends 11 Left arrows.
        pane_window
            .update(cx, |pane, window, cx| {
                let pos = cell_pos(pane, 7, 0);
                pane.on_mouse_down(
                    &MouseDownEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers: gpui_kit::Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    },
                    window,
                    cx,
                );
                pane.on_mouse_up(
                    &MouseUpEvent {
                        button: MouseButton::Left,
                        position: pos,
                        modifiers: gpui_kit::Modifiers::none(),
                        click_count: 1,
                    },
                    window,
                    cx,
                );
            })
            .unwrap();

        // Wait briefly for Tokio transport write pump to deliver bytes.
        let deadline = Instant::now() + Duration::from_secs(2);
        while writes.lock().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(writes.lock().as_slice(), &[b"\x1b[D".repeat(11)]);
        writes.lock().clear();

        // 2. Dragging across cells selects text and does NOT emit cursor movement arrows.
        pane_window
            .update(cx, |pane, window, cx| {
                let p_start = cell_pos(pane, 2, 0);
                let p_end = cell_pos(pane, 6, 0);
                pane.on_mouse_down(
                    &MouseDownEvent {
                        button: MouseButton::Left,
                        position: p_start,
                        modifiers: gpui_kit::Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    },
                    window,
                    cx,
                );
                pane.on_mouse_move(
                    &MouseMoveEvent {
                        position: p_end,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: gpui_kit::Modifiers::none(),
                    },
                    window,
                    cx,
                );
                pane.on_mouse_up(
                    &MouseUpEvent {
                        button: MouseButton::Left,
                        position: p_end,
                        modifiers: gpui_kit::Modifiers::none(),
                        click_count: 1,
                    },
                    window,
                    cx,
                );
                assert!(pane.has_selection());
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(25));
        assert!(writes.lock().is_empty());

        // 3. Alt+Drag creates a block selection without emitting cursor movement arrows.
        pane_window
            .update(cx, |pane, window, cx| {
                let p_start = cell_pos(pane, 2, 0);
                let p_end = cell_pos(pane, 5, 0);
                pane.on_mouse_down(
                    &MouseDownEvent {
                        button: MouseButton::Left,
                        position: p_start,
                        modifiers: gpui_kit::Modifiers::alt(),
                        click_count: 1,
                        first_mouse: false,
                    },
                    window,
                    cx,
                );
                pane.on_mouse_move(
                    &MouseMoveEvent {
                        position: p_end,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: gpui_kit::Modifiers::alt(),
                    },
                    window,
                    cx,
                );
                pane.on_mouse_up(
                    &MouseUpEvent {
                        button: MouseButton::Left,
                        position: p_end,
                        modifiers: gpui_kit::Modifiers::alt(),
                        click_count: 1,
                    },
                    window,
                    cx,
                );
                assert!(pane.has_selection());
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(25));
        assert!(writes.lock().is_empty());

        worker.close();
        drop(rt);
    }
}
