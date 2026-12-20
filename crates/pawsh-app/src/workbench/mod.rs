//! Modular root GPUI view (`PawshWorkbench`) coordinating Core tabs, isolated
//! `Entity<TerminalPaneView>` panes, `SessionManager`, `PluginHost`, and `UiExtensionRegistry`.
//!
//! **Performance isolation invariant:** PTY output bursts, cursor blink ticks, mouse drags,
//! and scrollback events update ONLY the target `Entity<TerminalPaneView>` and NEVER call
//! `cx.notify()` on `PawshWorkbench`. Root workbench re-renders ONLY on low-frequency
//! structural/chrome transitions (tab switch, title change, state change, settings, plugins).

pub mod actions;
pub mod input;
pub mod state;
pub mod titlebar;

use crate::cli::CliLaunchOptions;
use crate::core_settings::{
    CoreTerminalCallback, SETTINGS_PANEL_WIDTH, render_core_settings_drawer,
    resolve_active_settings_tab,
};
use crate::session_manager::SessionManager;
use crate::terminal_pane::TerminalPaneView;
use actions::{
    SelectTab1, SelectTab2, SelectTab3, SelectTab4, SelectTab5, SelectTab6, SelectTab7, SelectTab8,
    SelectTab9, register_core_commands, sync_keybindings,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, Styled, Task, Window, div, px,
};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    ConnectionState, LayoutNode, PaneId, SessionControlEvent, SessionId, SessionTarget,
    SplitDirection, TabId, TerminalSize,
};
use pawsh_plugin_api::{HostAction, HostEvent, PluginHost};
use pawsh_ui::window_chrome::render_client_resize_handles;
use pawsh_ui::{
    AnimatedPresence, HostActionSink, MotionPolicy, ResolvedTheme, UiExtensionRegistry,
    WorkspaceRenderView, host_action_sink,
};
use state::{CoreSessionMeta, CoreState, WorkspaceTab, layout_leaves};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// Root GPUI view assembling Core chrome and any active plugin contributions.
pub struct PawshWorkbench {
    pub state: CoreState,
    pub sessions: SessionManager,
    pub plugin_host: PluginHost,
    pub ui_extensions: UiExtensionRegistry,
    pub pane_views: HashMap<PaneId, Entity<TerminalPaneView>>,
    pub theme: Arc<ResolvedTheme>,
    pub motion: MotionPolicy,
    pub settings_motion: AnimatedPresence,
    pub focus_handle: FocusHandle,
    save_debounce_task: Option<Task<()>>,
    _control_pump_task: Task<()>,
}

impl PawshWorkbench {
    /// Constructs the live workbench, activates enabled plugins, binds dynamic keymaps,
    /// spawns the startup local shell, and starts the single unified control-event pump.
    pub fn new(
        config_store: ConfigStore,
        config: AppConfig,
        mut plugin_host: PluginHost,
        mut ui_extensions: UiExtensionRegistry,
        cli_opts: CliLaunchOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        register_core_commands(plugin_host.commands_mut());

        // Apply session-scoped CLI plugin overrides cleanly without permanently overwriting config.toml
        let mut effective_plugins_cfg = config.plugins.clone();
        if cli_opts.no_plugins {
            for desc in plugin_host.descriptors(&effective_plugins_cfg) {
                effective_plugins_cfg.set_enabled(desc.manifest.id.as_str(), false);
            }
        }
        for id in &cli_opts.enable_plugins {
            effective_plugins_cfg.set_enabled(id, true);
        }
        for id in &cli_opts.disable_plugins {
            effective_plugins_cfg.set_enabled(id, false);
        }

        // Activate configured domain plugins in soft-dependency order, then paired UI plugins.
        let root_dir = config_store.root_dir().to_path_buf();
        plugin_host.activate_configured(&effective_plugins_cfg, &root_dir);

        let mut startup_actions: Vec<HostAction> = Vec::new();
        for desc in plugin_host.descriptors(&effective_plugins_cfg) {
            if plugin_host.is_active(&desc.manifest.id) {
                let raw_cfg = effective_plugins_cfg.raw_settings(desc.manifest.id.as_str());
                startup_actions.extend(ui_extensions.activate(
                    &desc.manifest.id,
                    raw_cfg,
                    &root_dir,
                    window,
                    cx,
                ));
            }
        }

        // Dispatch plugin CLI flags to active plugins before computing initial appearance.
        for (flag, value) in &cli_opts.plugin_flags {
            let ev = HostEvent::CliFlag {
                flag: flag.clone(),
                value: value.clone(),
            };
            startup_actions.extend(plugin_host.dispatch_host_event(&ev));
            startup_actions.extend(ui_extensions.handle_event(&ev, window, cx));
        }

        sync_keybindings(plugin_host.commands(), cx);

        let theme = ui_extensions.resolve_appearance();
        let motion = ui_extensions.resolve_motion_policy();
        ui_extensions.apply_window_surface(window, theme.palette.is_light);

        let (state, initial_pane_id, initial_session_id) = CoreState::new(
            config_store,
            config,
            cli_opts.open_settings,
            cli_opts.settings_tab.clone(),
        );

        let (sessions, mut control_rx) =
            SessionManager::new().expect("failed to initialize Pawsh Tokio I/O runtime");

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let settings_motion = AnimatedPresence::new(state.settings_open, &motion);

        // Single unified low-frequency control event pump across all sessions (never PTY output!).
        let window_handle = window.window_handle();
        let control_pump_task = cx.spawn(async move |this, cx| {
            loop {
                let first = std::future::poll_fn(|wcx| control_rx.poll_recv(wcx)).await;
                let Some(first_ev) = first else {
                    break;
                };
                let mut batch = vec![first_ev];
                while let Ok(ev) = control_rx.try_recv() {
                    batch.push(ev);
                    if batch.len() >= 64 {
                        break;
                    }
                }

                let still_alive = window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.handle_control_event_batch(batch, window, cx);
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });

        let mut wb = Self {
            state,
            sessions,
            plugin_host,
            ui_extensions,
            pane_views: HashMap::new(),
            theme,
            motion,
            settings_motion,
            focus_handle,
            save_debounce_task: None,
            _control_pump_task: control_pump_task,
        };

        // Mount and spawn the startup local shell pane immediately.
        let initial_target = wb
            .state
            .sessions
            .get(&initial_session_id)
            .map(|m| m.target.clone())
            .unwrap_or_else(SessionTarget::local_default);
        let initial_size = TerminalSize::default();
        wb.create_and_start_pane(
            initial_pane_id,
            initial_session_id,
            initial_target,
            initial_size,
            true,
            true,
            window,
            cx,
        );

        // Apply any actions emitted during plugin startup or CLI flag dispatch.
        if !startup_actions.is_empty() {
            wb.dispatch_host_actions(startup_actions, window, cx);
        }

        // Optional `--cmd` startup shell command.
        if let Some(cmd) = cli_opts.initial_command {
            let cmd_bytes = format!("{cmd}\r").into_bytes();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let _ = this.update(cx, |wb, _cx| {
                    wb.sessions.write_bytes(initial_session_id, cmd_bytes);
                });
            })
            .detach();
        }

        wb
    }

    pub fn make_action_sink(&self, cx: &Context<Self>) -> HostActionSink {
        let weak = cx.weak_entity();
        host_action_sink(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.dispatch_host_action(action, window, cx);
            });
        })
    }

    fn make_terminal_settings_callback(&self, cx: &Context<Self>) -> CoreTerminalCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, _window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_core_terminal_action(action, cx);
            });
        })
    }

    /// Runs `f` with a freshly constructed read-only [`WorkspaceRenderView`] without
    /// duplicating view-model construction across actions, input, and render paths.
    pub fn with_render_view<R>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut UiExtensionRegistry,
            &WorkspaceRenderView<'_>,
            &mut Window,
            &mut gpui::App,
        ) -> R,
    ) -> R {
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            theme: &self.theme,
            motion: &self.motion,
            terminal_settings: &self.state.config.terminal,
            tabs: &tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_tab_ref().map(|t| t.focused_pane),
            active_session: active_session.as_ref(),
            all_sessions: &all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: Some(active_settings_tab.as_str()),
            reduce_motion: cx.reduce_motion(),
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &plugin_descriptors,
        };

        f(&mut self.ui_extensions, &view, window, cx)
    }

    /// Broadcasts a low-frequency [`HostEvent`] to subscribed domain and active UI plugins.
    pub fn broadcast_host_event(
        &mut self,
        event: &HostEvent,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        queue.extend(self.plugin_host.dispatch_host_event(event));
        queue.extend(self.ui_extensions.handle_event(event, window, cx));
    }

    /// Recomputes `Arc<ResolvedTheme>` + `MotionPolicy` from active plugins, updates the
    /// OS window backdrop (restoring Core opaque when no surface plugin is active), and pushes
    /// the new appearance to every isolated `TerminalPaneView`.
    pub fn refresh_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.ui_extensions.resolve_appearance();
        self.motion = self.ui_extensions.resolve_motion_policy();
        self.settings_motion.sync_policy(&self.motion);
        self.ui_extensions
            .apply_window_surface(window, self.theme.palette.is_light);
        self.push_appearance_to_all_panes(cx);
        cx.notify();
    }

    pub fn push_appearance_to_all_panes(&mut self, cx: &mut Context<Self>) {
        let theme = Arc::clone(&self.theme);
        let motion = self.motion;
        let term = self.state.config.terminal.clone();
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.update_appearance(
                    Arc::clone(&theme),
                    motion,
                    term.clone(),
                    bold_as_bright,
                    cx,
                );
            });
        }
    }

    pub fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.state.config.terminal.font_size + delta).clamp(10.0, 24.0);
        if (next - self.state.config.terminal.font_size).abs() > 0.01 {
            self.state.config.terminal.font_size = next;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    pub fn reset_font_zoom(&mut self, cx: &mut Context<Self>) {
        let base = self.state.base_font_size.clamp(10.0, 24.0);
        if (self.state.config.terminal.font_size - base).abs() > 0.01 {
            self.state.config.terminal.font_size = base;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    pub fn schedule_debounced_save(&mut self, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();

        let task = cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = store.save_config(&config) {
                        tracing::warn!(%err, "failed to save Pawsh config.toml");
                    }
                })
                .await;
        });
        self.save_debounce_task = Some(task);
    }

    #[allow(clippy::too_many_arguments)]
    fn create_and_start_pane(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: SessionTarget,
        initial_size: TerminalSize,
        focused: bool,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sink = self.make_action_sink(cx);
        let weak_wb = cx.weak_entity();
        let on_size_changed = Some(Rc::new(
            move |sid: SessionId, new_size: TerminalSize, cx: &mut gpui::App| {
                let _ = weak_wb.update(cx, |wb, cx| {
                    if let Some(meta) = wb.state.sessions.get_mut(&sid)
                        && meta.size != new_size
                    {
                        meta.size = new_size;
                        if wb.ui_extensions.has_bottom_bar() {
                            cx.notify();
                        }
                    }
                });
            },
        ) as crate::terminal_pane::ResizeNotifyCallback);

        let theme = Arc::clone(&self.theme);
        let terminal_settings = self.state.config.terminal.clone();
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let motion = self.motion;

        let pane_entity = cx.new(|cx| {
            TerminalPaneView::new(
                pane_id,
                session_id,
                initial_size,
                theme,
                terminal_settings,
                bold_as_bright,
                motion,
                focused,
                visible,
                sink,
                on_size_changed,
                cx,
            )
        });

        self.pane_views.insert(pane_id, pane_entity.clone());
        self.start_session_worker(pane_id, session_id, &target, initial_size, window, cx);
    }

    fn start_session_worker(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: &SessionTarget,
        initial_size: TerminalSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty_notify = Arc::new(Notify::new());
        let notify_clone = Arc::clone(&dirty_notify);
        let on_dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            notify_clone.notify_one();
        });

        let scrollback = self.state.config.terminal.scrollback_lines;
        match self.sessions.spawn_session(
            session_id,
            target,
            initial_size,
            scrollback,
            &self.plugin_host,
            on_dirty,
        ) {
            Ok(handle) => {
                if let Some(pane) = self.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |pane, cx| {
                        pane.bind_worker(handle, dirty_notify, cx);
                    });
                }
                let mut follow = VecDeque::new();
                self.broadcast_host_event(
                    &HostEvent::SessionOpened {
                        session_id,
                        target: target.clone(),
                    },
                    &mut follow,
                    window,
                    cx,
                );
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
            }
            Err(err) => {
                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                    meta.connection_state = ConnectionState::Failed {
                        error: err.to_string(),
                    };
                }
                cx.notify();
            }
        }
    }

    pub fn open_new_tab(
        &mut self,
        target: SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let initial_size = self
            .state
            .active_session_meta()
            .map(|m| m.size)
            .unwrap_or_default();

        let meta = CoreSessionMeta::new(session_id, target.clone(), initial_size);
        let tab = WorkspaceTab::single_pane(meta.title.clone(), pane_id, session_id);
        let tab_id = tab.id;

        self.state.sessions.insert(session_id, meta);
        self.state.tabs.push(tab);
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.terminal_ui.font_input_focused = false;

        self.create_and_start_pane(
            pane_id,
            session_id,
            target,
            initial_size,
            true,
            true,
            window,
            cx,
        );
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(&HostEvent::ActiveTabChanged(tab_id), &mut follow, window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        cx.notify();
    }

    pub fn split_pane_with_target(
        &mut self,
        target_pane: PaneId,
        direction: SplitDirection,
        target: SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_id = SessionId::new();
        let new_pane = PaneId::new();
        let initial_size = TerminalSize::default();
        let meta = CoreSessionMeta::new(session_id, target.clone(), initial_size);

        let mut split_ok = false;
        let mut target_tab_is_active = false;
        for tab in &mut self.state.tabs {
            if tab
                .layout
                .split_pane(target_pane, direction, new_pane, session_id)
            {
                tab.focused_pane = new_pane;
                target_tab_is_active = tab.id == self.state.active_tab;
                split_ok = true;
                break;
            }
        }
        if !split_ok {
            return;
        }

        self.state.sessions.insert(session_id, meta);
        self.state.zoomed_pane = None;

        self.create_and_start_pane(
            new_pane,
            session_id,
            target,
            initial_size,
            target_tab_is_active,
            target_tab_is_active,
            window,
            cx,
        );
        self.sync_all_pane_focus_and_visibility(cx);
        cx.notify();
    }

    pub fn close_pane_by_id(
        &mut self,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut found_tab_idx = None;
        let mut removed_session = None;
        let mut tab_became_empty = false;

        for (idx, tab) in self.state.tabs.iter_mut().enumerate() {
            if let Some(sid) = tab.layout.session_for_pane(pane_id) {
                found_tab_idx = Some(idx);
                removed_session = Some(sid);
                if tab.layout.pane_count() <= 1 {
                    tab_became_empty = true;
                } else {
                    let placeholder = LayoutNode::leaf(pane_id, sid);
                    let old_layout = std::mem::replace(&mut tab.layout, placeholder);
                    if let Some(Some(updated)) = old_layout.remove_pane(pane_id) {
                        tab.layout = updated;
                    } else {
                        tab_became_empty = true;
                    }
                    if tab.focused_pane == pane_id
                        && let Some((first_pane, _)) = layout_leaves(&tab.layout).first().copied()
                    {
                        tab.focused_pane = first_pane;
                    }
                }
                break;
            }
        }

        let Some(tab_idx) = found_tab_idx else {
            return;
        };

        if tab_became_empty {
            let tab_id = self.state.tabs[tab_idx].id;
            self.close_tab_by_id(tab_id, window, cx);
            return;
        }

        self.pane_views.remove(&pane_id);
        if self.state.zoomed_pane == Some(pane_id) {
            self.state.zoomed_pane = None;
        }
        if let Some(sid) = removed_session {
            self.sessions.close_session(sid);
            self.state.sessions.remove(&sid);
            let mut follow = VecDeque::new();
            self.broadcast_host_event(
                &HostEvent::SessionClosed { session_id: sid },
                &mut follow,
                window,
                cx,
            );
            if !follow.is_empty() {
                self.dispatch_host_actions(follow.into(), window, cx);
            }
        }
        self.sync_all_pane_focus_and_visibility(cx);
        cx.notify();
    }

    pub fn close_tab_by_id(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.state.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };

        let removed = self.state.tabs.remove(idx);
        let mut closed_sessions = Vec::new();
        for (pid, sid) in layout_leaves(&removed.layout) {
            self.pane_views.remove(&pid);
            self.sessions.close_session(sid);
            self.state.sessions.remove(&sid);
            if self.state.zoomed_pane == Some(pid) {
                self.state.zoomed_pane = None;
            }
            closed_sessions.push(sid);
        }

        let mut follow = VecDeque::new();
        for sid in closed_sessions {
            self.broadcast_host_event(
                &HostEvent::SessionClosed { session_id: sid },
                &mut follow,
                window,
                cx,
            );
        }

        if self.state.tabs.is_empty() {
            self.open_new_tab(SessionTarget::local_default(), window, cx);
        } else if self.state.active_tab == tab_id {
            let next_idx = idx.min(self.state.tabs.len() - 1);
            let next_id = self.state.tabs[next_idx].id;
            self.state.active_tab = next_id;
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(next_id),
                &mut follow,
                window,
                cx,
            );
        }

        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.sync_all_pane_focus_and_visibility(cx);
        cx.notify();
    }

    pub fn select_tab_by_id(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_tab == tab_id || !self.state.tabs.iter().any(|t| t.id == tab_id) {
            return;
        }
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(&HostEvent::ActiveTabChanged(tab_id), &mut follow, window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        cx.notify();
    }

    pub fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.tabs.len() <= 1 {
            return;
        }
        let Some(cur) = self
            .state
            .tabs
            .iter()
            .position(|t| t.id == self.state.active_tab)
        else {
            return;
        };
        let next = if forward {
            (cur + 1) % self.state.tabs.len()
        } else {
            (cur + self.state.tabs.len() - 1) % self.state.tabs.len()
        };
        let next_id = self.state.tabs[next].id;
        self.select_tab_by_id(next_id, window, cx);
    }

    pub fn focus_pane_by_id(
        &mut self,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        for tab in &mut self.state.tabs {
            if tab.layout.session_for_pane(pane_id).is_some() {
                if self.state.active_tab != tab.id {
                    self.state.active_tab = tab.id;
                    changed = true;
                }
                if tab.focused_pane != pane_id {
                    tab.focused_pane = pane_id;
                    changed = true;
                }
                break;
            }
        }
        if !changed {
            return;
        }
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::ActivePaneChanged(pane_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        cx.notify();
    }

    pub fn reconnect_session(
        &mut self,
        session_id: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((target, size)) = self
            .state
            .sessions
            .get(&session_id)
            .map(|m| (m.target.clone(), m.size))
        else {
            return;
        };

        let pane_id = self
            .state
            .tabs
            .iter()
            .flat_map(|t| layout_leaves(&t.layout))
            .find_map(|(pid, sid)| (sid == session_id).then_some(pid));
        let Some(pane_id) = pane_id else {
            return;
        };

        self.sessions.close_session(session_id);
        if let Some(meta) = self.state.sessions.get_mut(&session_id) {
            meta.connection_state = if target.is_local() {
                ConnectionState::Connected
            } else {
                ConnectionState::Connecting
            };
        }

        self.start_session_worker(pane_id, session_id, &target, size, window, cx);
        cx.notify();
    }

    pub fn sync_all_pane_focus_and_visibility(&mut self, cx: &mut Context<Self>) {
        let active_tab = self.state.active_tab;
        let zoomed = self.state.zoomed_pane;
        let focused_pane = self.state.active_tab_ref().map(|t| t.focused_pane);

        for tab in &self.state.tabs {
            let tab_visible = tab.id == active_tab;
            for (pid, _) in layout_leaves(&tab.layout) {
                let is_visible = tab_visible && (zoomed.is_none() || zoomed == Some(pid));
                let is_focused = tab_visible && focused_pane == Some(pid);
                if let Some(pane) = self.pane_views.get(&pid) {
                    pane.update(cx, |pane, cx| {
                        pane.set_focus_and_visibility(is_focused, is_visible, cx);
                    });
                }
            }
        }
    }

    pub fn sync_pane_scroll_suppression(&mut self, cx: &mut Context<Self>) {
        let suppress = self.state.active_overlay.is_some();
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, _cx| {
                pane.set_suppress_scroll(suppress);
            });
        }
    }

    fn handle_control_event_batch(
        &mut self,
        batch: Vec<(SessionId, SessionControlEvent)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut needs_notify = false;
        let mut follow = VecDeque::new();

        for (session_id, ev) in batch {
            match ev {
                SessionControlEvent::StateChanged(new_state) => {
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && meta.connection_state != new_state
                    {
                        meta.connection_state = new_state.clone();
                        needs_notify = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionStateChanged {
                            session_id,
                            state: new_state,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::TitleChanged(title) => {
                    if self.state.apply_session_title(session_id, title.clone()) {
                        needs_notify = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionTitleChanged { session_id, title },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::Bell => {
                    self.broadcast_host_event(
                        &HostEvent::SessionBell { session_id },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::PluginEvent(plugin_ev) => {
                    self.broadcast_host_event(
                        &HostEvent::SessionTransportEvent(plugin_ev),
                        &mut follow,
                        window,
                        cx,
                    );
                    needs_notify = true;
                }
                SessionControlEvent::Exited { code } => {
                    let reason = code.filter(|&c| c != 0).map(|c| format!("exit {c}"));
                    let next = ConnectionState::Disconnected { reason };
                    if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                        meta.connection_state = next.clone();
                        needs_notify = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionStateChanged {
                            session_id,
                            state: next,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::Error(msg) => {
                    let next = ConnectionState::Failed { error: msg };
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && !matches!(meta.connection_state, ConnectionState::Connected)
                    {
                        meta.connection_state = next.clone();
                        needs_notify = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionStateChanged {
                            session_id,
                            state: next,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
            }
        }

        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        if needs_notify {
            cx.notify();
        }
    }
}

impl Focusable for PawshWorkbench {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PawshWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sink = self.make_action_sink(cx);
        let term_cb = self.make_terminal_settings_callback(cx);
        let reduce_motion = cx.reduce_motion();

        let settings_progress = self
            .settings_motion
            .tick(window, &self.motion, reduce_motion);
        let show_settings = self.settings_motion.is_visible();

        // Build lightweight read-only workspace view once per workbench chrome render.
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            theme: &self.theme,
            motion: &self.motion,
            terminal_settings: &self.state.config.terminal,
            tabs: &tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_tab_ref().map(|t| t.focused_pane),
            active_session: active_session.as_ref(),
            all_sessions: &all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: Some(active_settings_tab.as_str()),
            reduce_motion,
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &plugin_descriptors,
        };

        // 1. Minimal 38px Core Titlebar + Plugin Slots
        let titlebar = titlebar::render_core_titlebar(&view, &self.ui_extensions, &sink);

        // 2. Active Plugin Sidebars (0 work when no sidebar plugin is active)
        let sidebars = self.ui_extensions.render_sidebars(&view, window, &sink);
        let sidebar_animating = sidebars.iter().any(|s| s.is_animating);
        for pane in self.pane_views.values() {
            pane.update(cx, |p, _cx| p.set_sidebar_animating(sidebar_animating));
        }

        // 3. Workspace Terminal Area: Plugin layout (e.g. Split Panes) OR Direct single TerminalPaneView
        let workspace_area: AnyElement = if let Some(active_tab) = self.state.active_tab_ref() {
            let layout_el = self.ui_extensions.render_workspace_layout(
                &active_tab.layout,
                active_tab.focused_pane,
                &view,
                &sink,
                &mut |pane_id, _session_id, _focused| {
                    if let Some(pane) = self.pane_views.get(&pane_id) {
                        pane.clone().into_any_element()
                    } else {
                        div().size_full().bg(self.theme.term_bg).into_any_element()
                    }
                },
            );

            if let Some(el) = layout_el {
                el
            } else if let Some(pane) = self.pane_views.get(&active_tab.focused_pane) {
                div()
                    .size_full()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .child(pane.clone())
                    .into_any_element()
            } else {
                div().size_full().bg(self.theme.term_bg).into_any_element()
            }
        } else {
            div().size_full().bg(self.theme.term_bg).into_any_element()
        };

        // 4. Core Preferences Slide-Over Drawer
        let settings_drawer = show_settings.then(|| {
            let panel = render_core_settings_drawer(
                &active_settings_tab,
                &self.state.terminal_ui,
                &view,
                &self.ui_extensions,
                &sink,
                &term_cb,
            );
            let animated_w = SETTINGS_PANEL_WIDTH * settings_progress;
            div()
                .w(px(animated_w))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden()
                .opacity(settings_progress.clamp(0.0, 1.0))
                .child(panel)
        });

        // 5. Optional Bottom Status Bar (completely omitted when `pawsh.status_bar` is disabled!)
        let bottom_bar = self.ui_extensions.render_bottom_bar(&view, &sink);

        // 6. Floating Popover & Modal Overlays (0 work when none active)
        let popover_el = self
            .state
            .active_popover
            .as_ref()
            .and_then(|id| self.ui_extensions.render_overlay(id, &view, &sink));

        let overlay_el = self
            .state
            .active_overlay
            .as_ref()
            .and_then(|id| self.ui_extensions.render_overlay(id, &view, &sink));

        // Assemble main workspace row
        let mut workspace_row = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .relative();

        for sb in sidebars {
            workspace_row = workspace_row.child(sb.element);
        }

        workspace_row = workspace_row.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .overflow_hidden()
                .child(workspace_area),
        );

        if let Some(drawer) = settings_drawer {
            workspace_row = workspace_row.child(drawer);
        }

        // Root window container with Core + dynamic plugin GPUI action bindings
        let mut root = div()
            .id("pawsh-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.theme.window_bg)
            .text_color(self.theme.text)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::act_quit))
            .on_action(cx.listener(Self::act_new_local_tab))
            .on_action(cx.listener(Self::act_close_tab))
            .on_action(cx.listener(Self::act_next_tab))
            .on_action(cx.listener(Self::act_prev_tab))
            .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.act_select_tab_index(0, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.act_select_tab_index(1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.act_select_tab_index(2, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.act_select_tab_index(3, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.act_select_tab_index(4, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.act_select_tab_index(5, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.act_select_tab_index(6, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.act_select_tab_index(7, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, w, cx| this.act_select_tab_index(8, w, cx)))
            .on_action(cx.listener(Self::act_toggle_settings))
            .on_action(cx.listener(Self::act_font_zoom_in))
            .on_action(cx.listener(Self::act_font_zoom_out))
            .on_action(cx.listener(Self::act_font_zoom_reset))
            .on_action(cx.listener(Self::act_copy))
            .on_action(cx.listener(Self::act_paste))
            .on_action(cx.listener(Self::act_clear_scrollback))
            .on_action(cx.listener(Self::act_scroll_page_up))
            .on_action(cx.listener(Self::act_scroll_page_down))
            .on_action(cx.listener(Self::act_scroll_to_bottom))
            .on_action(cx.listener(Self::act_dispatch_plugin_command))
            .child(titlebar)
            .child(workspace_row);

        if let Some(bar) = bottom_bar {
            root = root.child(bar);
        }

        if let Some(pop) = popover_el {
            let dismiss_sink = sink.clone();
            root = root.child(
                div()
                    .id("pawsh-popover-layer")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        dismiss_sink(HostAction::ClosePopover, window, cx);
                    })
                    .child(pop),
            );
        }

        if let Some(modal) = overlay_el {
            root = root.child(modal);
        }

        root.children(render_client_resize_handles(window))
    }
}
