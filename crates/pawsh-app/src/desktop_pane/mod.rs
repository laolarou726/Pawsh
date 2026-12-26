//! Isolated per-pane GPUI entity (`DesktopPaneView`) for high-performance graphical remote
//! desktop sessions (VNC, RDP, and future graphical protocols).
//!
//! Performance isolation invariants:
//! - Framebuffer dirty wakeups, pointer movement, keyboard/IME events, and tiled GPU uploads
//!   update ONLY this `Entity<DesktopPaneView>` and NEVER call `cx.notify()` on `PawshWorkbench`.
//! - Uses `254×254 + 1px` border (`<= 256×256`) packed GPUI atlas tiles via [`tiles::DesktopTileAtlasCache`]
//!   so clean tiles incur 0 CPU copy / 0 GPU upload and superseded tiles are immediately disposed
//!   with `window.drop_image(...)`.
//! - Hidden tabs call `DesktopFramebuffer::set_visible(false)` AND `DesktopSession::set_visible(false)`
//!   so backgrounded sessions produce 0 GPUI wakeups and pause remote server encoding.

pub mod input;
pub mod tiles;
pub mod toolbar;

use gpui_kit::{
    Bounds, ClipboardItem, Context, CursorStyle, ElementId, InteractiveElement, IntoElement,
    KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollEvent, Styled, Task, Window, canvas,
    div, point, px, size,
};
use input::{
    gpui_to_desktop_modifiers, gpui_to_desktop_mouse_button, key_down_to_desktop_input,
    key_up_to_desktop_input, scroll_delta_to_wheel,
};
use pawsh_core::{
    ConnectionState, DesktopCapabilities, DesktopCursorMode, DesktopFramebuffer, DesktopInputEvent,
    DesktopLiveSettings, DesktopMouseButtons, DesktopScalingMode, DesktopSession, DesktopSize,
    DesktopSpecialKeyCombo, DesktopTelemetry, PaneId, SessionId, SessionTarget, global_i18n,
};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::HostAction;
use pawsh_ui::{HostActionSink, ResolvedTheme};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tiles::{DesktopCursorTextureCache, DesktopTileAtlasCache, DesktopViewportTransform};
use tokio::sync::Notify;
use toolbar::{
    DesktopActionCallback, DesktopToolbarProps, DesktopUiAction, render_connection_overlay,
    render_desktop_toolbar, render_special_keys_bar,
};

/// Debounce delay before forwarding pane viewport resizes to remote desktop (`DISP` / `SetDesktopSize`).
const DESKTOP_RESIZE_DEBOUNCE: Duration = Duration::from_millis(180);

/// Callback asking the owning `PawshWorkbench` to re-render when the live settings drawer toggles
/// so protocol-specific plugin controls mount/unmount cleanly.
pub type DesktopOverlaySyncCallback = Rc<dyn Fn(&mut gpui_kit::App)>;

/// Isolated GPUI view rendering a live graphical remote desktop session inside any Pawsh tab or split pane.
pub struct DesktopPaneView {
    pub pane_id: PaneId,
    pub session_id: SessionId,
    target: SessionTarget,
    connection_state: ConnectionState,
    session: Option<Arc<dyn DesktopSession>>,
    framebuffer: Option<Arc<DesktopFramebuffer>>,
    live_settings: DesktopLiveSettings,
    capabilities: DesktopCapabilities,
    theme: Arc<ResolvedTheme>,
    motion: MotionPolicy,
    sink: HostActionSink,
    on_overlay_sync: Option<DesktopOverlaySyncCallback>,
    focused: bool,
    visible: bool,
    window_active: bool,
    suppress_input: bool,
    caps_lock: bool,
    pressed_buttons: DesktopMouseButtons,
    last_pointer_window: Option<Point<Pixels>>,
    pan_x: f32,
    pan_y: f32,
    toolbar_collapsed: bool,
    settings_drawer_open: bool,
    special_keys_open: bool,
    last_synced_clipboard_hash: u64,
    tile_cache: Rc<RefCell<DesktopTileAtlasCache>>,
    cursor_cache: Rc<RefCell<DesktopCursorTextureCache>>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    last_xform: Rc<Cell<DesktopViewportTransform>>,
    last_sent_resize: Option<(u32, u32, u16)>,
    pending_resize_task: Option<Task<()>>,
    #[allow(
        dead_code,
        reason = "holds the event-driven GPUI frame wakeup task alive for the session lifetime"
    )]
    frame_task: Option<Task<()>>,
}

fn hash_clipboard_text(text: &str) -> u64 {
    use rustc_hash::FxHasher;
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    text.hash(&mut h);
    h.finish()
}

impl DesktopPaneView {
    /// Creates a new unbound [`DesktopPaneView`] ready for [`Self::bind_session`].
    #[allow(
        clippy::too_many_arguments,
        reason = "view constructor threads pane/session identity, target, theme, motion, and action sink"
    )]
    pub fn new(
        pane_id: PaneId,
        session_id: SessionId,
        target: SessionTarget,
        theme: Arc<ResolvedTheme>,
        motion: MotionPolicy,
        focused: bool,
        visible: bool,
        sink: HostActionSink,
    ) -> Self {
        Self {
            pane_id,
            session_id,
            target,
            connection_state: ConnectionState::Connecting,
            session: None,
            framebuffer: None,
            live_settings: DesktopLiveSettings::default(),
            capabilities: DesktopCapabilities::empty(),
            theme,
            motion,
            sink,
            on_overlay_sync: None,
            focused,
            visible,
            window_active: true,
            suppress_input: false,
            caps_lock: false,
            pressed_buttons: DesktopMouseButtons::empty(),
            last_pointer_window: None,
            pan_x: 0.0,
            pan_y: 0.0,
            toolbar_collapsed: false,
            settings_drawer_open: false,
            special_keys_open: false,
            last_synced_clipboard_hash: 0,
            tile_cache: Rc::new(RefCell::new(DesktopTileAtlasCache::new())),
            cursor_cache: Rc::new(RefCell::new(DesktopCursorTextureCache::default())),
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            last_xform: Rc::new(Cell::new(DesktopViewportTransform::default())),
            last_sent_resize: None,
            pending_resize_task: None,
            frame_task: None,
        }
    }

    pub fn set_on_overlay_sync(&mut self, cb: Option<DesktopOverlaySyncCallback>) {
        self.on_overlay_sync = cb;
    }

    #[inline]
    pub fn target(&self) -> &SessionTarget {
        &self.target
    }

    #[inline]
    pub fn connection_state(&self) -> &ConnectionState {
        &self.connection_state
    }

    #[inline]
    pub fn live_settings(&self) -> &DesktopLiveSettings {
        &self.live_settings
    }

    #[inline]
    pub fn capabilities(&self) -> DesktopCapabilities {
        self.capabilities
    }

    #[inline]
    pub fn is_settings_drawer_open(&self) -> bool {
        self.settings_drawer_open
    }

    #[inline]
    pub fn is_toolbar_collapsed(&self) -> bool {
        self.toolbar_collapsed
    }

    #[inline]
    pub fn is_capturing_all_keys(&self) -> bool {
        self.live_settings.capture_all_keys && !self.live_settings.view_only
    }

    pub fn telemetry(&self) -> DesktopTelemetry {
        self.framebuffer
            .as_ref()
            .map_or_else(DesktopTelemetry::default, |fb| fb.telemetry())
    }

    pub fn framebuffer_dimensions(&self) -> (u32, u32) {
        self.framebuffer
            .as_ref()
            .map_or((0, 0), |fb| fb.dimensions())
    }

    /// Binds a live [`DesktopSession`] and [`DesktopFramebuffer`], attaching an event-driven
    /// `Notify` wakeup loop (0% idle CPU, skipped under GPUI `TestScheduler`).
    pub fn bind_session(
        &mut self,
        session: Arc<dyn DesktopSession>,
        framebuffer: Arc<DesktopFramebuffer>,
        frame_notify: Arc<Notify>,
        cx: &mut Context<Self>,
    ) {
        self.capabilities = session.capabilities();
        self.live_settings = session.initial_live_settings().clamped();
        framebuffer.swap_notifier(Arc::clone(&frame_notify));
        framebuffer.set_visible(self.visible);
        session.set_visible(self.visible);
        self.session = Some(session);
        self.framebuffer = Some(framebuffer);
        self.last_sent_resize = None;

        if cx.is_test() {
            self.frame_task = None;
        } else {
            let task = cx.spawn(async move |this, cx| {
                loop {
                    frame_notify.notified().await;
                    let ok = this.update(cx, |pane, cx| {
                        pane.flush_remote_clipboard(cx);
                        cx.notify();
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            });
            self.frame_task = Some(task);
        }
        cx.notify();
    }

    /// Releases all GPU atlas tile & cursor `RenderImage` textures via `window.drop_image(...)`.
    pub fn release_gpu_resources(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        self.tile_cache.borrow_mut().clear_all();
        self.tile_cache.borrow_mut().drop_evicted_on_window(window);
        self.cursor_cache.borrow_mut().clear();
        self.cursor_cache
            .borrow_mut()
            .drop_evicted_on_window(window);
    }

    pub fn set_connection_state(&mut self, state: ConnectionState, cx: &mut Context<Self>) {
        if self.connection_state != state {
            self.connection_state = state;
            cx.notify();
        }
    }

    pub fn set_appearance(
        &mut self,
        theme: Arc<ResolvedTheme>,
        motion: MotionPolicy,
        cx: &mut Context<Self>,
    ) {
        self.theme = theme;
        self.motion = motion;
        cx.notify();
    }

    pub fn set_suppress_input(&mut self, suppress: bool) {
        if suppress && !self.suppress_input {
            self.release_all_remote_keys();
        }
        self.suppress_input = suppress;
    }

    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active {
            self.release_all_remote_keys();
        } else if self.focused && self.visible {
            self.sync_local_clipboard_to_remote(cx);
        }
    }

    pub fn set_focus_and_visibility(
        &mut self,
        focused: bool,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let was_focused = self.focused;
        let was_visible = self.visible;
        self.focused = focused;
        self.visible = visible;

        if was_focused && !focused {
            self.release_all_remote_keys();
        }
        if was_visible != visible {
            if let Some(ref fb) = self.framebuffer {
                fb.set_visible(visible);
            }
            if let Some(ref session) = self.session {
                session.set_visible(visible);
            }
        }
        if focused && visible && !was_focused {
            self.sync_local_clipboard_to_remote(cx);
        }
        if was_focused != focused || was_visible != visible {
            cx.notify();
        }
    }

    pub fn set_settings_drawer_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.settings_drawer_open != open {
            self.settings_drawer_open = open;
            if open {
                self.special_keys_open = false;
            }
            if let Some(ref cb) = self.on_overlay_sync {
                cb(cx);
            }
            cx.notify();
        }
    }

    /// Applies updated live runtime settings both locally and onto the live [`DesktopSession`].
    pub fn apply_live_settings(&mut self, settings: DesktopLiveSettings, cx: &mut Context<Self>) {
        let clamped = settings.clamped();
        let dyn_enabled = clamped.dynamic_resize && !self.live_settings.dynamic_resize;
        if clamped.view_only && !self.live_settings.view_only {
            self.release_all_remote_keys();
        }
        self.live_settings = clamped.clone();
        if let Some(ref session) = self.session {
            let _ = session.update_live_settings(clamped);
        }
        if dyn_enabled {
            self.last_sent_resize = None;
        }
        if self.settings_drawer_open
            && let Some(ref cb) = self.on_overlay_sync
        {
            cb(cx);
        }
        cx.notify();
    }

    pub fn send_special_combo(&self, combo: DesktopSpecialKeyCombo) {
        if self.live_settings.view_only {
            return;
        }
        if let Some(ref session) = self.session {
            let _ = session.send_input(DesktopInputEvent::SpecialCombo(combo));
        }
    }

    /// Dismisses any open in-pane desktop menu (special keys bar or live settings drawer).
    pub fn dismiss_popups(&mut self, cx: &mut Context<Self>) -> bool {
        if self.special_keys_open {
            self.special_keys_open = false;
            cx.notify();
            return true;
        }
        if self.settings_drawer_open {
            self.set_settings_drawer_open(false, cx);
            return true;
        }
        false
    }

    /// Handles a host Paste action (`Cmd+V` / `Ctrl+Shift+V`) for this desktop pane.
    pub fn handle_host_paste(&mut self, text: String) {
        if text.is_empty() || self.suppress_input || self.live_settings.view_only {
            return;
        }
        if self.live_settings.clipboard_mode.allows_send()
            && self
                .capabilities
                .contains(DesktopCapabilities::CLIPBOARD_SYNC)
        {
            self.last_synced_clipboard_hash = hash_clipboard_text(&text);
            if let Some(ref session) = self.session {
                let _ = session.send_clipboard_text(text);
            }
        } else {
            self.send_committed_text(&text);
        }
    }

    /// Immediately flushes any pending remote clipboard text into the local OS clipboard.
    pub fn flush_remote_clipboard_now(&mut self, cx: &mut Context<Self>) {
        self.flush_remote_clipboard(cx);
    }

    /// Routes a GPUI [`KeyDownEvent`] to the remote desktop session.
    pub fn send_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.suppress_input || self.live_settings.view_only {
            return false;
        }
        // Proactively push fresh local OS clipboard right before Ctrl+V / Cmd+V reaches remote OS.
        let m = &event.keystroke.modifiers;
        if (m.control || m.platform) && !m.alt && event.keystroke.key.eq_ignore_ascii_case("v") {
            self.sync_local_clipboard_to_remote(cx);
        }
        let Some(input_ev) =
            key_down_to_desktop_input(event, self.live_settings.capture_all_keys, self.caps_lock)
        else {
            return false;
        };
        if let Some(ref session) = self.session {
            let _ = session.send_input(input_ev);
            return true;
        }
        false
    }

    /// Routes a GPUI [`KeyUpEvent`] to the remote desktop session.
    pub fn send_key_up(&mut self, event: &KeyUpEvent, _cx: &mut Context<Self>) -> bool {
        if self.suppress_input || self.live_settings.view_only {
            return false;
        }
        let Some(input_ev) =
            key_up_to_desktop_input(event, self.live_settings.capture_all_keys, self.caps_lock)
        else {
            return false;
        };
        if let Some(ref session) = self.session {
            let _ = session.send_input(input_ev);
            return true;
        }
        false
    }

    /// Reconciles modifier key state changes with the remote desktop session.
    pub fn send_modifiers_changed(&mut self, event: &ModifiersChangedEvent) {
        self.caps_lock = event.capslock.on;
        if self.suppress_input || self.live_settings.view_only {
            return;
        }
        if let Some(ref session) = self.session {
            let mods = gpui_to_desktop_modifiers(event.modifiers, self.caps_lock);
            let _ = session.send_input(DesktopInputEvent::ModifiersSync { modifiers: mods });
        }
    }

    /// Routes committed IME / Unicode text directly to the remote desktop session.
    pub fn send_committed_text(&self, text: &str) {
        if text.is_empty() || self.suppress_input || self.live_settings.view_only {
            return;
        }
        if let Some(ref session) = self.session {
            let _ = session.send_input(DesktopInputEvent::UnicodeText(text.to_string()));
        }
    }

    /// Pushes local OS clipboard text to the remote desktop if permitted by `clipboard_mode`.
    pub fn sync_local_clipboard_to_remote(&mut self, cx: &mut Context<Self>) {
        if self.live_settings.view_only
            || !self.live_settings.clipboard_mode.allows_send()
            || !self
                .capabilities
                .contains(DesktopCapabilities::CLIPBOARD_SYNC)
        {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let h = hash_clipboard_text(&text);
        if h == self.last_synced_clipboard_hash {
            return;
        }
        self.last_synced_clipboard_hash = h;
        if let Some(ref session) = self.session {
            let _ = session.send_clipboard_text(text);
        }
    }

    /// Writes any pending remote clipboard text to the local OS clipboard (with echo suppression).
    fn flush_remote_clipboard(&mut self, cx: &mut Context<Self>) {
        if !self.live_settings.clipboard_mode.allows_receive() {
            if let Some(ref fb) = self.framebuffer {
                let _ = fb.take_remote_clipboard();
            }
            return;
        }
        let pending = self
            .framebuffer
            .as_ref()
            .and_then(|fb| fb.take_remote_clipboard());
        if let Some(text) = pending
            && !text.is_empty()
        {
            let h = hash_clipboard_text(&text);
            if h != self.last_synced_clipboard_hash {
                self.last_synced_clipboard_hash = h;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    fn release_all_remote_keys(&mut self) {
        self.pressed_buttons = DesktopMouseButtons::empty();
        if let Some(ref session) = self.session {
            let _ = session.send_input(DesktopInputEvent::ReleaseAllKeys);
        }
    }

    fn pointer_to_remote(&self, window_pos: Point<Pixels>) -> Option<(u16, u16)> {
        let bounds = self.canvas_bounds.get();
        let lx = f32::from(window_pos.x) - f32::from(bounds.origin.x);
        let ly = f32::from(window_pos.y) - f32::from(bounds.origin.y);
        self.last_xform.get().local_to_remote(lx, ly)
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.last_pointer_window = Some(event.position);
        if self.suppress_input || self.live_settings.view_only {
            return;
        }
        if let Some((rx, ry)) = self.pointer_to_remote(event.position)
            && let Some(ref session) = self.session
        {
            let _ = session.send_input(DesktopInputEvent::PointerMove {
                x: rx,
                y: ry,
                buttons: self.pressed_buttons,
            });
        }
        if self.live_settings.cursor_mode == DesktopCursorMode::Local
            && self.cursor_cache.borrow().has_custom_shape()
        {
            cx.notify();
        }
    }

    fn handle_mouse_down(
        &mut self,
        button: MouseButton,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_pointer_window = Some(event.position);
        if self.special_keys_open {
            self.special_keys_open = false;
            cx.notify();
        }
        if !self.focused {
            (self.sink)(HostAction::FocusPane(self.pane_id), window, cx);
        }
        if self.suppress_input || self.live_settings.view_only {
            return;
        }
        let dbtn = gpui_to_desktop_mouse_button(button);
        self.pressed_buttons.insert(dbtn.bit());
        if let Some((rx, ry)) = self.pointer_to_remote(event.position)
            && let Some(ref session) = self.session
        {
            let _ = session.send_input(DesktopInputEvent::PointerButton {
                x: rx,
                y: ry,
                button: dbtn,
                pressed: true,
                buttons: self.pressed_buttons,
            });
        }
    }

    fn handle_mouse_up(
        &mut self,
        button: MouseButton,
        event: &MouseUpEvent,
        _cx: &mut Context<Self>,
    ) {
        self.last_pointer_window = Some(event.position);
        let dbtn = gpui_to_desktop_mouse_button(button);
        self.pressed_buttons.remove(dbtn.bit());
        if self.suppress_input || self.live_settings.view_only {
            return;
        }
        if let Some((rx, ry)) = self.pointer_to_remote(event.position)
            && let Some(ref session) = self.session
        {
            let _ = session.send_input(DesktopInputEvent::PointerButton {
                x: rx,
                y: ry,
                button: dbtn,
                pressed: false,
                buttons: self.pressed_buttons,
            });
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if self.suppress_input {
            return;
        }
        let (dx, dy) = scroll_delta_to_wheel(event.delta, self.live_settings.scroll_speed_percent);
        if self.live_settings.scaling_mode == DesktopScalingMode::ActualSize
            && event.modifiers.shift
        {
            self.pan_x = (self.pan_x - dx * 28.0).max(0.0);
            self.pan_y = (self.pan_y - dy * 28.0).max(0.0);
            cx.notify();
            return;
        }
        if self.live_settings.view_only {
            return;
        }
        if let Some((rx, ry)) = self.pointer_to_remote(event.position)
            && let Some(ref session) = self.session
        {
            let _ = session.send_input(DesktopInputEvent::PointerWheel {
                x: rx,
                y: ry,
                delta_x: dx,
                delta_y: dy,
                buttons: self.pressed_buttons,
            });
        }
    }

    fn maybe_schedule_dynamic_resize(
        &mut self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) {
        if !self.live_settings.dynamic_resize
            || !self
                .capabilities
                .contains(DesktopCapabilities::DYNAMIC_RESIZE)
            || !matches!(self.connection_state, ConnectionState::Connected)
        {
            return;
        }
        let logical_w = f32::from(bounds.size.width);
        let logical_h = f32::from(bounds.size.height);
        if !logical_w.is_finite()
            || !logical_h.is_finite()
            || logical_w < 200.0
            || logical_h < 200.0
        {
            return;
        }
        let scale = if scale_factor.is_finite() && scale_factor > 0.5 {
            scale_factor
        } else {
            1.0
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "viewport dimensions are finite and clamped strictly within valid u32 desktop bounds"
        )]
        let raw_w = (logical_w * scale).round().clamp(200.0, 8192.0) as u32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "viewport dimensions are finite and clamped strictly within valid u32 desktop bounds"
        )]
        let raw_h = (logical_h * scale).round().clamp(200.0, 4320.0) as u32;
        // Align to even pixel dimensions (required by RDP DISP & video-oriented codecs)
        let target_w = (raw_w & !1).max(200);
        let target_h = (raw_h & !1).max(200);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "DPI scale percent is clamped into [100, 500]"
        )]
        let scale_pct = (scale * 100.0).round().clamp(100.0, 500.0) as u16;
        let key = (target_w, target_h, scale_pct);
        if self.last_sent_resize == Some(key) {
            return;
        }
        let (cur_w, cur_h) = self.framebuffer_dimensions();
        if cur_w == target_w && cur_h == target_h {
            self.last_sent_resize = Some(key);
            return;
        }
        self.last_sent_resize = Some(key);
        if cx.is_test() {
            if let Some(ref session) = self.session {
                let _ = session.request_resize(DesktopSize::new(target_w, target_h, scale_pct));
            }
            return;
        }
        let session_opt = self.session.clone();
        self.pending_resize_task = Some(cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(DESKTOP_RESIZE_DEBOUNCE)
                .await;
            if let Some(session) = session_opt {
                let _ = session.request_resize(DesktopSize::new(target_w, target_h, scale_pct));
            }
        }));
    }

    fn handle_ui_action(
        &mut self,
        action: DesktopUiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            DesktopUiAction::UpdateLiveSettings(next) => self.apply_live_settings(next, cx),
            DesktopUiAction::SendSpecialCombo(combo) => {
                self.special_keys_open = false;
                self.send_special_combo(combo);
                cx.notify();
            }
            DesktopUiAction::SendClipboard => {
                self.last_synced_clipboard_hash = 0;
                self.sync_local_clipboard_to_remote(cx);
            }
            DesktopUiAction::TypeClipboard => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.send_committed_text(&text);
                }
            }
            DesktopUiAction::ForceFullRefresh => {
                if let Some(ref session) = self.session {
                    let _ = session.request_full_refresh();
                }
            }
            DesktopUiAction::Reconnect => {
                (self.sink)(HostAction::ReconnectSession(self.session_id), window, cx);
            }
            DesktopUiAction::ToggleToolbarCollapsed => {
                self.toolbar_collapsed = !self.toolbar_collapsed;
                if self.toolbar_collapsed {
                    self.special_keys_open = false;
                }
                if self.settings_drawer_open
                    && let Some(ref cb) = self.on_overlay_sync
                {
                    cb(cx);
                }
                cx.notify();
            }
            DesktopUiAction::ToggleSettingsDrawer => {
                self.set_settings_drawer_open(!self.settings_drawer_open, cx);
            }
            DesktopUiAction::ToggleSpecialKeysMenu => {
                self.special_keys_open = !self.special_keys_open;
                cx.notify();
            }
        }
    }
}

impl Render for DesktopPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let i18n = global_i18n().snapshot();
        let telemetry = self.telemetry();
        let fb_dims = self.framebuffer_dimensions();
        let scale_factor = window.scale_factor();

        // Sync dirty GPU tiles only when framebuffer generation advanced (0 work on clean frames)
        if let Some(ref fb) = self.framebuffer {
            self.tile_cache.borrow_mut().sync_from_framebuffer(fb);
            self.cursor_cache.borrow_mut().sync(fb);
        }
        let has_frame = self.tile_cache.borrow().has_frame();

        let prev_bounds = self.canvas_bounds.get();
        if f32::from(prev_bounds.size.width) >= 200.0 && f32::from(prev_bounds.size.height) >= 200.0
        {
            self.maybe_schedule_dynamic_resize(prev_bounds, scale_factor, cx);
        }

        let weak = cx.entity().downgrade();
        let on_action: DesktopActionCallback = Rc::new(move |act, window, cx| {
            let _ = weak.update(cx, |pane, cx| pane.handle_ui_action(act, window, cx));
        });

        let tb_props = DesktopToolbarProps {
            session_id: self.session_id,
            target: &self.target,
            state: &self.connection_state,
            live: &self.live_settings,
            caps: self.capabilities,
            telemetry: &telemetry,
            fb_dims,
            toolbar_collapsed: self.toolbar_collapsed,
            settings_open: self.settings_drawer_open,
            special_keys_open: self.special_keys_open,
            theme: &self.theme,
            motion: self.motion,
            i18n: &i18n,
        };
        let toolbar_el = render_desktop_toolbar(&tb_props, &on_action);
        let special_keys_el = self.special_keys_open.then(|| {
            render_special_keys_bar(self.session_id, &self.theme, self.motion, &on_action)
        });
        let conn_overlay = render_connection_overlay(&tb_props, has_frame, &on_action);

        let tile_cache_pre = Rc::clone(&self.tile_cache);
        let tile_cache = Rc::clone(&self.tile_cache);
        let cursor_cache = Rc::clone(&self.cursor_cache);
        let canvas_bounds_cell = Rc::clone(&self.canvas_bounds);
        let last_xform_cell = Rc::clone(&self.last_xform);
        let scaling = self.live_settings.scaling_mode;
        let cursor_mode = self.live_settings.cursor_mode;
        let pan_x = self.pan_x;
        let pan_y = self.pan_y;
        let pointer_pos = self.last_pointer_window;
        let show_custom_cursor = cursor_mode == DesktopCursorMode::Local
            && pointer_pos.is_some()
            && !self.suppress_input;
        let bg_color = self.theme.term_bg;

        let desktop_canvas = canvas(
            move |bounds, _window, _cx| {
                canvas_bounds_cell.set(bounds);
                let (fw, fh) = tile_cache_pre.borrow().dimensions();
                let xform = DesktopViewportTransform::compute(
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                    fw,
                    fh,
                    scaling,
                    pan_x,
                    pan_y,
                );
                last_xform_cell.set(xform);
                (bounds, xform)
            },
            move |bounds, (_, xform), window, _cx| {
                let mut tc = tile_cache.borrow_mut();
                tc.drop_evicted_on_window(window);
                tc.paint_tiles(bounds.origin, &xform, bounds, window);

                let mut cc = cursor_cache.borrow_mut();
                cc.drop_evicted_on_window(window);
                if show_custom_cursor && let Some(pos) = pointer_pos {
                    cc.paint_cursor(pos, &xform, bounds, window);
                }
            },
        )
        .size_full();

        // Note: GPUI 0.3's `CursorStyle` enum has no `None`/hidden variant; use Crosshair for
        // Dot mode and Arrow otherwise (custom cursor sprites paint only when `has_custom_shape()`).
        let cursor_style = match cursor_mode {
            DesktopCursorMode::Dot if has_frame => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        };

        let mut canvas_wrap = div()
            .id(ElementId::from(("desktop-canvas", self.pane_id.as_u64())))
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .bg(bg_color)
            .cursor(cursor_style)
            .on_mouse_move(cx.listener(|this, ev, _window, cx| {
                this.handle_mouse_move(ev, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev, window, cx| {
                    this.handle_mouse_down(MouseButton::Left, ev, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev, _window, cx| {
                    this.handle_mouse_up(MouseButton::Left, ev, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev, window, cx| {
                    this.handle_mouse_down(MouseButton::Right, ev, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, ev, _window, cx| {
                    this.handle_mouse_up(MouseButton::Right, ev, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev, window, cx| {
                    this.handle_mouse_down(MouseButton::Middle, ev, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, ev, _window, cx| {
                    this.handle_mouse_up(MouseButton::Middle, ev, cx);
                }),
            )
            .on_scroll(cx.listener(|this, ev, _window, cx| {
                this.handle_scroll(ev, cx);
            }))
            .child(desktop_canvas);

        if let Some(ov) = conn_overlay {
            canvas_wrap = canvas_wrap.child(ov);
        }

        let mut root = div()
            .id(ElementId::from(("desktop-pane", self.pane_id.as_u64())))
            .relative()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(bg_color);

        if self.toolbar_collapsed {
            root = root.child(canvas_wrap).child(toolbar_el);
        } else {
            root = root.child(toolbar_el).child(canvas_wrap);
        }

        if let Some(sk) = special_keys_el {
            root = root.child(sk);
        }

        // Subtle focus border when multi-pane or capturing all keys
        if self.live_settings.capture_all_keys && self.focused && !self.live_settings.view_only {
            let toolbar_h = self.theme.components.metrics.desktop_toolbar_h;
            root = root.child(
                div()
                    .absolute()
                    .top(pawsh_ui::ui_rem(if self.toolbar_collapsed {
                        0.0
                    } else {
                        toolbar_h
                    }))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .border_1()
                    .border_color(self.theme.accent.alpha(0.55)),
            );
        }

        // Reserve space hint unused warning avoidance
        let _ = (point::<Pixels>, size::<Pixels>);

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_manager::SessionManager;
    use parking_lot::Mutex;
    use pawsh_config::PluginsConfig;
    use pawsh_core::{
        DesktopBackBuffer, DesktopClipboardMode, DesktopQualityPreset, DesktopRect,
        DesktopSessionStreams, PluginId, SessionControlEvent, TransportControl, TransportError,
    };
    use pawsh_plugin_api::{
        DesktopSessionProvider, PawshPlugin, PluginActivateContext, PluginCapabilities,
        PluginCategory, PluginDeactivateContext, PluginError, PluginHost, PluginInitContext,
        PluginManifest,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::mpsc;

    struct MockDesktopState {
        inputs: Mutex<Vec<DesktopInputEvent>>,
        live_updates: Mutex<Vec<DesktopLiveSettings>>,
        controls: Mutex<Vec<TransportControl>>,
        clipboards: Mutex<Vec<String>>,
        resizes: Mutex<Vec<DesktopSize>>,
        visible: AtomicBool,
        closed: AtomicBool,
        full_refreshes: Mutex<usize>,
    }

    impl MockDesktopState {
        fn new() -> Self {
            Self {
                inputs: Mutex::new(Vec::new()),
                live_updates: Mutex::new(Vec::new()),
                controls: Mutex::new(Vec::new()),
                clipboards: Mutex::new(Vec::new()),
                resizes: Mutex::new(Vec::new()),
                visible: AtomicBool::new(true),
                closed: AtomicBool::new(false),
                full_refreshes: Mutex::new(0),
            }
        }
    }

    struct MockDesktopSession {
        session_id: SessionId,
        target: SessionTarget,
        state: Arc<MockDesktopState>,
        framebuffer: Arc<DesktopFramebuffer>,
    }

    impl DesktopSession for MockDesktopSession {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        fn capabilities(&self) -> DesktopCapabilities {
            DesktopCapabilities::DYNAMIC_RESIZE
                | DesktopCapabilities::CLIPBOARD_SYNC
                | DesktopCapabilities::LIVE_QUALITY
        }

        fn initial_live_settings(&self) -> DesktopLiveSettings {
            DesktopLiveSettings::default()
        }

        fn start(
            &mut self,
            _runtime: &tokio::runtime::Handle,
            _initial_viewport: DesktopSize,
        ) -> Result<DesktopSessionStreams, TransportError> {
            let (tx, rx) = mpsc::unbounded_channel();
            let _ = tx.send(SessionControlEvent::StateChanged(
                ConnectionState::Connected,
            ));
            Ok(DesktopSessionStreams {
                framebuffer: Arc::clone(&self.framebuffer),
                control_rx: rx,
            })
        }

        fn send_input(&self, event: DesktopInputEvent) -> Result<(), TransportError> {
            self.state.inputs.lock().push(event);
            Ok(())
        }

        fn request_resize(&self, size: DesktopSize) -> Result<(), TransportError> {
            self.state.resizes.lock().push(size);
            Ok(())
        }

        fn update_live_settings(
            &self,
            settings: DesktopLiveSettings,
        ) -> Result<(), TransportError> {
            self.state.live_updates.lock().push(settings);
            Ok(())
        }

        fn send_clipboard_text(&self, text: String) -> Result<(), TransportError> {
            self.state.clipboards.lock().push(text);
            Ok(())
        }

        fn request_full_refresh(&self) -> Result<(), TransportError> {
            *self.state.full_refreshes.lock() += 1;
            Ok(())
        }

        fn set_visible(&self, visible: bool) {
            self.state.visible.store(visible, Ordering::Release);
        }

        fn send_control(&self, control: TransportControl) -> Result<(), TransportError> {
            self.state.controls.lock().push(control);
            Ok(())
        }

        fn close(&self) {
            self.state.closed.store(true, Ordering::Release);
        }
    }

    struct MockDesktopProvider {
        state: Arc<MockDesktopState>,
        framebuffer: Arc<DesktopFramebuffer>,
    }

    impl DesktopSessionProvider for MockDesktopProvider {
        fn scheme(&self) -> &'static str {
            "mock-desktop"
        }

        fn create_desktop_session(
            &self,
            session_id: SessionId,
            target: &SessionTarget,
        ) -> Result<Box<dyn DesktopSession>, TransportError> {
            Ok(Box::new(MockDesktopSession {
                session_id,
                target: target.clone(),
                state: Arc::clone(&self.state),
                framebuffer: Arc::clone(&self.framebuffer),
            }))
        }
    }

    struct MockDesktopPlugin {
        manifest: PluginManifest,
        state: Arc<MockDesktopState>,
        framebuffer: Arc<DesktopFramebuffer>,
    }

    impl PawshPlugin for MockDesktopPlugin {
        fn manifest(&self) -> PluginManifest {
            self.manifest.clone()
        }

        fn init(&mut self, _ctx: &mut PluginInitContext<'_>) -> Result<(), PluginError> {
            Ok(())
        }

        fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> Result<(), PluginError> {
            ctx.register_desktop_provider(Arc::new(MockDesktopProvider {
                state: Arc::clone(&self.state),
                framebuffer: Arc::clone(&self.framebuffer),
            }))?;
            Ok(())
        }

        fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> Result<(), PluginError> {
            Ok(())
        }
    }

    #[test]
    fn desktop_provider_lifecycle_session_manager_and_purge_work_end_to_end() {
        let state = Arc::new(MockDesktopState::new());
        let fb = Arc::new(DesktopFramebuffer::new(320, 240));
        let manifest = PluginManifest {
            id: PluginId::new("test.mock_desktop"),
            name: "Mock Desktop",
            version: "1.0.0",
            description: "Test mock graphical desktop provider",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: PluginCapabilities::TRANSPORT,
            optional_dependencies: &[],
            enabled_by_default: true,
        };

        let mut host = PluginHost::new();
        host.register(Box::new(MockDesktopPlugin {
            manifest,
            state: Arc::clone(&state),
            framebuffer: Arc::clone(&fb),
        }))
        .expect("register mock desktop plugin");
        host.activate_configured(&PluginsConfig::default(), std::path::Path::new("."));
        assert!(host.desktop_provider("mock-desktop").is_some());

        let (mut mgr, mut control_rx) = SessionManager::new().expect("create session manager");
        let sid = SessionId::new();
        let target = SessionTarget::custom("mock-desktop", "Lab Desktop", &serde_json::json!({}))
            .expect("create target");
        let notify = Arc::new(Notify::new());
        let (session, spawned_fb) = mgr
            .spawn_desktop_session(sid, &target, DesktopSize::default(), &host, notify)
            .expect("spawn desktop session");
        assert!(mgr.is_desktop_session(sid));
        assert!(mgr.get_desktop(sid).is_some());

        // Control event pump forwards StateChanged(Connected) cleanly.
        let (ev_sid, ev) = mgr
            .runtime()
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(2), control_rx.recv()).await
            })
            .expect("control event before timeout")
            .expect("control event present");
        assert_eq!(ev_sid, sid);
        assert!(matches!(
            ev,
            SessionControlEvent::StateChanged(ConnectionState::Connected)
        ));

        // Live settings & transport control route cleanly to the active desktop session.
        let live = DesktopLiveSettings {
            target_fps: 30,
            quality_preset: DesktopQualityPreset::LowBandwidth,
            ..DesktopLiveSettings::default()
        };
        mgr.update_desktop_live_settings(sid, live)
            .expect("update desktop live settings");
        assert_eq!(state.live_updates.lock().len(), 1);
        assert_eq!(state.live_updates.lock()[0].target_fps, 30);

        mgr.send_control(
            sid,
            TransportControl::new("auth.reply", serde_json::json!({})),
        )
        .expect("send desktop transport control");
        assert_eq!(state.controls.lock().len(), 1);
        assert_eq!(state.controls.lock()[0].kind, "auth.reply");

        // Framebuffer commit updates generation.
        let mut back = DesktopBackBuffer::new(320, 240);
        back.fill_rect(DesktopRect::new(0, 0, 16, 16), [0x10, 0x20, 0x30, 0xFF]);
        let next_gen = spawned_fb.commit_from_back(&back);
        assert_eq!(next_gen, 1);
        assert_eq!(session.session_id(), sid);

        // Closing session marks underlying DesktopSession closed.
        mgr.close_session(sid);
        assert!(!mgr.is_desktop_session(sid));
        assert!(state.closed.load(Ordering::Acquire));

        // Deactivating plugin auto-purges its DesktopSessionProvider.
        host.deactivate_plugin(&PluginId::new("test.mock_desktop"))
            .expect("deactivate mock desktop plugin");
        assert!(host.desktop_provider("mock-desktop").is_none());
    }

    #[gpui_kit::test]
    fn desktop_pane_view_renders_tiles_routes_live_settings_and_releases_gpu_resources(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        crate::i18n::ensure_app_i18n_registered();
        let state = Arc::new(MockDesktopState::new());
        let fb = Arc::new(DesktopFramebuffer::new(640, 480));
        let mut back = DesktopBackBuffer::new(640, 480);
        back.fill_rect(DesktopRect::full(640, 480), [0x22, 0x44, 0x66, 0xFF]);
        fb.commit_from_back(&back);

        let sid = SessionId::new();
        let pid = PaneId::new();
        let target = SessionTarget::custom("mock-desktop", "Test Host", &serde_json::json!({}))
            .expect("create target");
        let session: Arc<dyn DesktopSession> = Arc::new(MockDesktopSession {
            session_id: sid,
            target: target.clone(),
            state: Arc::clone(&state),
            framebuffer: Arc::clone(&fb),
        });

        let sink = pawsh_ui::host_action_sink(|_, _, _| {});
        let theme = ResolvedTheme::core_default();
        let win = cx.add_window(|_window, cx| {
            let mut pane = DesktopPaneView::new(
                pid,
                sid,
                target.clone(),
                theme,
                MotionPolicy::instant(),
                true,
                true,
                sink,
            );
            pane.set_connection_state(ConnectionState::Connected, cx);
            pane.bind_session(session, Arc::clone(&fb), Arc::new(Notify::new()), cx);
            pane
        });
        cx.run_until_parked();

        win.update(cx, |pane, window, cx| {
            assert_eq!(pane.framebuffer_dimensions(), (640, 480));
            assert!(pane.tile_cache.borrow().has_frame());

            // Live settings update propagates to DesktopSession, releases held keys, and view-only gates input.
            let mut next = pane.live_settings().clone();
            next.view_only = true;
            next.clipboard_mode = DesktopClipboardMode::Bidirectional;
            pane.apply_live_settings(next, cx);
            assert!(pane.live_settings().view_only);
            pane.send_committed_text("blocked");
            assert_eq!(
                state.inputs.lock().as_slice(),
                &[DesktopInputEvent::ReleaseAllKeys]
            );
            state.inputs.lock().clear();

            // Re-enabling input routes committed text and paste cleanly.
            let mut active = pane.live_settings().clone();
            active.view_only = false;
            pane.apply_live_settings(active, cx);
            pane.send_committed_text("你好");
            assert_eq!(
                state.inputs.lock().as_slice(),
                &[DesktopInputEvent::UnicodeText("你好".to_string())]
            );
            pane.handle_host_paste("clipboard payload".to_string());
            assert_eq!(state.clipboards.lock().as_slice(), ["clipboard payload"]);

            // Visibility gating pauses framebuffer + session.
            pane.set_focus_and_visibility(false, false, cx);
            assert!(!fb.is_visible());
            assert!(!state.visible.load(Ordering::Acquire));
            pane.set_focus_and_visibility(true, true, cx);
            assert!(fb.is_visible());
            assert!(state.visible.load(Ordering::Acquire));

            // Drawer open/dismiss roundtrip.
            pane.set_settings_drawer_open(true, cx);
            assert!(pane.is_settings_drawer_open());
            assert!(pane.dismiss_popups(cx));
            assert!(!pane.is_settings_drawer_open());

            // GPU texture cleanup releases all cached tiles without panic.
            pane.release_gpu_resources(window, cx);
            assert!(!pane.tile_cache.borrow().has_frame());
        })
        .expect("verify desktop pane interactions");
    }
}
