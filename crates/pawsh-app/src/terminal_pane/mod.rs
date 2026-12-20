//! Isolated per-pane GPUI entity (`TerminalPaneView`) decoupling high-frequency terminal
//! rendering, PTY dirty wakeups, cursor blink, mouse selection, and scrolling from root
//! workbench chrome.

pub mod canvas;
pub mod font_plan;
pub mod input;
pub mod prep;

use canvas::TerminalCanvas;
use font_plan::{CellMetrics, FontConfigKey, ResolvedFontBundle, pixel_to_cell};
use gpui::{
    Bounds, ClipboardItem, Context, ElementId, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    ScrollEvent, ShapedLine, Styled, Task, Window, div, point,
};
use input::ScrollAccumulator;
use pawsh_config::TerminalSettings;
use pawsh_core::{
    MouseButton as TermMouseButton, MouseEventKind, PaneId, SessionId, TerminalInputEvent,
    TerminalModeFlags, TerminalSize, TerminalSnapshot,
};
use pawsh_plugin_api::HostAction;
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::{HostActionSink, MotionPolicy, ResolvedTheme};
use prep::TerminalCanvasCache;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Debounce delay before forwarding interactive window/pane resizes to PTY (`SIGWINCH`),
/// eliminating multi-frame prompt-staircase storms during drags and sidebar transitions.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(85);

/// Optional callback notifying the workbench only when a pane's committed grid size changes.
pub type ResizeNotifyCallback = Rc<dyn Fn(SessionId, TerminalSize, &mut gpui::App)>;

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

    // Per-pane two-tier render cache & inline viewport bounds
    cache: Rc<RefCell<TerminalCanvasCache<ShapedLine>>>,
    bounds_cell: Rc<Cell<Bounds<Pixels>>>,

    // Local mouse selection, scrolling & debounced resize state
    scroll_acc: ScrollAccumulator,
    dragging_selection: bool,
    last_drag_cell: Option<(u16, u16)>,
    initial_layout_done: bool,
    pending_resize: Option<(TerminalSize, Task<()>)>,

    // Focused-pane-only idle-gated cursor blink timer & background dirty wakeup pump
    cursor_phase_start: Instant,
    blink_task: Option<Task<()>>,
    dirty_pump_task: Option<Task<()>>,

    // Deferred action channel back to workbench (focus, close popover, resize status sync)
    action_sink: HostActionSink,
    on_size_changed: Option<ResizeNotifyCallback>,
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
        let mut view = Self {
            pane_id,
            session_id,
            worker: None,
            snapshot: Arc::new(TerminalSnapshot::blank(initial_size)),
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
            scroll_acc: ScrollAccumulator::default(),
            dragging_selection: false,
            last_drag_cell: None,
            initial_layout_done: false,
            pending_resize: None,
            cursor_phase_start: Instant::now(),
            blink_task: None,
            dirty_pump_task: None,
            action_sink,
            on_size_changed,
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
        let blink_changed = self.terminal_settings.cursor_blink != terminal_settings.cursor_blink
            || self.motion.cursor_tick_interval != motion.cursor_tick_interval
            || self.motion.smooth_cursor_breathing != motion.smooth_cursor_breathing;

        self.theme = theme;
        self.motion = motion;
        self.terminal_settings = terminal_settings;
        self.bold_as_bright = bold_as_bright;
        self.reduce_motion = cx.reduce_motion();

        if blink_changed {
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
        }
        if changed {
            self.sync_blink_timer(cx);
            cx.notify();
        }
    }

    pub fn set_sidebar_animating(&mut self, animating: bool) {
        self.sidebar_animating = animating;
        if animating {
            self.pending_resize = None;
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

        let scrolled_back = if resets_scroll && self.snapshot.display_offset > 0 {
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
        }

        let encoded = worker.encode_input(event);
        if !encoded.is_empty() {
            worker.write_bytes(encoded);
        }

        if scrolled_back {
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    /// Returns the currently selected terminal text, if any.
    pub fn selected_text(&self) -> Option<String> {
        let worker = self.worker.as_ref()?;
        worker.with_engine(|engine| engine.selected_text())
    }

    pub fn clear_scrollback(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.clear_scrollback());
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    pub fn scroll_page_up(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.scroll_page_up());
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    pub fn scroll_page_down(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.scroll_page_down());
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| engine.scroll_to_bottom());
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    /// Starts or cancels the per-pane cursor blink timer.
    ///
    /// Runs ONLY when this pane is focused, visible, `cursor_blink == true`, and OS
    /// `reduce_motion` is disabled. Uses `MotionPolicy::cursor_tick_interval` (`530ms` binary
    /// blink in Core-only mode; `33ms` smooth breathing when `pawsh.motion` is active).
    fn sync_blink_timer(&mut self, cx: &mut Context<Self>) {
        let should_run = self.is_focused
            && self.is_visible
            && self.terminal_settings.cursor_blink
            && !self.reduce_motion;

        if !should_run {
            self.blink_task = None;
            return;
        }

        let interval = self.motion.cursor_tick_interval.max(Duration::from_millis(16));
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |pane, cx| {
                        if !pane.is_focused
                            || !pane.is_visible
                            || !pane.terminal_settings.cursor_blink
                            || cx.reduce_motion()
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
        let local = point(window_pos.x - bounds.origin.x, window_pos.y - bounds.origin.y);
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
        (self.action_sink)(HostAction::FocusPane(self.pane_id), window, cx);
        (self.action_sink)(HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        // Lock-free atomic read of terminal mouse reporting flags!
        let mode = worker.mode_flags();
        if mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) && !event.modifiers.shift
        {
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Left),
                col,
                row,
                modifiers: pawsh_core::Modifiers::empty(),
            };
            self.send_input(&input, cx);
            return;
        }

        let mut dragging = false;
        worker.with_engine(|engine| match event.click_count {
            0 | 1 => {
                if event.modifiers.alt {
                    engine.start_block_selection_at(col as usize, row as usize);
                } else {
                    engine.start_selection_at(col as usize, row as usize);
                }
                dragging = true;
            }
            2 => {
                engine.select_word(col as usize, row as usize);
            }
            _ => {
                engine.select_line(row as usize);
            }
        });

        self.dragging_selection = dragging;
        self.last_drag_cell = dragging.then_some((col, row));
        self.snapshot = worker.latest_snapshot();
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dragging_selection || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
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

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging_selection {
            self.dragging_selection = false;
            self.last_drag_cell = None;
            if self.terminal_settings.copy_on_select
                && let Some(text) = self.selected_text()
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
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

        let metrics = self.current_metrics();
        let delta_lines = self.scroll_acc.consume(
            event.delta,
            event.touch_phase,
            metrics.line_height,
            Instant::now(),
        );
        if delta_lines == 0 {
            return;
        }

        let Some(worker) = self.worker.clone() else {
            return;
        };
        let mode = worker.mode_flags();

        if mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) || mode.contains(TerminalModeFlags::ALT_SCREEN)
        {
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

        worker.with_engine(|engine| engine.scroll_lines(delta_lines));
        self.snapshot = worker.latest_snapshot();
        cx.notify();
    }
}

impl Render for TerminalPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let font_bundle = self.ensure_font_bundle(window);
        let reduce_motion = cx.reduce_motion();
        let cursor_alpha = if self.terminal_settings.cursor_blink {
            self.motion
                .cursor_opacity_at(self.cursor_phase_start.elapsed().as_secs_f32(), reduce_motion)
        } else {
            1.0
        };

        let weak = cx.weak_entity();
        let app_handle = cx.to_async();

        let canvas = TerminalCanvas::new(
            ElementId::from(("terminal-canvas", self.pane_id.as_u64())),
            Arc::clone(&self.snapshot),
            Arc::clone(&self.theme),
            font_bundle,
            self.terminal_settings.cursor_style,
            self.terminal_settings.cursor_blink,
            self.bold_as_bright,
            Rc::clone(&self.cache),
            Rc::clone(&self.bounds_cell),
        )
        .focused(self.is_focused)
        .cursor_opacity(cursor_alpha)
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

        div()
            .id(ElementId::from(("terminal-pane", self.pane_id.as_u64())))
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor(gpui::CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .child(canvas)
    }
}
