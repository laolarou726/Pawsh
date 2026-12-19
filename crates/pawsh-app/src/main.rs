pub mod assets;
pub mod chrome;
pub mod icons;
pub mod motion;
pub mod session_manager;
pub mod settings;
pub mod ssh_ui;
pub mod state;
pub mod terminal_canvas;
pub mod theme_runtime;
pub mod window_effects;

use crate::assets::PawshAssets;
use crate::chrome::{
    ChromeAction, SplitLayoutProps, StatusBarProps, TitlebarProps, chrome_handler,
    pane_metadata_from_sessions, render_split_layout, render_workspace_status_bar,
    render_workspace_titlebar,
};
use crate::motion::{
    AnimatedPresence, DURATION_MODAL, DURATION_PANEL, animate_fade_in, cursor_opacity,
};
use crate::session_manager::SessionManager;
use crate::settings::{
    SETTINGS_PANEL_WIDTH, SettingsAction, SettingsInputFocus, SettingsTab, StatusPopover,
    render_acrylic_popover, render_settings_panel, render_theme_popover,
};
use crate::ssh_ui::{
    QuickCommand, SidebarProps, SshUiAction, render_auth_modal, render_host_editor_modal,
    render_host_key_modal, render_quick_connect_modal, render_ssh_sidebar, ssh_ui_handler,
};
use crate::state::{ActiveModal, LaunchOptions, PawshState, SessionViewState, WorkspaceTab};
use crate::terminal_canvas::{
    CellMetrics, TerminalCanvas, keystroke_to_terminal_input, measure_chain_cell_metrics,
    pixel_to_cell,
};
use crate::theme_runtime::ResolvedTheme;
use gpui::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, QuitMode, Render, ScrollDelta,
    ScrollEvent, Styled, Task, TouchPhase, Window, actions, canvas, div, point, px, size,
};
use pawsh_config::{BackdropMode, SshHostConfig};
use pawsh_core::{
    AuthPromptKind, AuthResponse, ConnectionState, ConnectionTarget, HostKeyDecision,
    MouseButton as TermMouseButton, MouseEventKind, PaneId, SessionEvent, SessionId,
    SplitDirection, SshAuthMethod, SshProfile, SshProfileSource, TabId, TerminalInputEvent,
    TerminalModeFlags, TerminalSize,
};
use pawsh_ssh::SshConfigLoader;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Debounce delay before forwarding interactive window/pane resizes to PTY (`SIGWINCH`),
/// eliminating multi-frame prompt-staircase storms during drags and sidebar transitions.
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(85);

/// Per-pane fractional trackpad scroll accumulator converting smooth `ScrollDelta::Pixels`
/// events into crisp whole-line scrollback steps without dropping slow swipes or jumping.
#[derive(Clone, Debug, Default)]
struct ScrollAccumulator {
    remainder_px: f32,
    last_event: Option<Instant>,
}

impl ScrollAccumulator {
    fn consume(
        &mut self,
        delta: ScrollDelta,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
    ) -> i32 {
        let idle_reset = self
            .last_event
            .is_some_and(|prev| now.saturating_duration_since(prev) > Duration::from_millis(250));
        if matches!(phase, TouchPhase::Started) || idle_reset {
            self.remainder_px = 0.0;
        }
        self.last_event = Some(now);

        match delta {
            ScrollDelta::Lines(p) => {
                self.remainder_px = 0.0;
                if p.y.abs() < f32::EPSILON {
                    return 0;
                }
                let scaled = (p.y * 3.0).round() as i32;
                if scaled == 0 {
                    p.y.signum() as i32
                } else {
                    scaled
                }
            }
            ScrollDelta::Pixels(p) => {
                let py: f32 = p.y.into();
                if py.abs() < f32::EPSILON {
                    return 0;
                }
                // Clear stale remainder immediately on direction reversal so scroll feels crisp.
                if (py > 0.0 && self.remainder_px < 0.0) || (py < 0.0 && self.remainder_px > 0.0) {
                    self.remainder_px = 0.0;
                }
                self.remainder_px += py;
                let step = line_height.max(12.0);
                let lines = (self.remainder_px / step).trunc() as i32;
                if lines != 0 {
                    self.remainder_px -= lines as f32 * step;
                }
                lines
            }
        }
    }
}

actions!(
    pawsh,
    [
        Quit,
        NewLocalTab,
        ClosePane,
        CloseTab,
        NextTab,
        PrevTab,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        SplitRight,
        SplitDown,
        TogglePaneZoom,
        ToggleQuickConnect,
        ToggleSidebar,
        NewSshHost,
        ReconnectSession,
        ToggleSettings,
        ToggleThemeSwitcher,
        CycleBackdropMode,
        FontZoomIn,
        FontZoomOut,
        FontZoomReset,
        CopySelection,
        PasteClipboard,
        ClearScrollback,
        ScrollPageUp,
        ScrollPageDown,
        ScrollToBottom,
    ]
);

/// Root GPUI view owning workspace state, live PTY/SSH sessions, chrome, overlays, and input routing.
pub struct PawshApp {
    pub state: PawshState,
    pub sessions: SessionManager,
    pub focus_handle: FocusHandle,
    pane_bounds: HashMap<PaneId, Rc<Cell<Bounds<Pixels>>>>,
    scroll_accumulators: HashMap<PaneId, ScrollAccumulator>,
    initial_layout_done: HashSet<SessionId>,
    pending_resize_tasks: HashMap<SessionId, (TerminalSize, Task<()>)>,
    dragging_selection: Option<PaneId>,
    cursor_phase_start: Instant,
    sidebar_motion: AnimatedPresence,
    settings_motion: AnimatedPresence,
    save_debounce_task: Option<Task<()>>,
    _blink_task: Task<()>,
}

impl PawshApp {
    pub fn new(launch_opts: LaunchOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = PawshState::bootstrap_with_options(&launch_opts);
        let active_theme = state.themes.get_or_default(&state.config.active_theme);
        window_effects::apply_window_effects_with_theme(
            window,
            &state.config.acrylic,
            active_theme.is_light,
        );

        let sessions = SessionManager::new().expect("failed to initialize Pawsh Tokio runtime");
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // Smooth sine-breathing cursor animation ticker (~30fps only while cursor_blink is enabled).
        let blink_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        if app.state.config.terminal.cursor_blink && !cx.reduce_motion() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        });

        let sidebar_motion = AnimatedPresence::new(state.sidebar_open, DURATION_PANEL);
        let settings_motion = AnimatedPresence::new(
            matches!(state.active_modal, ActiveModal::Settings),
            DURATION_PANEL,
        );

        let mut app = Self {
            state,
            sessions,
            focus_handle,
            pane_bounds: HashMap::new(),
            scroll_accumulators: HashMap::new(),
            initial_layout_done: HashSet::new(),
            pending_resize_tasks: HashMap::new(),
            dragging_selection: None,
            cursor_phase_start: Instant::now(),
            sidebar_motion,
            settings_motion,
            save_debounce_task: None,
            _blink_task: blink_task,
        };

        // Immediately start the initial local shell session so the window opens live.
        if let Some((_, initial_session_id)) = app.state.active_pane_and_session()
            && let Some(sess) = app.state.sessions.get(&initial_session_id)
        {
            let target = sess.target.clone();
            let initial_size = sess.snapshot.size;
            app.start_session_transport(initial_session_id, target, initial_size, cx);

            if let Some(cmd) = launch_opts.initial_command {
                let cmd_bytes = format!("{cmd}\r").into_bytes();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(220))
                        .await;
                    let _ = this.update(cx, |app, _cx| {
                        app.sessions.write_bytes(initial_session_id, cmd_bytes);
                    });
                })
                .detach();
            }
        }

        app
    }

    /// Schedules a PTY/engine resize safely:
    /// - Never fires intermediate resizes while the sidebar glide animation is running.
    /// - Applies the very first layout for a freshly spawned session immediately (0ms).
    /// - Debounces subsequent live resizes (~85ms) so dragging window edges, toggling the
    ///   sidebar, or rapid font zooming emits ONE clean `SIGWINCH` instead of a prompt storm.
    fn schedule_session_resize(
        &mut self,
        session_id: SessionId,
        measured: TerminalSize,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_motion.is_animating() {
            self.pending_resize_tasks.remove(&session_id);
            return;
        }

        let Some(current_size) = self.state.sessions.get(&session_id).map(|s| s.snapshot.size)
        else {
            self.pending_resize_tasks.remove(&session_id);
            return;
        };

        if measured == current_size {
            self.pending_resize_tasks.remove(&session_id);
            return;
        }

        if !self.initial_layout_done.contains(&session_id) {
            self.initial_layout_done.insert(session_id);
            self.pending_resize_tasks.remove(&session_id);
            self.apply_session_resize_now(session_id, measured, cx);
            return;
        }

        // Preserve an in-flight debounce timer targeting this exact size so the 33ms
        // cursor ticker never starves the resize.
        if self
            .pending_resize_tasks
            .get(&session_id)
            .is_some_and(|(target, _)| *target == measured)
        {
            return;
        }

        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESIZE_DEBOUNCE).await;
            let _ = this.update(cx, |app, cx| {
                app.commit_pending_resize(session_id, measured, cx);
            });
        });
        self.pending_resize_tasks
            .insert(session_id, (measured, task));
    }

    fn commit_pending_resize(
        &mut self,
        session_id: SessionId,
        measured: TerminalSize,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_motion.is_animating() {
            return;
        }
        let matches_pending = self
            .pending_resize_tasks
            .get(&session_id)
            .is_some_and(|(target, _)| *target == measured);
        if !matches_pending {
            return;
        }
        self.pending_resize_tasks.remove(&session_id);
        self.apply_session_resize_now(session_id, measured, cx);
    }

    fn apply_session_resize_now(
        &mut self,
        session_id: SessionId,
        measured: TerminalSize,
        cx: &mut Context<Self>,
    ) {
        if let Some(snap) = self.sessions.resize_session(session_id, measured)
            && let Some(view) = self.state.sessions.get_mut(&session_id)
        {
            view.snapshot = snap;
            cx.notify();
        }
    }

    fn resolved_theme(&self) -> ResolvedTheme {
        let theme = self.state.themes.get_or_default(&self.state.config.active_theme);
        ResolvedTheme::resolve(&theme, &self.state.config.acrylic)
    }

    fn schedule_debounced_save(&mut self, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();
        let themes = self.state.themes.clone();

        let task = cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = store.save_config(&config) {
                        tracing::warn!(%err, "failed to save Pawsh config.toml");
                    }
                    if let Err(err) = store.save_theme_registry(&themes) {
                        tracing::warn!(%err, "failed to save custom themes");
                    }
                })
                .await;
        });
        self.save_debounce_task = Some(task);
    }

    /// Starts the transport for `session_id` and spawns a coalescing GPUI async event pump.
    fn start_session_transport(
        &mut self,
        session_id: SessionId,
        target: ConnectionTarget,
        initial_size: TerminalSize,
        cx: &mut Context<Self>,
    ) {
        let scrollback = self.state.config.terminal.scrollback_lines;
        let spawned = self
            .sessions
            .spawn_session(session_id, target, initial_size, scrollback);

        let (live, mut event_rx) = match spawned {
            Ok(pair) => pair,
            Err(err) => {
                if let Some(view) = self.state.sessions.get_mut(&session_id) {
                    view.connection_state = ConnectionState::Failed {
                        error: err.to_string(),
                    };
                }
                cx.notify();
                return;
            }
        };

        let runtime = self.sessions.runtime().clone();

        cx.spawn(async move |this, cx| {
            loop {
                // Wait for the next event without blocking or polling; Tokio's unbounded
                // receiver uses pure atomic wakers independent of the Tokio reactor.
                let first = std::future::poll_fn(|wcx| event_rx.poll_recv(wcx)).await;
                let Some(first_event) = first else {
                    let _ = this.update(cx, |app, cx| {
                        if let Some(view) = app.state.sessions.get_mut(&session_id)
                            && matches!(
                                view.connection_state,
                                ConnectionState::Connected
                                    | ConnectionState::Connecting
                                    | ConnectionState::Authenticating
                            )
                        {
                            view.connection_state = ConnectionState::Disconnected { reason: None };
                        }
                        cx.notify();
                    });
                    break;
                };

                // Coalesce bursty output chunks arriving in the same wakeup window.
                let mut events = vec![first_event];
                while let Ok(ev) = event_rx.try_recv() {
                    events.push(ev);
                    if events.len() >= 128 {
                        break;
                    }
                }

                let mut had_output = false;
                let mut non_output_events = Vec::new();
                let mut pty_writes = Vec::new();
                let mut osc_title: Option<String> = None;
                let mut osc_clipboard: Option<String> = None;
                let mut updated_snapshot = None;

                {
                    let mut engine = live.engine.lock();
                    for ev in events {
                        match ev {
                            SessionEvent::Output(bytes) => {
                                engine.process_bytes(&bytes);
                                had_output = true;
                            }
                            other => non_output_events.push(other),
                        }
                    }

                    if had_output {
                        pty_writes = engine.take_pty_writes();
                        if let Some(Some(t)) = engine.take_title_change() {
                            osc_title = Some(t);
                        }
                        osc_clipboard = engine.take_clipboard_store();
                        updated_snapshot = Some(engine.snapshot());
                    }
                }

                // Forward DSR / DA responses generated by VT parsing back to PTY/SSH.
                if !pty_writes.is_empty() {
                    let transport = live.transport.clone();
                    runtime.spawn(async move {
                        for reply in pty_writes {
                            let _ = transport.write(&reply).await;
                        }
                    });
                }

                let still_alive = this
                    .update(cx, |app, cx| {
                        if let Some(clip) = osc_clipboard {
                            cx.write_to_clipboard(ClipboardItem::new_string(clip));
                        }

                        if let Some(snap) = updated_snapshot
                            && let Some(view) = app.state.sessions.get_mut(&session_id)
                        {
                            view.snapshot = snap;
                        }

                        if let Some(title) = osc_title {
                            app.apply_session_title(session_id, title);
                        }

                        for ev in non_output_events {
                            match ev {
                                SessionEvent::StateChanged(st) => {
                                    if let Some(view) = app.state.sessions.get_mut(&session_id) {
                                        view.connection_state = st;
                                    }
                                }
                                SessionEvent::TitleChanged(title) => {
                                    app.apply_session_title(session_id, title);
                                }
                                SessionEvent::HostKeyChallenge(prompt) => {
                                    app.state.ssh_ui.open_host_key_prompt(prompt.request_id);
                                    app.state.active_modal = ActiveModal::HostKeyPrompt(prompt);
                                }
                                SessionEvent::AuthChallenge(prompt) => {
                                    let echo = matches!(
                                        &prompt.kind,
                                        AuthPromptKind::KeyboardInteractive { echo: true, .. }
                                    );
                                    app.state.ssh_ui.open_auth_prompt(prompt.request_id, echo);
                                    app.state.active_modal = ActiveModal::AuthPrompt(prompt);
                                }
                                SessionEvent::Exited { code } => {
                                    if let Some(view) = app.state.sessions.get_mut(&session_id) {
                                        let reason = code
                                            .filter(|&c| c != 0)
                                            .map(|c| format!("exit {c}"));
                                        view.connection_state =
                                            ConnectionState::Disconnected { reason };
                                    }
                                }
                                SessionEvent::Error(msg) => {
                                    if let Some(view) = app.state.sessions.get_mut(&session_id)
                                        && !matches!(
                                            view.connection_state,
                                            ConnectionState::Connected
                                        )
                                    {
                                        view.connection_state =
                                            ConnectionState::Failed { error: msg };
                                    }
                                }
                                SessionEvent::Bell | SessionEvent::Output(_) => {}
                            }
                        }

                        cx.notify();
                    })
                    .is_ok();

                if !still_alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_session_title(&mut self, session_id: SessionId, title: String) {
        if title.trim().is_empty() {
            return;
        }
        if let Some(view) = self.state.sessions.get_mut(&session_id) {
            view.title = title.clone();
        }
        for tab in &mut self.state.tabs {
            if tab.layout.session_for_pane(tab.focused_pane) == Some(session_id) {
                tab.title = title.clone();
            }
        }
    }

    fn open_new_tab(&mut self, target: ConnectionTarget, cx: &mut Context<Self>) {
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let initial_size = self
            .state
            .active_session()
            .map(|s| s.snapshot.size)
            .unwrap_or_default();

        let label = target.display_label();
        let view = SessionViewState::new(session_id, target.clone(), initial_size);
        let tab = WorkspaceTab::single_pane(label, pane_id, session_id);
        let tab_id = tab.id;

        self.state.sessions.insert(session_id, view);
        self.state.tabs.push(tab);
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.ssh_ui.focused_input = None;
        self.state.settings_ui.input_focus = SettingsInputFocus::None;

        self.start_session_transport(session_id, target, initial_size, cx);
        cx.notify();
    }

    fn split_pane_with_target(
        &mut self,
        target_pane: PaneId,
        direction: SplitDirection,
        target: ConnectionTarget,
        cx: &mut Context<Self>,
    ) {
        let session_id = SessionId::new();
        let new_pane = PaneId::new();
        let initial_size = TerminalSize::new(80, 24);
        let view = SessionViewState::new(session_id, target.clone(), initial_size);

        let mut split_ok = false;
        for tab in &mut self.state.tabs {
            if tab
                .layout
                .split_pane(target_pane, direction, new_pane, session_id)
            {
                tab.focused_pane = new_pane;
                self.state.active_tab = tab.id;
                split_ok = true;
                break;
            }
        }

        if split_ok {
            self.state.sessions.insert(session_id, view);
            self.state.zoomed_pane = None;
            self.state.ssh_ui.focused_input = None;
            self.start_session_transport(session_id, target, initial_size, cx);
            cx.notify();
        }
    }

    fn close_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pos) = self.state.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let removed = self.state.tabs.remove(pos);
        for pane_id in removed.layout.pane_ids() {
            if let Some(sid) = removed.layout.session_for_pane(pane_id) {
                self.sessions.close_session(sid);
                self.state.sessions.remove(&sid);
                self.initial_layout_done.remove(&sid);
                self.pending_resize_tasks.remove(&sid);
            }
            self.pane_bounds.remove(&pane_id);
            self.scroll_accumulators.remove(&pane_id);
        }
        if self.state.zoomed_pane.is_some_and(|zp| removed.layout.contains_pane(zp)) {
            self.state.zoomed_pane = None;
        }

        if self.state.tabs.is_empty() {
            window.remove_window();
            return;
        }

        if self.state.active_tab == tab_id {
            let next_idx = pos.min(self.state.tabs.len() - 1);
            self.state.active_tab = self.state.tabs[next_idx].id;
        }
        cx.notify();
    }

    fn close_pane_by_id(&mut self, pane_id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_idx) = self
            .state
            .tabs
            .iter()
            .position(|t| t.layout.contains_pane(pane_id))
        else {
            return;
        };

        let tab_id = self.state.tabs[tab_idx].id;
        if let Some(sid) = self.state.tabs[tab_idx].layout.session_for_pane(pane_id) {
            self.sessions.close_session(sid);
            self.state.sessions.remove(&sid);
            self.initial_layout_done.remove(&sid);
            self.pending_resize_tasks.remove(&sid);
        }
        self.pane_bounds.remove(&pane_id);
        self.scroll_accumulators.remove(&pane_id);
        if self.state.zoomed_pane == Some(pane_id) {
            self.state.zoomed_pane = None;
        }

        let current_layout = self.state.tabs[tab_idx].layout.clone();
        match current_layout.remove_pane(pane_id) {
            Some(Some(new_layout)) => {
                let fallback_pane = new_layout.pane_ids().into_iter().next();
                self.state.tabs[tab_idx].layout = new_layout;
                if self.state.tabs[tab_idx].focused_pane == pane_id
                    && let Some(next_pane) = fallback_pane
                {
                    self.state.tabs[tab_idx].focused_pane = next_pane;
                }
                cx.notify();
            }
            Some(None) => {
                self.close_tab_by_id(tab_id, window, cx);
            }
            None => {}
        }
    }

    fn reconnect_active_session(&mut self, cx: &mut Context<Self>) {
        let Some((_, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(view) = self.state.sessions.get_mut(&session_id) else {
            return;
        };
        let target = view.target.clone();
        let size = view.snapshot.size;
        view.connection_state = ConnectionState::Connecting;

        self.sessions.close_session(session_id);
        self.pending_resize_tasks.remove(&session_id);
        self.start_session_transport(session_id, target, size, cx);
        cx.notify();
    }

    fn select_tab_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.state.tabs.is_empty() {
            return;
        }
        let target_idx = if index >= self.state.tabs.len() {
            self.state.tabs.len() - 1
        } else {
            index
        };
        self.state.active_tab = self.state.tabs[target_idx].id;
        self.state.zoomed_pane = None;
        cx.notify();
    }

    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let len = self.state.tabs.len();
        if len <= 1 {
            return;
        }
        let cur = self
            .state
            .tabs
            .iter()
            .position(|t| t.id == self.state.active_tab)
            .unwrap_or(0);
        let next = if forward {
            (cur + 1) % len
        } else if cur == 0 {
            len - 1
        } else {
            cur - 1
        };
        self.state.active_tab = self.state.tabs[next].id;
        self.state.zoomed_pane = None;
        cx.notify();
    }

    fn cycle_backdrop_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next_mode = self.state.config.acrylic.backdrop_mode.cycle();
        self.state.config.acrylic.backdrop_mode = next_mode;
        let is_light = self
            .state
            .themes
            .get_or_default(&self.state.config.active_theme)
            .is_light;
        window_effects::apply_window_effects_with_theme(
            window,
            &self.state.config.acrylic,
            is_light,
        );
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.state.config.terminal.font_size + delta).clamp(9.0, 32.0);
        self.state.config.terminal.font_size = (next * 2.0).round() / 2.0;
        cx.notify();
    }

    fn dismiss_active_modal(&mut self, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.state.active_modal, ActiveModal::None) {
            ActiveModal::HostKeyPrompt(prompt) => {
                let _ = self.sessions.respond_host_key(
                    prompt.session_id,
                    prompt.request_id,
                    HostKeyDecision::Reject,
                );
            }
            ActiveModal::AuthPrompt(prompt) => {
                let _ = self.sessions.respond_auth(
                    prompt.session_id,
                    prompt.request_id,
                    AuthResponse::Cancel,
                );
            }
            _ => {}
        }
        self.state.ssh_ui.close_modal();
        self.state.settings_ui.input_focus = SettingsInputFocus::None;
        cx.notify();
    }

    fn handle_chrome_action(
        &mut self,
        action: ChromeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChromeAction::SelectTab(tab_id) => {
                if self.state.tabs.iter().any(|t| t.id == tab_id) {
                    self.state.active_tab = tab_id;
                    self.state.zoomed_pane = None;
                    cx.notify();
                }
            }
            ChromeAction::CloseTab(tab_id) => self.close_tab_by_id(tab_id, window, cx),
            ChromeAction::NewLocalTab => {
                let target = PawshState::default_local_target(&self.state.config);
                self.open_new_tab(target, cx);
            }
            ChromeAction::OpenQuickConnect => {
                self.state.settings_ui.active_popover = StatusPopover::None;
                if matches!(self.state.active_modal, ActiveModal::QuickConnect) {
                    self.dismiss_active_modal(cx);
                } else {
                    self.state.ssh_ui.open_quick_connect();
                    self.state.active_modal = ActiveModal::QuickConnect;
                    cx.notify();
                }
            }
            ChromeAction::ToggleSidebar => {
                self.state.sidebar_open = !self.state.sidebar_open;
                self.state.config.sidebar_open = self.state.sidebar_open;
                self.schedule_debounced_save(cx);
                cx.notify();
            }
            ChromeAction::SplitActive(direction) => {
                if let Some((pane_id, _)) = self.state.active_pane_and_session() {
                    let target = PawshState::default_local_target(&self.state.config);
                    self.split_pane_with_target(pane_id, direction, target, cx);
                }
            }
            ChromeAction::SplitPane(pane_id, direction) => {
                let target = PawshState::default_local_target(&self.state.config);
                self.split_pane_with_target(pane_id, direction, target, cx);
            }
            ChromeAction::FocusPane(pane_id) => {
                for tab in &mut self.state.tabs {
                    if tab.layout.contains_pane(pane_id) {
                        tab.focused_pane = pane_id;
                        self.state.active_tab = tab.id;
                        break;
                    }
                }
                self.state.ssh_ui.focused_input = None;
                self.state.settings_ui.input_focus = SettingsInputFocus::None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
            ChromeAction::ClosePane(pane_id) => self.close_pane_by_id(pane_id, window, cx),
            ChromeAction::ToggleZoomPane(pane_id) => {
                if self.state.zoomed_pane == Some(pane_id) {
                    self.state.zoomed_pane = None;
                } else {
                    self.state.zoomed_pane = Some(pane_id);
                }
                cx.notify();
            }
            ChromeAction::ToggleSettings => {
                self.state.settings_ui.active_popover = StatusPopover::None;
                if matches!(self.state.active_modal, ActiveModal::Settings) {
                    self.state.active_modal = ActiveModal::None;
                    self.state.settings_ui.input_focus = SettingsInputFocus::None;
                } else {
                    let theme = self
                        .state
                        .themes
                        .get_or_default(&self.state.config.active_theme);
                    self.state.settings_ui.sync_selected_slot(&theme, true);
                    self.state.settings_ui.font_input.clear();
                    self.state.active_modal = ActiveModal::Settings;
                }
                cx.notify();
            }
            ChromeAction::ToggleThemePopover => {
                self.state.settings_ui.active_popover =
                    if self.state.settings_ui.active_popover == StatusPopover::ThemeSwitcher {
                        StatusPopover::None
                    } else {
                        StatusPopover::ThemeSwitcher
                    };
                cx.notify();
            }
            ChromeAction::ToggleAcrylicPopover => {
                self.state.settings_ui.active_popover =
                    if self.state.settings_ui.active_popover == StatusPopover::AcrylicQuick {
                        StatusPopover::None
                    } else {
                        StatusPopover::AcrylicQuick
                    };
                cx.notify();
            }
            ChromeAction::ReconnectActive => self.reconnect_active_session(cx),
            ChromeAction::ResetFontZoom => {
                self.state.config.terminal.font_size = self.state.base_font_size;
                cx.notify();
            }
            ChromeAction::WindowMinimize => window.minimize_window(),
            ChromeAction::WindowMaximize => window.zoom_window(),
            ChromeAction::WindowClose => window.remove_window(),
        }
    }

    fn handle_ssh_action(
        &mut self,
        action: SshUiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.ssh_ui.apply_action(&action);

        match action {
            SshUiAction::ConnectProfile(profile) => {
                self.state.active_modal = ActiveModal::None;
                self.open_new_tab(ConnectionTarget::Ssh(profile), cx);
            }
            SshUiAction::ConnectProfileInSplit(profile) => {
                self.state.active_modal = ActiveModal::None;
                if let Some((pane_id, _)) = self.state.active_pane_and_session() {
                    self.split_pane_with_target(
                        pane_id,
                        SplitDirection::Horizontal,
                        ConnectionTarget::Ssh(profile),
                        cx,
                    );
                } else {
                    self.open_new_tab(ConnectionTarget::Ssh(profile), cx);
                }
            }
            SshUiAction::ConnectQuickTarget(raw) => {
                self.state.active_modal = ActiveModal::None;
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    self.open_new_tab(ConnectionTarget::Ssh(profile), cx);
                }
            }
            SshUiAction::OpenNewHostModal => {
                self.state.active_modal = ActiveModal::HostEditor {
                    editing_profile_id: None,
                };
                cx.notify();
            }
            SshUiAction::OpenEditHostModal(profile) => {
                let editing_id = if profile.source == SshProfileSource::UserSaved {
                    Some(profile.id.0.clone())
                } else {
                    None
                };
                self.state.active_modal = ActiveModal::HostEditor {
                    editing_profile_id: editing_id,
                };
                cx.notify();
            }
            SshUiAction::SaveHostDraft(profile) => {
                let cfg = SshHostConfig::from(&profile);
                if let Some(existing) = self
                    .state
                    .config
                    .ssh_hosts
                    .iter_mut()
                    .find(|h| h.id == cfg.id)
                {
                    *existing = cfg;
                } else {
                    self.state.config.ssh_hosts.push(cfg);
                }
                self.state.active_modal = ActiveModal::None;
                self.schedule_debounced_save(cx);
                cx.notify();
            }
            SshUiAction::DeleteProfile(profile_id) => {
                self.state
                    .config
                    .ssh_hosts
                    .retain(|h| h.id.0 != profile_id);
                if matches!(self.state.active_modal, ActiveModal::HostEditor { .. }) {
                    self.state.active_modal = ActiveModal::None;
                }
                self.schedule_debounced_save(cx);
                cx.notify();
            }
            SshUiAction::ToggleProfileFavorite(profile_id) => {
                if let Some(host) = self
                    .state
                    .config
                    .ssh_hosts
                    .iter_mut()
                    .find(|h| h.id.0 == profile_id)
                {
                    host.favorite = !host.favorite;
                    self.schedule_debounced_save(cx);
                }
                cx.notify();
            }
            SshUiAction::ReloadSshConfig => {
                self.state.imported_ssh_profiles =
                    SshConfigLoader::load_default().unwrap_or_default();
                cx.notify();
            }
            SshUiAction::CancelModal => self.dismiss_active_modal(cx),
            SshUiAction::SubmitHostKeyDecision {
                prompt_id,
                decision,
            } => {
                let session_id = match &self.state.active_modal {
                    ActiveModal::HostKeyPrompt(p) if p.request_id == prompt_id => {
                        Some(p.session_id)
                    }
                    _ => None,
                };
                self.state.active_modal = ActiveModal::None;
                if let Some(sid) = session_id {
                    let _ = self.sessions.respond_host_key(sid, prompt_id, decision);
                }
                cx.notify();
            }
            SshUiAction::SubmitAuthResponse { prompt_id, secret } => {
                let session_id = match &self.state.active_modal {
                    ActiveModal::AuthPrompt(p) if p.request_id == prompt_id => Some(p.session_id),
                    _ => None,
                };
                self.state.active_modal = ActiveModal::None;
                if let Some(sid) = session_id {
                    let _ = self
                        .sessions
                        .respond_auth(sid, prompt_id, AuthResponse::Submit(secret));
                }
                cx.notify();
            }
            SshUiAction::CancelAuthPrompt { prompt_id } => {
                let session_id = match &self.state.active_modal {
                    ActiveModal::AuthPrompt(p) if p.request_id == prompt_id => Some(p.session_id),
                    _ => None,
                };
                self.state.active_modal = ActiveModal::None;
                if let Some(sid) = session_id {
                    let _ = self
                        .sessions
                        .respond_auth(sid, prompt_id, AuthResponse::Cancel);
                }
                cx.notify();
            }
            SshUiAction::FocusSession { tab_id, pane_id } => {
                if let Some(tab) = self.state.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.focused_pane = pane_id;
                    self.state.active_tab = tab_id;
                    self.state.zoomed_pane = None;
                }
                self.state.ssh_ui.focused_input = None;
                self.focus_handle.focus(window, cx);
                cx.notify();
            }
            SshUiAction::CloseSession { pane_id } => self.close_pane_by_id(pane_id, window, cx),
            SshUiAction::CopyFingerprint(fp) => {
                cx.write_to_clipboard(ClipboardItem::new_string(fp));
                cx.notify();
            }
            SshUiAction::ExecuteQuickCommand(cmd) => {
                self.state.active_modal = ActiveModal::None;
                match cmd {
                    QuickCommand::NewLocalTab => {
                        self.handle_chrome_action(ChromeAction::NewLocalTab, window, cx);
                    }
                    QuickCommand::SplitRight => {
                        self.handle_chrome_action(
                            ChromeAction::SplitActive(SplitDirection::Horizontal),
                            window,
                            cx,
                        );
                    }
                    QuickCommand::SplitDown => {
                        self.handle_chrome_action(
                            ChromeAction::SplitActive(SplitDirection::Vertical),
                            window,
                            cx,
                        );
                    }
                    QuickCommand::ToggleSidebar => {
                        self.handle_chrome_action(ChromeAction::ToggleSidebar, window, cx);
                    }
                    QuickCommand::ToggleAcrylicBlur => self.cycle_backdrop_mode(window, cx),
                    QuickCommand::OpenThemeSettings => {
                        self.handle_chrome_action(ChromeAction::ToggleSettings, window, cx);
                    }
                    QuickCommand::AddNewSshHost => {
                        self.state.ssh_ui.open_new_host();
                        self.state.active_modal = ActiveModal::HostEditor {
                            editing_profile_id: None,
                        };
                        cx.notify();
                    }
                }
            }
            _ => {
                cx.notify();
            }
        }
    }

    fn handle_settings_action(
        &mut self,
        action: SettingsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_theme_snapshot = self
            .state
            .themes
            .get_or_default(&self.state.config.active_theme);
        if self
            .state
            .settings_ui
            .apply_local_action(&action, &active_theme_snapshot)
        {
            cx.notify();
            return;
        }

        let mut should_save = false;
        let mut reapply_effects = false;

        match action {
            SettingsAction::Close => {
                self.state.active_modal = ActiveModal::None;
                self.state.settings_ui.clear_toast();
            }
            SettingsAction::OpenPanelTab(_) => {
                self.state.active_modal = ActiveModal::Settings;
            }
            SettingsAction::SelectTheme(theme_id) => {
                if let Some(theme) = self.state.themes.get(&theme_id).cloned() {
                    self.state.config.active_theme = theme.id.clone();
                    if self.state.config.acrylic.backdrop_mode != BackdropMode::Opaque {
                        self.state.config.acrylic.window_opacity = theme.default_window_opacity;
                        self.state.config.acrylic.chrome_opacity = theme.default_chrome_opacity;
                    }
                    self.state.settings_ui.sync_selected_slot(&theme, true);
                    self.state.settings_ui.clear_toast();
                    reapply_effects = true;
                    should_save = true;
                }
            }
            SettingsAction::DuplicateTheme(source_id) => {
                if let Some(cloned) = self.state.themes.duplicate_theme(&source_id, "") {
                    self.state.config.active_theme = cloned.id.clone();
                    self.state.settings_ui.active_tab = SettingsTab::Colors;
                    self.state.settings_ui.sync_selected_slot(&cloned, true);
                    self.state
                        .settings_ui
                        .set_toast(format!("Created custom theme '{}'", cloned.name), false);
                    should_save = true;
                }
            }
            SettingsAction::ResetTheme(theme_id) => {
                if let Some(restored) = self.state.themes.reset_to_builtin(&theme_id) {
                    self.state.settings_ui.sync_selected_slot(&restored, true);
                    self.state
                        .settings_ui
                        .set_toast(format!("Reset '{}' to built-in defaults", restored.name), false);
                    reapply_effects = true;
                    should_save = true;
                } else if self.state.themes.delete_custom(&theme_id) {
                    self.state.config.active_theme = "pawsh-obsidian".to_string();
                    let fallback = self
                        .state
                        .themes
                        .get_or_default(&self.state.config.active_theme);
                    self.state.settings_ui.sync_selected_slot(&fallback, true);
                    self.state
                        .settings_ui
                        .set_toast("Deleted custom theme", false);
                    reapply_effects = true;
                    should_save = true;
                }
            }
            SettingsAction::ExportActiveTheme => {
                match self
                    .state
                    .themes
                    .export_theme_toml(&self.state.config.active_theme)
                {
                    Ok(toml_str) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(toml_str));
                        self.state.settings_ui.set_toast(
                            format!("Copied '{}' TOML to clipboard", active_theme_snapshot.name),
                            false,
                        );
                    }
                    Err(err) => {
                        self.state
                            .settings_ui
                            .set_toast(format!("Export failed: {err}"), true);
                    }
                }
            }
            SettingsAction::ImportThemeFromClipboard => {
                let maybe_text = cx.read_from_clipboard().and_then(|item| item.text());
                match maybe_text {
                    Some(raw) if !raw.trim().is_empty() => {
                        match self.state.themes.import_theme_str(&raw) {
                            Ok(imported) => {
                                self.state.config.active_theme = imported.id.clone();
                                self.state.settings_ui.sync_selected_slot(&imported, true);
                                self.state.settings_ui.set_toast(
                                    format!("Imported theme '{}'", imported.name),
                                    false,
                                );
                                reapply_effects = true;
                                should_save = true;
                            }
                            Err(err) => {
                                self.state
                                    .settings_ui
                                    .set_toast(format!("Invalid theme in clipboard: {err}"), true);
                            }
                        }
                    }
                    _ => {
                        self.state
                            .settings_ui
                            .set_toast("Clipboard is empty — copy TOML or JSON theme first", true);
                    }
                }
            }
            SettingsAction::SetThemeColor { slot, color } => {
                let active_id = self.state.config.active_theme.clone();
                if let Some(theme) = self.state.themes.get_mut(&active_id) {
                    slot.apply_to(theme, color);
                    should_save = true;
                }
            }
            SettingsAction::SetBackdropMode(mode) => {
                self.state.config.acrylic.backdrop_mode = mode;
                reapply_effects = true;
                should_save = true;
            }
            SettingsAction::SetWindowOpacity(val) => {
                self.state.config.acrylic.window_opacity = val.clamp(0.45, 1.0);
                reapply_effects = true;
                should_save = true;
            }
            SettingsAction::SetChromeOpacity(val) => {
                self.state.config.acrylic.chrome_opacity = val.clamp(0.40, 1.0);
                reapply_effects = true;
                should_save = true;
            }
            SettingsAction::SetTerminalPadding(pad) => {
                self.state.config.acrylic.terminal_padding = pad.clamp(0.0, 32.0);
                should_save = true;
            }
            SettingsAction::SetFocusGlow(val) => {
                self.state.config.acrylic.focus_glow = val;
                should_save = true;
            }
            SettingsAction::SetDimUnfocusedPanes(val) => {
                self.state.config.acrylic.dim_unfocused_panes = val;
                should_save = true;
            }
            SettingsAction::SetShowStatusBar(val) => {
                self.state.config.acrylic.show_status_bar = val;
                should_save = true;
            }
            SettingsAction::SetFontFamily(family) => {
                let trimmed = family.trim();
                if !trimmed.is_empty() {
                    self.state.config.terminal.font_family = trimmed.to_string();
                    should_save = true;
                }
            }
            SettingsAction::AddFontFallback(family) => {
                if self.state.config.terminal.add_font_fallback(family) {
                    should_save = true;
                }
            }
            SettingsAction::RemoveFontAt(index) => {
                if self.state.config.terminal.remove_font_at(index) {
                    should_save = true;
                }
            }
            SettingsAction::MoveFont { from, to } => {
                if self.state.config.terminal.move_font(from, to) {
                    should_save = true;
                }
            }
            SettingsAction::ResetFontChain => {
                self.state.config.terminal.reset_font_chain();
                should_save = true;
            }
            SettingsAction::SetFontSize(sz) => {
                let clamped = sz.clamp(9.0, 32.0);
                self.state.config.terminal.font_size = clamped;
                self.state.base_font_size = clamped;
                should_save = true;
            }
            SettingsAction::SetLineHeight(lh) => {
                self.state.config.terminal.line_height = lh.clamp(1.0, 1.8);
                should_save = true;
            }
            SettingsAction::SetCursorStyle(style) => {
                self.state.config.terminal.cursor_style = style;
                should_save = true;
            }
            SettingsAction::SetCursorBlink(blink) => {
                self.state.config.terminal.cursor_blink = blink;
                self.cursor_phase_start = Instant::now();
                should_save = true;
            }
            SettingsAction::SetScrollbackLines(lines) => {
                let clamped = lines.clamp(500, 250_000);
                self.state.config.terminal.scrollback_lines = clamped;
                self.sessions.set_scrollback_all(clamped);
                should_save = true;
            }
            SettingsAction::SetBoldAsBright(val) => {
                self.state.config.terminal.bold_as_bright = val;
                self.state.settings_ui.bold_as_bright = val;
                should_save = true;
            }
            _ => {}
        }

        if reapply_effects {
            let is_light = self
                .state
                .themes
                .get_or_default(&self.state.config.active_theme)
                .is_light;
            window_effects::apply_window_effects_with_theme(
                window,
                &self.state.config.acrylic,
                is_light,
            );
        }
        if should_save {
            self.schedule_debounced_save(cx);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // 1. Settings inline text inputs (Hex Color / Custom Font Family)
        if matches!(self.state.active_modal, ActiveModal::Settings)
            && self.state.settings_ui.input_focus != SettingsInputFocus::None
        {
            if let Some(action) = self.state.settings_ui.handle_key_down(&event.keystroke) {
                self.handle_settings_action(action, window, cx);
            } else {
                cx.notify();
            }
            return;
        }

        // 2. SSH modal / sidebar filter inputs (Quick Connect, Host Editor, Auth Prompt, Sidebar Filter)
        if self.state.ssh_ui.focused_input.is_some() {
            let saved = self.state.saved_ssh_profiles();
            let imported = self.state.imported_ssh_profiles.clone();
            if let Some(action) = self.state.ssh_ui.handle_key_down_with_profiles(
                &event.keystroke,
                &saved,
                &imported,
            ) {
                self.handle_ssh_action(action, window, cx);
            } else {
                cx.notify();
            }
            return;
        }

        // 3. Escape dismisses open popovers/modals, otherwise falls through to terminal (vim/less/etc.)
        if event.keystroke.key == "escape" {
            if self.state.settings_ui.active_popover != StatusPopover::None {
                self.state.settings_ui.active_popover = StatusPopover::None;
                cx.notify();
                return;
            }
            if self.state.active_modal != ActiveModal::None {
                self.dismiss_active_modal(cx);
                return;
            }
        }

        // Do not forward stray keystrokes into the shell while a blocking modal is open.
        if !matches!(
            self.state.active_modal,
            ActiveModal::None | ActiveModal::Settings
        ) {
            return;
        }

        // 4. Live terminal input forwarding
        if let Some((_, session_id)) = self.state.active_pane_and_session()
            && let Some(input_ev) = keystroke_to_terminal_input(&event.keystroke)
        {
            self.cursor_phase_start = Instant::now();
            if let Some(snap) = self.sessions.send_input(session_id, &input_ev)
                && let Some(view) = self.state.sessions.get_mut(&session_id)
            {
                view.snapshot = snap;
                cx.notify();
            }
        }
    }

    fn current_cell_metrics(&self, session_id: SessionId) -> CellMetrics {
        let font_size = self.state.config.terminal.font_size.clamp(9.0, 32.0);
        let fallback_line_h =
            (font_size * self.state.config.terminal.line_height.clamp(1.0, 1.8)).ceil();
        let fallback_cell_w = font_size * 0.6;

        if let Some(sess) = self.state.sessions.get(&session_id) {
            let cw = if sess.snapshot.size.cell_width_px > 0 {
                sess.snapshot.size.cell_width_px as f32
            } else {
                fallback_cell_w
            };
            let ch = if sess.snapshot.size.cell_height_px > 0 {
                sess.snapshot.size.cell_height_px as f32
            } else {
                fallback_line_h
            };
            CellMetrics {
                cell_width: cw,
                line_height: ch,
                font_size,
            }
        } else {
            CellMetrics {
                cell_width: fallback_cell_w,
                line_height: fallback_line_h,
                font_size,
            }
        }
    }

    fn pane_local_cell(
        &self,
        pane_id: PaneId,
        session_id: SessionId,
        window_pos: Point<Pixels>,
    ) -> (u16, u16) {
        let origin = self
            .pane_bounds
            .get(&pane_id)
            .map(|b| b.get().origin)
            .unwrap_or_default();
        let local = point(window_pos.x - origin.x, window_pos.y - origin.y);
        let metrics = self.current_cell_metrics(session_id);
        let padding = self.state.config.acrylic.terminal_padding;
        let (cols, rows) = self
            .state
            .sessions
            .get(&session_id)
            .map(|s| (s.snapshot.size.cols, s.snapshot.size.rows))
            .unwrap_or((80, 24));
        pixel_to_cell(local, metrics, padding, cols, rows)
    }

    fn on_pane_mouse_down(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::FocusPane(pane_id), window, cx);
        self.state.settings_ui.active_popover = StatusPopover::None;

        let (col, row) = self.pane_local_cell(pane_id, session_id, event.position);
        let Some(live) = self.sessions.get(session_id) else {
            return;
        };

        let mode = live.engine.lock().mode_flags();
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
            self.sessions.send_input(session_id, &input);
            return;
        }

        let snap = {
            let mut engine = live.engine.lock();
            match event.click_count {
                0 | 1 => {
                    if event.modifiers.alt {
                        engine.start_block_selection_at(col as usize, row as usize);
                    } else {
                        engine.start_selection_at(col as usize, row as usize);
                    }
                    self.dragging_selection = Some(pane_id);
                }
                2 => {
                    engine.select_word(col as usize, row as usize);
                    self.dragging_selection = None;
                }
                _ => {
                    engine.select_line(row as usize);
                    self.dragging_selection = None;
                }
            }
            engine.snapshot()
        };

        if let Some(view) = self.state.sessions.get_mut(&session_id) {
            view.snapshot = snap;
        }
        cx.notify();
    }

    fn on_pane_mouse_move(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.dragging_selection != Some(pane_id)
            || event.pressed_button != Some(MouseButton::Left)
        {
            return;
        }
        let (col, row) = self.pane_local_cell(pane_id, session_id, event.position);
        if let Some(live) = self.sessions.get(session_id) {
            let snap = {
                let mut engine = live.engine.lock();
                engine.update_selection_at(col as usize, row as usize);
                engine.snapshot()
            };
            if let Some(view) = self.state.sessions.get_mut(&session_id) {
                view.snapshot = snap;
            }
            cx.notify();
        }
    }

    fn on_pane_mouse_up(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        _event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if self.dragging_selection == Some(pane_id) {
            self.dragging_selection = None;
            if self.state.config.terminal.copy_on_select
                && let Some(live) = self.sessions.get(session_id)
                && let Some(text) = live.engine.lock().selected_text()
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    fn on_pane_scroll_wheel(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        // Belt-and-suspenders guard alongside `.occlude()` on overlays: ignore terminal scroll
        // when a blocking modal (Quick Connect, Host Editor, Host Key, Auth) is active.
        if !matches!(
            self.state.active_modal,
            ActiveModal::None | ActiveModal::Settings
        ) {
            return;
        }

        let metrics = self.current_cell_metrics(session_id);
        let delta_lines = self
            .scroll_accumulators
            .entry(pane_id)
            .or_default()
            .consume(event.delta, event.touch_phase, metrics.line_height, Instant::now());
        if delta_lines == 0 {
            return;
        }

        let Some(live) = self.sessions.get(session_id) else {
            return;
        };
        let mode = live.engine.lock().mode_flags();

        // Forward wheel events to the PTY ONLY when the running app explicitly enables mouse
        // reporting or is in the alternate screen buffer (e.g. vim/htop/less). On the primary
        // shell buffer, scroll strictly adjusts Pawsh's scrollback viewport and never writes
        // escape bytes into the live shell.
        if mode.intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION,
        ) || mode.contains(TerminalModeFlags::ALT_SCREEN)
        {
            let (col, row) = self.pane_local_cell(pane_id, session_id, event.position);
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
                self.sessions.send_input(session_id, &input);
            }
            return;
        }

        let snap = {
            let mut engine = live.engine.lock();
            engine.scroll_lines(delta_lines);
            engine.snapshot()
        };
        if let Some(view) = self.state.sessions.get_mut(&session_id) {
            view.snapshot = snap;
        }
        cx.notify();
    }

    // --- Global GPUI Action Handlers ---

    fn act_quit(&mut self, _: &Quit, _window: &mut Window, cx: &mut Context<Self>) {
        self.sessions.close_all();
        cx.quit();
    }

    fn act_new_local_tab(&mut self, _: &NewLocalTab, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_chrome_action(ChromeAction::NewLocalTab, window, cx);
    }

    fn act_close_pane(&mut self, _: &ClosePane, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session() {
            self.close_pane_by_id(pane_id, window, cx);
        }
    }

    fn act_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.state.active_tab;
        self.close_tab_by_id(active, window, cx);
    }

    fn act_next_tab(&mut self, _: &NextTab, _window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, cx);
    }

    fn act_prev_tab(&mut self, _: &PrevTab, _window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, cx);
    }

    fn act_split_right(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_chrome_action(ChromeAction::SplitActive(SplitDirection::Horizontal), window, cx);
    }

    fn act_split_down(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_chrome_action(ChromeAction::SplitActive(SplitDirection::Vertical), window, cx);
    }

    fn act_toggle_pane_zoom(
        &mut self,
        _: &TogglePaneZoom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((pane_id, _)) = self.state.active_pane_and_session() {
            self.handle_chrome_action(ChromeAction::ToggleZoomPane(pane_id), window, cx);
        }
    }

    fn act_toggle_quick_connect(
        &mut self,
        _: &ToggleQuickConnect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::OpenQuickConnect, window, cx);
    }

    fn act_toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::ToggleSidebar, window, cx);
    }

    fn act_new_ssh_host(&mut self, _: &NewSshHost, window: &mut Window, cx: &mut Context<Self>) {
        self.handle_ssh_action(SshUiAction::OpenNewHostModal, window, cx);
    }

    fn act_reconnect(&mut self, _: &ReconnectSession, _window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect_active_session(cx);
    }

    fn act_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::ToggleSettings, window, cx);
    }

    fn act_toggle_theme_switcher(
        &mut self,
        _: &ToggleThemeSwitcher,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::ToggleThemePopover, window, cx);
    }

    fn act_cycle_backdrop(
        &mut self,
        _: &CycleBackdropMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cycle_backdrop_mode(window, cx);
    }

    fn act_font_zoom_in(&mut self, _: &FontZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        self.adjust_font_size(0.5, cx);
    }

    fn act_font_zoom_out(&mut self, _: &FontZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        self.adjust_font_size(-0.5, cx);
    }

    fn act_font_zoom_reset(
        &mut self,
        _: &FontZoomReset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle_chrome_action(ChromeAction::ResetFontZoom, window, cx);
    }

    fn act_copy(&mut self, _: &CopySelection, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(live) = self.sessions.get(sid)
            && let Some(text) = live.engine.lock().selected_text()
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn act_paste(&mut self, _: &PasteClipboard, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        // If pasting into an active SSH text input, append into that field.
        if let Some(focus) = self.state.ssh_ui.focused_input {
            let clean = text.replace(['\r', '\n'], "");
            match focus {
                crate::ssh_ui::SshInputFocus::SidebarFilter => {
                    self.state.ssh_ui.sidebar_filter.push_str(&clean);
                }
                crate::ssh_ui::SshInputFocus::QuickConnect => {
                    self.state.ssh_ui.quick_connect_input.push_str(&clean);
                    self.state.ssh_ui.quick_connect_selected = 0;
                }
                crate::ssh_ui::SshInputFocus::HostDraft(field) => {
                    self.state
                        .ssh_ui
                        .host_draft
                        .field_value_mut(field)
                        .push_str(&clean);
                }
                crate::ssh_ui::SshInputFocus::AuthSecret => {
                    self.state.ssh_ui.auth_input.push_str(&clean);
                }
            }
            cx.notify();
            return;
        }

        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(snap) = self.sessions.send_input(sid, &TerminalInputEvent::Paste(text))
            && let Some(view) = self.state.sessions.get_mut(&sid)
        {
            view.snapshot = snap;
            cx.notify();
        }
    }

    fn act_clear_scrollback(
        &mut self,
        _: &ClearScrollback,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(live) = self.sessions.get(sid)
        {
            let snap = {
                let mut engine = live.engine.lock();
                engine.clear_scrollback();
                engine.snapshot()
            };
            if let Some(view) = self.state.sessions.get_mut(&sid) {
                view.snapshot = snap;
            }
            cx.notify();
        }
    }

    fn act_scroll_page_up(&mut self, _: &ScrollPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(live) = self.sessions.get(sid)
        {
            let snap = {
                let mut engine = live.engine.lock();
                engine.scroll_page_up();
                engine.snapshot()
            };
            if let Some(view) = self.state.sessions.get_mut(&sid) {
                view.snapshot = snap;
            }
            cx.notify();
        }
    }

    fn act_scroll_page_down(
        &mut self,
        _: &ScrollPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(live) = self.sessions.get(sid)
        {
            let snap = {
                let mut engine = live.engine.lock();
                engine.scroll_page_down();
                engine.snapshot()
            };
            if let Some(view) = self.state.sessions.get_mut(&sid) {
                view.snapshot = snap;
            }
            cx.notify();
        }
    }

    fn act_scroll_to_bottom(
        &mut self,
        _: &ScrollToBottom,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, sid)) = self.state.active_pane_and_session()
            && let Some(live) = self.sessions.get(sid)
        {
            let snap = {
                let mut engine = live.engine.lock();
                engine.scroll_to_bottom();
                engine.snapshot()
            };
            if let Some(view) = self.state.sessions.get_mut(&sid) {
                view.snapshot = snap;
            }
            cx.notify();
        }
    }
}

impl Focusable for PawshApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PawshApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = self.resolved_theme();
        let viewport_w: f32 = window.viewport_size().width.into();
        let window_focused = window.is_window_active();
        let is_maximized = window.is_maximized();
        let entity = cx.entity().clone();

        // Action dispatch callbacks bound to our root GPUI entity.
        let chrome_entity = entity.clone();
        let on_chrome = chrome_handler(move |action, window, cx| {
            chrome_entity.update(cx, |app, cx| {
                app.handle_chrome_action(action, window, cx);
            });
        });

        let ssh_entity = entity.clone();
        let on_ssh = ssh_ui_handler(move |action, window, cx| {
            ssh_entity.update(cx, |app, cx| {
                app.handle_ssh_action(action, window, cx);
            });
        });

        let settings_entity = entity.clone();
        let on_settings: crate::settings::SettingsCallback = Rc::new(move |action, window, cx| {
            settings_entity.update(cx, |app, cx| {
                app.handle_settings_action(action, window, cx);
            });
        });

        // 1. Unified 38px custom frameless titlebar + glass tab bar
        let mut titlebar_props = TitlebarProps::from_state(&self.state);
        titlebar_props.window_focused = window_focused;
        titlebar_props.compact_mode = viewport_w < 960.0;
        titlebar_props.is_maximized = is_maximized;
        let titlebar_el = render_workspace_titlebar(&titlebar_props, &resolved, &on_chrome);

        let reduce_motion = cx.reduce_motion();
        self.sidebar_motion.set_open(self.state.sidebar_open);
        let sidebar_progress = self.sidebar_motion.tick(window, reduce_motion);
        let sidebar_animating = self.sidebar_motion.is_animating();
        if sidebar_animating {
            self.pending_resize_tasks.clear();
        }
        self.settings_motion
            .set_open(matches!(self.state.active_modal, ActiveModal::Settings));
        let settings_progress = self.settings_motion.tick(window, reduce_motion);

        // 2. Collapsible 264px SSH & Sessions Sidebar (smoothly animated open/close glide)
        let saved_profiles = self.state.saved_ssh_profiles();
        let target_sidebar_w = self.state.config.sidebar_width.clamp(210.0, 380.0);
        let sidebar_el = if self.sidebar_motion.is_visible() {
            let sidebar_props = SidebarProps {
                width: target_sidebar_w,
                active_sessions: SidebarProps::active_sessions_from_state(&self.state),
                saved_profiles: &saved_profiles,
                imported_profiles: &self.state.imported_ssh_profiles,
                ui_state: &self.state.ssh_ui,
            };
            let animated_w = (target_sidebar_w * sidebar_progress).max(0.0);
            Some(
                div()
                    .w(px(animated_w))
                    .h_full()
                    .overflow_hidden()
                    .opacity(sidebar_progress.clamp(0.0, 1.0))
                    .flex_shrink_0()
                    .occlude()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(render_ssh_sidebar(&sidebar_props, &resolved, &on_ssh))
                    .into_any_element(),
            )
        } else {
            None
        };

        // 3. Recursive Split Panes populated with live GPU TerminalCanvas elements
        let pane_meta = pane_metadata_from_sessions(&self.state.sessions);
        let active_tab_layout = self
            .state
            .active_tab_ref()
            .map(|t| (t.layout.clone(), t.focused_pane));

        let workspace_panes: AnyElement = if let Some((layout, focused_pane)) = active_tab_layout {
            let split_props = SplitLayoutProps {
                layout: &layout,
                focused_pane,
                zoomed_pane: self.state.zoomed_pane,
                window_focused,
                pane_meta: &pane_meta,
            };

            let terminal_settings = self.state.config.terminal.clone();
            let cursor_alpha = if terminal_settings.cursor_blink && !reduce_motion {
                cursor_opacity(self.cursor_phase_start.elapsed().as_secs_f32())
            } else {
                1.0
            };
            let bold_as_bright = self.state.config.terminal.bold_as_bright;
            let sessions_map = &self.state.sessions;

            // Ensure every pane has a bounds cell before rendering.
            for pid in layout.pane_ids() {
                self.pane_bounds
                    .entry(pid)
                    .or_insert_with(|| Rc::new(Cell::new(Bounds::default())));
            }
            let bounds_map = self.pane_bounds.clone();

            let mut render_leaf = |pane_id: PaneId, session_id: SessionId, is_focused: bool| -> AnyElement {
                let snapshot = sessions_map
                    .get(&session_id)
                    .map(|s| s.snapshot.clone())
                    .unwrap_or_else(|| pawsh_core::TerminalSnapshot::blank(Default::default()));

                let term_canvas = TerminalCanvas::new(
                    format!("terminal-canvas-{pane_id}"),
                    snapshot,
                    resolved.clone(),
                    terminal_settings.clone(),
                )
                .focused(is_focused && window_focused)
                .cursor_opacity(cursor_alpha)
                .bold_as_bright(bold_as_bright);

                // Use a lightweight invisible canvas tracker for exact bounds + deferred resize dispatch.
                let bounds_cell = bounds_map
                    .get(&pane_id)
                    .cloned()
                    .unwrap_or_else(|| Rc::new(Cell::new(Bounds::default())));
                let padding = resolved.acrylic.terminal_padding;
                let font_chain = terminal_settings.font_chain();
                let font_size = terminal_settings.font_size.clamp(9.0, 32.0);
                let line_height_mult = terminal_settings.line_height.clamp(1.0, 1.8);
                let resize_handle = entity.clone();
                let current_size = sessions_map
                    .get(&session_id)
                    .map(|s| s.snapshot.size)
                    .unwrap_or_default();

                let bounds_tracker = canvas(
                    move |bounds, window, cx| {
                        bounds_cell.set(bounds);
                        let (_, metrics) = measure_chain_cell_metrics(
                            &font_chain,
                            font_size,
                            line_height_mult,
                            window,
                        );
                        let measured = metrics.grid_size_for_bounds(
                            bounds.size.width.into(),
                            bounds.size.height.into(),
                            padding,
                        );
                        if !sidebar_animating
                            && (measured.cols != current_size.cols
                                || measured.rows != current_size.rows
                                || measured.cell_width_px != current_size.cell_width_px
                                || measured.cell_height_px != current_size.cell_height_px)
                        {
                            let target_entity = resize_handle.clone();
                            cx.spawn(async move |cx| {
                                target_entity.update(cx, |app, cx| {
                                    app.schedule_session_resize(session_id, measured, cx);
                                });
                            })
                            .detach();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0();

                let down_entity = entity.clone();
                let move_entity = entity.clone();
                let up_entity = entity.clone();
                let wheel_entity = entity.clone();

                div()
                    .id(format!("terminal-pane-host-{pane_id}"))
                    .relative()
                    .size_full()
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                        down_entity.update(cx, |app, cx| {
                            app.on_pane_mouse_down(pane_id, session_id, ev, window, cx);
                        });
                    })
                    .on_mouse_move(move |ev, _window, cx| {
                        move_entity.update(cx, |app, cx| {
                            app.on_pane_mouse_move(pane_id, session_id, ev, cx);
                        });
                    })
                    .on_mouse_up(MouseButton::Left, move |ev, _window, cx| {
                        up_entity.update(cx, |app, cx| {
                            app.on_pane_mouse_up(pane_id, session_id, ev, cx);
                        });
                    })
                    .on_scroll(move |ev, _window, cx| {
                        cx.stop_propagation();
                        wheel_entity.update(cx, |app, cx| {
                            app.on_pane_scroll_wheel(pane_id, session_id, ev, cx);
                        });
                    })
                    .child(term_canvas)
                    .child(bounds_tracker)
                    .into_any_element()
            };

            render_split_layout(&split_props, &resolved, &on_chrome, &mut render_leaf)
        } else {
            div().size_full().bg(resolved.term_bg).into_any_element()
        };

        // 4. Main horizontal body (optional Sidebar + Workspace Split Panes)
        let mut body = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row();
        if let Some(sb) = sidebar_el {
            body = body.child(sb);
        }
        body = body.child(div().flex_1().min_w(px(0.0)).h_full().child(workspace_panes));

        // 5. Compact 26px Bottom Status Bar
        let status_bar_el = if self.state.config.acrylic.show_status_bar {
            let mut sb_props = StatusBarProps::from_state(&self.state);
            sb_props.font_zoom_percent = self.state.font_zoom_percent();
            sb_props.theme_popover_open =
                self.state.settings_ui.active_popover == StatusPopover::ThemeSwitcher;
            sb_props.acrylic_popover_open =
                self.state.settings_ui.active_popover == StatusPopover::AcrylicQuick;
            Some(render_workspace_status_bar(&sb_props, &resolved, &on_chrome).into_any_element())
        } else {
            None
        };

        let mut root = div()
            .id("pawsh-root")
            .key_context("PawshWorkspace")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::act_quit))
            .on_action(cx.listener(Self::act_new_local_tab))
            .on_action(cx.listener(Self::act_close_pane))
            .on_action(cx.listener(Self::act_close_tab))
            .on_action(cx.listener(Self::act_next_tab))
            .on_action(cx.listener(Self::act_prev_tab))
            .on_action(cx.listener(|this, _: &SelectTab1, _, cx| this.select_tab_index(0, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, _, cx| this.select_tab_index(1, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, _, cx| this.select_tab_index(2, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, _, cx| this.select_tab_index(3, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, _, cx| this.select_tab_index(4, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, _, cx| this.select_tab_index(5, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, _, cx| this.select_tab_index(6, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, _, cx| this.select_tab_index(7, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, _, cx| this.select_tab_index(8, cx)))
            .on_action(cx.listener(Self::act_split_right))
            .on_action(cx.listener(Self::act_split_down))
            .on_action(cx.listener(Self::act_toggle_pane_zoom))
            .on_action(cx.listener(Self::act_toggle_quick_connect))
            .on_action(cx.listener(Self::act_toggle_sidebar))
            .on_action(cx.listener(Self::act_new_ssh_host))
            .on_action(cx.listener(Self::act_reconnect))
            .on_action(cx.listener(Self::act_toggle_settings))
            .on_action(cx.listener(Self::act_toggle_theme_switcher))
            .on_action(cx.listener(Self::act_cycle_backdrop))
            .on_action(cx.listener(Self::act_font_zoom_in))
            .on_action(cx.listener(Self::act_font_zoom_out))
            .on_action(cx.listener(Self::act_font_zoom_reset))
            .on_action(cx.listener(Self::act_copy))
            .on_action(cx.listener(Self::act_paste))
            .on_action(cx.listener(Self::act_clear_scrollback))
            .on_action(cx.listener(Self::act_scroll_page_up))
            .on_action(cx.listener(Self::act_scroll_page_down))
            .on_action(cx.listener(Self::act_scroll_to_bottom))
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .bg(resolved.window_bg)
            .text_color(resolved.text)
            .child(titlebar_el)
            .child(body);

        if let Some(sb) = status_bar_el {
            root = root.child(sb);
        }

        // 6. Status-bar quick popovers (Z4 anchored above bottom right status bar; occluded & animated)
        match self.state.settings_ui.active_popover {
            StatusPopover::ThemeSwitcher => {
                root = root.child(
                    div()
                        .absolute()
                        .right(px(96.0))
                        .bottom(px(window_effects::STATUSBAR_HEIGHT + 6.0))
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_theme_popover(
                            &self.state.themes,
                            &self.state.config.active_theme,
                            &resolved,
                            &on_settings,
                        )),
                );
            }
            StatusPopover::AcrylicQuick => {
                root = root.child(
                    div()
                        .absolute()
                        .right(px(12.0))
                        .bottom(px(window_effects::STATUSBAR_HEIGHT + 6.0))
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_acrylic_popover(
                            &self.state.config.acrylic,
                            &resolved,
                            &on_settings,
                        )),
                );
            }
            StatusPopover::None => {}
        }

        // 7. Right-docked 420px Live Settings Slide-Over (occluded so scroll/clicks never leak to terminal)
        let bottom_inset = if self.state.config.acrylic.show_status_bar {
            px(window_effects::STATUSBAR_HEIGHT)
        } else {
            px(0.0)
        };

        if self.settings_motion.is_visible() {
            let panel_w = SETTINGS_PANEL_WIDTH.min((viewport_w - 48.0).max(320.0));
            let slide_right = self.settings_motion.lerp(-panel_w, 0.0);
            root = root.child(
                div()
                    .absolute()
                    .top(px(window_effects::TITLEBAR_HEIGHT))
                    .right(px(slide_right))
                    .bottom(bottom_inset)
                    .w(px(panel_w))
                    .opacity(settings_progress.clamp(0.0, 1.0))
                    .occlude()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(render_settings_panel(
                        &self.state.settings_ui,
                        &self.state.config,
                        &self.state.themes,
                        &resolved,
                        on_settings,
                    )),
            );
        }

        // 8. Z4/Z5 SSH Modals (occluded full-window scrim fade-in; inner dialog cards use `animate_modal_enter`)
        match &self.state.active_modal {
            ActiveModal::QuickConnect => {
                root = root.child(animate_fade_in(
                    "quick-connect-modal-enter",
                    DURATION_MODAL,
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_quick_connect_modal(
                            &self.state.ssh_ui,
                            &saved_profiles,
                            &self.state.imported_ssh_profiles,
                            &resolved,
                            &on_ssh,
                        )),
                ));
            }
            ActiveModal::HostEditor { .. } => {
                root = root.child(animate_fade_in(
                    "host-editor-modal-enter",
                    DURATION_MODAL,
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_host_editor_modal(
                            &self.state.ssh_ui,
                            &resolved,
                            &on_ssh,
                        )),
                ));
            }
            ActiveModal::HostKeyPrompt(prompt) => {
                root = root.child(animate_fade_in(
                    "host-key-modal-enter",
                    DURATION_MODAL,
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_host_key_modal(
                            prompt,
                            &self.state.ssh_ui,
                            &resolved,
                            &on_ssh,
                        )),
                ));
            }
            ActiveModal::AuthPrompt(prompt) => {
                root = root.child(animate_fade_in(
                    "auth-modal-enter",
                    DURATION_MODAL,
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(render_auth_modal(
                            prompt,
                            &self.state.ssh_ui,
                            &resolved,
                            &on_ssh,
                        )),
                ));
            }
            ActiveModal::None | ActiveModal::Settings => {}
        }

        // 9. Client-side 8-edge window resize handles (active only on CSD platforms like Linux/Windows)
        root = root.children(window_effects::render_client_resize_handles(window));

        root
    }
}

/// Parses quick-connect strings (`user@host:port`, `ssh -p 2222 user@host`, `host`) into an [`SshProfile`].
fn build_quick_connect_profile(raw: &str) -> Option<SshProfile> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.first().is_some_and(|t| t.eq_ignore_ascii_case("ssh")) {
        tokens.remove(0);
    }

    let mut port: u16 = 22;
    let mut target_token: Option<&str> = None;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "-p" {
            if let Some(p_str) = tokens.get(i + 1)
                && let Ok(parsed) = p_str.parse::<u16>()
                && parsed > 0
            {
                port = parsed;
            }
            i += 2;
            continue;
        }
        if !tokens[i].starts_with('-') && target_token.is_none() {
            target_token = Some(tokens[i]);
        }
        i += 1;
    }

    let endpoint = target_token?;
    let default_user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "root".to_string());

    let (username, host_port) = match endpoint.split_once('@') {
        Some((u, hp)) if !u.is_empty() => (u.to_string(), hp),
        _ => (default_user, endpoint),
    };

    let (host, final_port) = if let Some((h, p_str)) = host_port.rsplit_once(':')
        && !h.is_empty()
        && !h.contains(':')
        && let Ok(parsed) = p_str.parse::<u16>()
        && parsed > 0
    {
        (h.to_string(), parsed)
    } else {
        (host_port.trim_matches(['[', ']']).to_string(), port)
    };

    if host.is_empty() {
        return None;
    }

    let mut profile = SshProfile::new(format!("{username}@{host}"), host, username);
    profile.port = final_port;
    profile.auth = SshAuthMethod::Auto;
    profile.source = SshProfileSource::QuickConnect;
    Some(profile)
}

fn bind_default_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-t", NewLocalTab, None),
        KeyBinding::new("cmd-w", ClosePane, None),
        KeyBinding::new("cmd-shift-w", CloseTab, None),
        KeyBinding::new("cmd-]", NextTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("cmd-[", PrevTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("cmd-1", SelectTab1, None),
        KeyBinding::new("cmd-2", SelectTab2, None),
        KeyBinding::new("cmd-3", SelectTab3, None),
        KeyBinding::new("cmd-4", SelectTab4, None),
        KeyBinding::new("cmd-5", SelectTab5, None),
        KeyBinding::new("cmd-6", SelectTab6, None),
        KeyBinding::new("cmd-7", SelectTab7, None),
        KeyBinding::new("cmd-8", SelectTab8, None),
        KeyBinding::new("cmd-9", SelectTab9, None),
        KeyBinding::new("cmd-d", SplitRight, None),
        KeyBinding::new("cmd-shift-d", SplitDown, None),
        KeyBinding::new("cmd-shift-enter", TogglePaneZoom, None),
        KeyBinding::new("cmd-k", ToggleQuickConnect, None),
        KeyBinding::new("cmd-shift-p", ToggleQuickConnect, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-h", NewSshHost, None),
        KeyBinding::new("cmd-shift-r", ReconnectSession, None),
        KeyBinding::new("cmd-,", ToggleSettings, None),
        KeyBinding::new("cmd-alt-t", ToggleThemeSwitcher, None),
        KeyBinding::new("cmd-alt-u", CycleBackdropMode, None),
        KeyBinding::new("cmd-=", FontZoomIn, None),
        KeyBinding::new("cmd-+", FontZoomIn, None),
        KeyBinding::new("cmd--", FontZoomOut, None),
        KeyBinding::new("cmd-0", FontZoomReset, None),
        KeyBinding::new("cmd-c", CopySelection, None),
        KeyBinding::new("cmd-v", PasteClipboard, None),
        KeyBinding::new("cmd-shift-l", ClearScrollback, None),
        KeyBinding::new("shift-pageup", ScrollPageUp, None),
        KeyBinding::new("shift-pagedown", ScrollPageDown, None),
        KeyBinding::new("shift-end", ScrollToBottom, None),
    ]);

    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-q", Quit, None),
        KeyBinding::new("ctrl-shift-t", NewLocalTab, None),
        KeyBinding::new("ctrl-shift-w", ClosePane, None),
        KeyBinding::new("ctrl-alt-w", CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-pagedown", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("ctrl-pageup", PrevTab, None),
        KeyBinding::new("alt-1", SelectTab1, None),
        KeyBinding::new("alt-2", SelectTab2, None),
        KeyBinding::new("alt-3", SelectTab3, None),
        KeyBinding::new("alt-4", SelectTab4, None),
        KeyBinding::new("alt-5", SelectTab5, None),
        KeyBinding::new("alt-6", SelectTab6, None),
        KeyBinding::new("alt-7", SelectTab7, None),
        KeyBinding::new("alt-8", SelectTab8, None),
        KeyBinding::new("alt-9", SelectTab9, None),
        KeyBinding::new("ctrl-shift-d", SplitRight, None),
        KeyBinding::new("ctrl-shift-e", SplitDown, None),
        KeyBinding::new("ctrl-shift-enter", TogglePaneZoom, None),
        KeyBinding::new("ctrl-shift-k", ToggleQuickConnect, None),
        KeyBinding::new("ctrl-shift-p", ToggleQuickConnect, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-shift-h", NewSshHost, None),
        KeyBinding::new("ctrl-shift-r", ReconnectSession, None),
        KeyBinding::new("ctrl-,", ToggleSettings, None),
        KeyBinding::new("ctrl-alt-t", ToggleThemeSwitcher, None),
        KeyBinding::new("ctrl-alt-u", CycleBackdropMode, None),
        KeyBinding::new("ctrl-=", FontZoomIn, None),
        KeyBinding::new("ctrl-shift-=", FontZoomIn, None),
        KeyBinding::new("ctrl--", FontZoomOut, None),
        KeyBinding::new("ctrl-shift--", FontZoomOut, None),
        KeyBinding::new("ctrl-0", FontZoomReset, None),
        KeyBinding::new("ctrl-shift-c", CopySelection, None),
        KeyBinding::new("ctrl-shift-v", PasteClipboard, None),
        KeyBinding::new("ctrl-shift-l", ClearScrollback, None),
        KeyBinding::new("shift-pageup", ScrollPageUp, None),
        KeyBinding::new("shift-pagedown", ScrollPageDown, None),
        KeyBinding::new("shift-end", ScrollToBottom, None),
    ]);
}

/// Parses optional startup flags for launching Pawsh into specific themes, panels, or commands.
fn parse_launch_options() -> LaunchOptions {
    let mut opts = LaunchOptions::default();
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "Pawsh — Cross-Platform GPU Terminal Emulator & SSH Client\n\n\
                     USAGE:\n  pawsh [OPTIONS]\n\n\
                     OPTIONS:\n  \
                       --theme <id>              Override active theme (pawsh-obsidian, tokyo-night,\n                            \
                                                 catppuccin-mocha, catppuccin-latte, dracula, nord, rose-pine, gruvbox-dark)\n  \
                       --backdrop <mode>         Override backdrop mode (acrylic | transparent | opaque)\n  \
                       --opacity <0.45..1.0>     Override window opacity\n  \
                       --open-settings           Open Live Theme & Color Settings panel on launch\n  \
                       --settings-tab <tab>      Open Settings to tab (themes | colors | acrylic | terminal)\n  \
                       --open-sidebar            Force SSH & Sessions sidebar visible on launch\n  \
                       --no-sidebar              Hide SSH & Sessions sidebar on launch\n  \
                       --open-quick-connect      Open Quick Connect & Command Palette on launch\n  \
                       --cmd <command>           Run an initial command in the startup local shell\n  \
                       -h, --help                Print help"
                );
                std::process::exit(0);
            }
            "--theme" => {
                opts.theme_override = args.next();
            }
            "--backdrop" => {
                if let Some(val) = args.next() {
                    opts.backdrop_override = match val.to_ascii_lowercase().as_str() {
                        "acrylic" | "blur" | "blurred" => Some(BackdropMode::Acrylic),
                        "transparent" | "glass" => Some(BackdropMode::Transparent),
                        "opaque" | "solid" => Some(BackdropMode::Opaque),
                        _ => None,
                    };
                }
            }
            "--opacity" => {
                if let Some(val) = args.next()
                    && let Ok(parsed) = val.parse::<f32>()
                {
                    opts.opacity_override = Some(parsed);
                }
            }
            "--open-settings" => {
                opts.open_settings = true;
            }
            "--settings-tab" => {
                if let Some(val) = args.next() {
                    opts.open_settings = true;
                    opts.settings_tab = match val.to_ascii_lowercase().as_str() {
                        "themes" => Some(SettingsTab::Themes),
                        "colors" => Some(SettingsTab::Colors),
                        "acrylic" | "appearance" => Some(SettingsTab::Acrylic),
                        "terminal" | "typography" => Some(SettingsTab::Terminal),
                        _ => None,
                    };
                }
            }
            "--open-sidebar" => {
                opts.open_sidebar = Some(true);
            }
            "--no-sidebar" => {
                opts.open_sidebar = Some(false);
            }
            "--open-quick-connect" => {
                opts.open_quick_connect = true;
            }
            "--cmd" => {
                opts.initial_command = args.next();
            }
            _ => {}
        }
    }

    opts
}

fn main() {
    let launch_opts = parse_launch_options();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    gpui_platform::application()
        .with_assets(PawshAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            bind_default_keys(cx);

            let initial_config = pawsh_config::ConfigStore::default_location()
                .load_config_or_default();
            let initial_backdrop = launch_opts
                .backdrop_override
                .unwrap_or(initial_config.acrylic.backdrop_mode);
            let window_background = window_effects::gpui_background_appearance(initial_backdrop);
            let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);
            let options = window_effects::pawsh_window_options(bounds, window_background);

            let opts_for_window = launch_opts.clone();
            let opening = cx.open_window(options, move |window, cx| {
                cx.new(|cx| PawshApp::new(opts_for_window, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(err) = opening.await {
                    tracing::error!(?err, "failed to open Pawsh main window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_connect_profile_parser_handles_ssh_formats() {
        let p1 = build_quick_connect_profile("ubuntu@10.0.1.42").unwrap();
        assert_eq!(p1.username, "ubuntu");
        assert_eq!(p1.host, "10.0.1.42");
        assert_eq!(p1.port, 22);

        let p2 = build_quick_connect_profile("admin@prod.example.com:2222").unwrap();
        assert_eq!(p2.username, "admin");
        assert_eq!(p2.host, "prod.example.com");
        assert_eq!(p2.port, 2222);

        let p3 = build_quick_connect_profile("ssh -p 2200 deploy@edge.internal").unwrap();
        assert_eq!(p3.username, "deploy");
        assert_eq!(p3.host, "edge.internal");
        assert_eq!(p3.port, 2200);
    }

    #[test]
    fn scroll_accumulator_smoothly_accumulates_subline_trackpad_pixels() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        // Three small 5px trackpad ticks stay sub-line (no premature jump)
        assert_eq!(
            acc.consume(ScrollDelta::Pixels(point(px(0.0), px(5.0))), TouchPhase::Moved, lh, t0),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            0
        );
        // Fourth 5px tick crosses 18px -> scrolls exactly 1 line up (+1), retaining 2px remainder
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(48),
            ),
            1
        );
        // Next 36px flick scrolls exactly 2 lines (38px / 18px = 2, remainder 2px)
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(36.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(64),
            ),
            2
        );
    }

    #[test]
    fn scroll_accumulator_resets_on_direction_flip_and_touch_start() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        // Build +14px upward remainder
        assert_eq!(
            acc.consume(ScrollDelta::Pixels(point(px(0.0), px(14.0))), TouchPhase::Moved, lh, t0),
            0
        );
        // Flipping downward resets old +14px remainder instead of cancelling out
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(-18.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            -1
        );
        // New touch gesture resets stale remainder
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(12.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(10.0))),
                TouchPhase::Started,
                lh,
                t0 + Duration::from_millis(48),
            ),
            0
        );
    }

    #[test]
    fn scroll_accumulator_handles_discrete_line_notches() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        assert_eq!(
            acc.consume(ScrollDelta::Lines(point(0.0, 1.0)), TouchPhase::Moved, 18.0, t0),
            3
        );
        assert_eq!(
            acc.consume(ScrollDelta::Lines(point(0.0, -1.0)), TouchPhase::Moved, 18.0, t0),
            -3
        );
        assert_eq!(
            acc.consume(ScrollDelta::Lines(point(0.0, 0.1)), TouchPhase::Moved, 18.0, t0),
            1
        );
        assert_eq!(
            acc.consume(ScrollDelta::Lines(point(0.0, 0.0)), TouchPhase::Moved, 18.0, t0),
            0
        );
    }
}
