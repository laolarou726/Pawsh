//! Modular root GPUI view (`PawshWorkbench`) coordinating Core tabs, isolated
//! `Entity<TerminalPaneView>` panes, `SessionManager`, `PluginHost`, and `UiExtensionRegistry`.
//!
//! **Performance isolation invariant:** PTY output bursts, cursor blink ticks, mouse drags,
//! and scrollback events update ONLY the target `Entity<TerminalPaneView>` and NEVER call
//! `cx.notify()` on `PawshWorkbench`. Root workbench re-renders ONLY on low-frequency
//! structural/chrome transitions (tab switch, title change, state change, settings, plugins).

pub mod actions;
pub mod input;
pub mod plugin_window;
pub mod state;
pub mod titlebar;

use crate::bootstrap::create_builtin_plugins;
use crate::cli::CliLaunchOptions;
use crate::core_settings::{
    CoreTerminalCallback, render_core_settings_modal, resolve_active_settings_tab,
};
use crate::i18n::init_app_i18n;
use crate::logging_init::LogRuntime;
use crate::oobe::{
    OobeFinishCallback, OobeLaunchConfig, OobeResult, OobeThemeOption, open_oobe_window,
};
use crate::power_monitor::{PowerMonitorGuard, PowerNetEvent, spawn_power_monitor};
use crate::session_manager::SessionManager;
use crate::terminal_pane::{FileHoverCallback, OverlaySyncCallback, TerminalPaneView};
use crate::workspace_hub::{AppSharedContext, WindowSessionEntry, WorkspaceHubState};
use actions::{
    OpenProfile1, OpenProfile2, OpenProfile3, OpenProfile4, OpenProfile5, OpenProfile6,
    OpenProfile7, OpenProfile8, OpenProfile9, SelectTab1, SelectTab2, SelectTab3, SelectTab4,
    SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9, register_core_commands,
    sync_keybindings, sync_local_profile_commands,
};
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled,
    Subscription, Task, Window, div, px, size,
};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    CONTROL_NETWORK_CHANGED, CONTROL_SYSTEM_WAKE, ConnectionState, EnvironmentVisualStyle,
    LayoutNode, NoticeLevel, PaneId, PluginId, RgbColor, RowHighlighter, SessionControlEvent,
    SessionId, SessionNotice, SessionTarget, SplitDirection, TabId, TerminalSize, ThemeTone,
    TransportControl, global_i18n,
};
use pawsh_plugin_api::{
    AsyncRuntimeService, HookFlags, HostAction, HostEvent, PluginHost, PluginState,
    TerminalBarDock, WorkspaceHub,
};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::widgets::overlay_shadow;
use pawsh_ui::window_chrome::{
    gpui_background_appearance, pawsh_window_options, render_client_resize_handles,
};
use pawsh_ui::{
    ActiveCursorContext, AnimatedPresence, HostActionSink, MotionPolicy, PaneOverlayContext,
    ResolvedTheme, SystemAccentWatcher, UiExtensionRegistry, WorkspaceRenderView, appearance_tone,
    detect_system_accent, host_action_sink, rgb_to_hsla, spawn_system_accent_watcher,
};
use plugin_window::PluginWindowView;
use state::{ActiveSessionNotice, CoreSessionMeta, CoreState, WorkspaceTab, layout_leaves};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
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
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    pub settings_motion: AnimatedPresence,
    pub focus_handle: FocusHandle,
    pub workspace_hub: Arc<WorkspaceHubState>,
    pub log_runtime: Arc<LogRuntime>,
    active_highlighter: Option<Arc<dyn RowHighlighter>>,
    last_seen_locale_rev: u64,
    save_debounce_task: Option<Task<()>>,
    notice_dismiss_task: Option<Task<()>>,
    profile_refresh_task: Option<Task<()>>,
    _appearance_sub: Subscription,
    _global_sub: Option<Subscription>,
    _control_pump_task: Task<()>,
    _power_monitor_task: Task<()>,
    _power_monitor_guard: PowerMonitorGuard,
    _system_accent_task: Task<()>,
    _system_accent_watcher: Option<SystemAccentWatcher>,
}

impl Drop for PawshWorkbench {
    fn drop(&mut self) {
        self.workspace_hub.unregister_window(self.state.window_id);
    }
}

impl PawshWorkbench {
    /// Constructs the live workbench, activates enabled plugins, binds dynamic keymaps,
    /// spawns the startup local shell, and starts the unified control-event & power monitors.
    pub fn new(
        config_store: ConfigStore,
        config: AppConfig,
        mut plugin_host: PluginHost,
        mut ui_extensions: UiExtensionRegistry,
        cli_opts: CliLaunchOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        init_app_i18n(config.ui.locale);
        register_core_commands(plugin_host.commands_mut());

        // Reuse shared process-wide Tokio runtime, WorkspaceHub, and LogRuntime when present.
        let (sessions, mut control_rx, workspace_hub, log_runtime, initial_locale_rev) =
            if cx.has_global::<AppSharedContext>() {
                let shared = cx.global::<AppSharedContext>();
                let (mgr, rx) = SessionManager::with_runtime(Arc::clone(&shared.runtime));
                (
                    mgr,
                    rx,
                    Arc::clone(&shared.workspace_hub),
                    Arc::clone(&shared.log_runtime),
                    shared.locale_revision,
                )
            } else {
                let (mgr, rx) =
                    SessionManager::new().expect("failed to initialize Pawsh Tokio I/O runtime");
                let log_dir = config.logging.effective_log_dir(config_store.root_dir());
                (
                    mgr,
                    rx,
                    Arc::new(WorkspaceHubState::new()),
                    LogRuntime::noop(log_dir, config.logging.enabled),
                    0,
                )
            };

        // Ensure core runtime services (`AsyncRuntimeService`, `Arc<dyn WorkspaceHub>`) are
        // registered BEFORE activating plugins so telemetry/broadcast/SFTP/tunnels resolve them.
        {
            let services = plugin_host.services();
            if !services.contains::<AsyncRuntimeService>() {
                services.register_core(Arc::new(AsyncRuntimeService(
                    sessions.runtime().handle().clone(),
                )));
            }
            if !services.contains::<Arc<dyn WorkspaceHub>>() {
                let trait_arc: Arc<dyn WorkspaceHub> = workspace_hub.clone();
                services.register_core(Arc::new(trait_arc));
            }
        }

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

        let system_tone = appearance_tone(window.appearance());
        let system_accent = detect_system_accent();
        let initial_appearance_ev = HostEvent::SystemAppearanceChanged { tone: system_tone };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_appearance_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_appearance_ev, window, cx));
        let initial_accent_ev = HostEvent::SystemAccentChanged {
            accent: system_accent,
        };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_accent_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_accent_ev, window, cx));

        let theme = ui_extensions.resolve_appearance_for(system_tone, system_accent);
        let motion = ui_extensions.resolve_motion_policy();
        let active_highlighter = ui_extensions.provide_row_highlighter();
        ui_extensions.apply_window_surface(window, theme.palette.is_light);

        let (state, initial_pane_id, initial_session_id) = CoreState::new(
            config_store,
            config,
            cli_opts.open_settings,
            cli_opts.settings_tab.clone(),
        );
        sync_local_profile_commands(plugin_host.commands_mut(), &state.local_profiles.profiles);

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let settings_motion = AnimatedPresence::new(state.settings_open, &motion);

        // Observe OS Light/Dark appearance changes live (Feature 2), also refreshing OS accent
        // color on platforms where appearance changes notify accent updates.
        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            let next_tone = appearance_tone(window.appearance());
            let next_accent = detect_system_accent();
            let tone_changed = this.system_tone != next_tone;
            let accent_changed = this.system_accent != next_accent;
            if tone_changed || accent_changed {
                let mut follow = VecDeque::new();
                if tone_changed {
                    this.system_tone = next_tone;
                    this.broadcast_host_event(
                        &HostEvent::SystemAppearanceChanged { tone: next_tone },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                if accent_changed {
                    this.system_accent = next_accent;
                    this.broadcast_host_event(
                        &HostEvent::SystemAccentChanged {
                            accent: next_accent,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                this.refresh_appearance(window, cx);
                if !follow.is_empty() {
                    this.dispatch_host_actions(follow.into(), window, cx);
                }
                Self::bump_shared_ui_revision(cx);
            }
        });

        // Observe cross-window global updates (live locale sync across multiple Pawsh windows).
        let global_sub = cx.has_global::<AppSharedContext>().then(|| {
            cx.observe_global::<AppSharedContext>(|this, cx| {
                let rev = cx.global::<AppSharedContext>().locale_revision;
                if rev != this.last_seen_locale_rev {
                    this.last_seen_locale_rev = rev;
                    this.ui_extensions.refresh_settings_tabs();
                    let active_locale = global_i18n().locale();
                    let _ = this
                        .plugin_host
                        .dispatch_host_event(&HostEvent::LocaleChanged(active_locale));
                }
                cx.notify();
            })
        });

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

        // Lightweight background OS sleep/wake & network-route change monitor (Feature 13).
        let (mut power_rx, power_guard) = spawn_power_monitor(sessions.runtime().handle());
        let power_window_handle = window.window_handle();
        let power_monitor_task = cx.spawn(async move |this, cx| {
            loop {
                let next = std::future::poll_fn(|wcx| power_rx.poll_recv(wcx)).await;
                let Some(ev) = next else {
                    break;
                };
                let still_alive = power_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.handle_power_net_event(ev, window, cx);
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });

        // Event-driven OS system accent color watcher (0% idle CPU on Windows via DWM registry notify).
        let (accent_tx, mut accent_rx) = tokio::sync::mpsc::unbounded_channel::<Option<RgbColor>>();
        let system_accent_watcher = Some(spawn_system_accent_watcher(move |next_accent| {
            let _ = accent_tx.send(next_accent);
        }));
        let accent_window_handle = window.window_handle();
        let system_accent_task = cx.spawn(async move |this, cx| {
            loop {
                let next = std::future::poll_fn(|wcx| accent_rx.poll_recv(wcx)).await;
                let Some(mut latest_accent) = next else {
                    break;
                };
                while let Ok(newer) = accent_rx.try_recv() {
                    latest_accent = newer;
                }
                let still_alive = accent_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.handle_system_accent_changed(latest_accent, window, cx);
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
            system_tone,
            system_accent,
            settings_motion,
            focus_handle,
            workspace_hub,
            log_runtime,
            active_highlighter,
            last_seen_locale_rev: initial_locale_rev,
            save_debounce_task: None,
            notice_dismiss_task: None,
            profile_refresh_task: None,
            _appearance_sub: appearance_sub,
            _global_sub: global_sub,
            _control_pump_task: control_pump_task,
            _power_monitor_task: power_monitor_task,
            _power_monitor_guard: power_guard,
            _system_accent_task: system_accent_task,
            _system_accent_watcher: system_accent_watcher,
        };

        // Mount and spawn the startup local shell pane immediately.
        let initial_target = wb
            .state
            .sessions
            .get(&initial_session_id)
            .map_or_else(|| wb.state.default_local_target(), |m| m.target.clone());
        let initial_size = TerminalSize::default();
        wb.create_and_start_pane(
            initial_pane_id,
            initial_session_id,
            &initial_target,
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

        // Kick off full local profile discovery (vswhere + wsl) off the UI thread.
        wb.refresh_local_profiles_async(cx);

        wb
    }

    /// Re-scans local terminal profiles (including `vswhere.exe` and `wsl.exe` on Windows)
    /// on a background thread and updates Core state + dynamic Command Palette entries.
    pub fn refresh_local_profiles_async(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let catalog = cx
                .background_executor()
                .spawn(async { pawsh_term::discover_local_profiles() })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.state.local_profiles != catalog {
                    wb.state.local_profiles = catalog;
                    sync_local_profile_commands(
                        wb.plugin_host.commands_mut(),
                        &wb.state.local_profiles.profiles,
                    );
                    cx.notify();
                }
            });
        });
        self.profile_refresh_task = Some(task);
    }

    pub fn make_action_sink(cx: &Context<Self>) -> HostActionSink {
        let weak = cx.weak_entity();
        host_action_sink(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.dispatch_host_action(action, window, cx);
            });
        })
    }

    fn make_terminal_settings_callback(cx: &Context<Self>) -> CoreTerminalCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_core_terminal_action(action, window, cx);
            });
        })
    }

    /// Resolves the [`EnvironmentVisualStyle`] for the active session (if any).
    fn resolve_active_env_style(&self) -> Option<EnvironmentVisualStyle> {
        let meta = self.state.active_session_meta()?;
        self.resolve_env_style_for_target(&meta.target)
    }

    fn resolve_env_style_for_target(
        &self,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        self.ui_extensions
            .resolve_environment_style(target)
            .map(|s| s.clamped())
    }

    /// Builds [`ActiveCursorContext`] for the currently focused terminal pane (read-only).
    fn build_active_cursor_context(&self, cx: &gpui::App) -> Option<ActiveCursorContext> {
        let (pane_id, session_id) = self.state.active_pane_and_session()?;
        let pane_entity = self.pane_views.get(&pane_id)?;
        let pane = pane_entity.read(cx);
        let in_alt_screen = pane.in_alt_screen();
        let wants_line = !in_alt_screen
            && self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE);
        let line_before_cursor = if wants_line {
            pane.active_line_before_cursor()
        } else {
            String::new()
        };
        let cwd = pane.snapshot().cwd.clone();
        Some(ActiveCursorContext {
            pane_id,
            session_id,
            pane_bounds: pane.bounds(),
            cursor_rect: pane.cursor_rect(),
            line_before_cursor,
            cwd,
            in_alt_screen,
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
        let i18n = global_i18n().snapshot();
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let active_cursor = self.build_active_cursor_context(cx);
        let active_env_style = self.resolve_active_env_style();
        let plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: &i18n,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
            terminal_settings: &self.state.config.terminal,
            tabs: &tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: active_env_style.as_ref(),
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
            services: self.plugin_host.services(),
        };

        f(&mut self.ui_extensions, &view, window, cx)
    }

    /// Read-only workspace view rendering helper invoked by standalone [`PluginWindowView`] windows.
    pub fn render_plugin_workspace_view_readonly(
        &self,
        plugin_id: &PluginId,
        view_id: &str,
        bound_session: Option<SessionId>,
        window: &Window,
        cx: &gpui::App,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let i18n = global_i18n().snapshot();
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let active_env_style = self.resolve_active_env_style();
        let plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: &i18n,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
            terminal_settings: &self.state.config.terminal,
            tabs: &tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: active_session.as_ref(),
            active_cursor: None,
            active_env_style: active_env_style.as_ref(),
            all_sessions: &all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: Some(active_settings_tab.as_str()),
            reduce_motion: cx.reduce_motion(),
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &plugin_descriptors,
            services: self.plugin_host.services(),
        };

        self.ui_extensions.render_workspace_view_for_plugin(
            plugin_id,
            view_id,
            bound_session,
            &view,
            sink,
        )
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

    /// Recomputes `Arc<ResolvedTheme>` + `MotionPolicy` from active plugins (honoring OS
    /// `system_tone` and `system_accent` for follow-system appearance), updates the OS window
    /// backdrop, and pushes the new appearance to every isolated `TerminalPaneView`.
    pub fn refresh_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self
            .ui_extensions
            .resolve_appearance_for(self.system_tone, self.system_accent);
        self.motion = self.ui_extensions.resolve_motion_policy();
        self.settings_motion.sync_policy(&self.motion);
        self.ui_extensions
            .apply_window_surface(window, self.theme.palette.is_light);
        self.push_appearance_to_all_panes(cx);
        cx.notify();
    }

    /// Applies a live OS system accent color update across domain/UI plugins, theme tokens,
    /// terminal panes, window surfaces, and sibling windows.
    fn handle_system_accent_changed(
        &mut self,
        next_accent: Option<RgbColor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.system_accent == next_accent {
            return;
        }
        self.system_accent = next_accent;
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::SystemAccentChanged {
                accent: next_accent,
            },
            &mut follow,
            window,
            cx,
        );
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        Self::bump_shared_ui_revision(cx);
    }

    /// Refreshes the active custom [`RowHighlighter`] and pushes it to all open terminal panes.
    pub fn refresh_highlighter(&mut self, cx: &mut Context<Self>) {
        self.active_highlighter = self.ui_extensions.provide_row_highlighter();
        let hl = self.active_highlighter.clone();
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_highlighter(hl.clone(), cx);
            });
        }
        cx.notify();
    }

    /// Re-evaluates [`EnvironmentVisualStyle`] across all open panes and titlebar chrome.
    pub fn refresh_environment_styles(&mut self, cx: &mut Context<Self>) {
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                let style = self
                    .state
                    .sessions
                    .get(&sid)
                    .and_then(|m| self.resolve_env_style_for_target(&m.target));
                if let Some(pane) = self.pane_views.get(&pid) {
                    pane.update(cx, |pane, cx| {
                        pane.set_env_style(style, cx);
                    });
                }
            }
        }
        cx.notify();
    }

    /// Immediately pulls the latest worker snapshot into the pane hosting `session_id`.
    pub fn refresh_pane_for_session(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        for pane in self.pane_views.values() {
            if pane.read(cx).session_id() == session_id {
                pane.update(cx, TerminalPaneView::refresh_snapshot_from_worker);
                break;
            }
        }
    }

    /// Publishes this window's live terminal panes into the process-wide [`WorkspaceHubState`].
    pub fn sync_workspace_hub(&self) {
        let window_id = self.state.window_id;
        let window_title = self
            .state
            .active_tab_ref()
            .map_or_else(|| "Pawsh".to_string(), |t| t.title.clone());

        let mut entries = Vec::new();
        for tab in &self.state.tabs {
            for (pane_id, session_id) in tab.terminal_leaves() {
                if let (Some(meta), Some(worker)) = (
                    self.state.sessions.get(&session_id),
                    self.sessions.get(session_id),
                ) {
                    entries.push(WindowSessionEntry {
                        info: WorkspaceHubState::make_target_info(
                            window_id,
                            window_title.clone(),
                            tab.id,
                            tab.title.clone(),
                            pane_id,
                            session_id,
                            meta.title.clone(),
                            meta.target.transport_id.clone(),
                            meta.target.env_tag.clone(),
                            matches!(meta.connection_state, ConnectionState::Connected),
                        ),
                        worker: worker.clone(),
                    });
                }
            }
        }
        self.workspace_hub.sync_window(window_id, entries);
    }

    /// Opens or focuses a plugin-contributed workspace tab (e.g. SSH Tunnels or SFTP).
    #[allow(clippy::too_many_arguments)]
    pub fn open_plugin_tab(
        &mut self,
        plugin_id: PluginId,
        view_id: String,
        title: String,
        icon_path: Option<String>,
        bound_session: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.state.tabs.iter().find(|t| {
            t.plugin_view.as_ref().is_some_and(|pv| {
                pv.plugin_id == plugin_id
                    && pv.view_id == view_id
                    && pv.bound_session == bound_session
            })
        }) {
            let tab_id = existing.id;
            self.select_tab_by_id(tab_id, window, cx);
            return;
        }

        let tab = WorkspaceTab::plugin_view(title, plugin_id, view_id, icon_path, bound_session);
        let tab_id = tab.id;
        self.state.tabs.push(tab);
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.terminal_ui.font_input_focused = false;
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::ActiveTabChanged(tab_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        cx.notify();
    }

    /// Opens a standalone GPUI OS window hosting a plugin's workspace view (e.g. standalone SFTP).
    #[allow(clippy::too_many_arguments)]
    pub fn open_plugin_window(
        &self,
        plugin_id: PluginId,
        view_id: String,
        title: String,
        bound_session: Option<SessionId>,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        let w = width.clamp(560.0, 1920.0);
        let h = height.clamp(420.0, 1400.0);
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        let bg_appearance = gpui_background_appearance(self.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options(bounds, bg_appearance);
        let owner = cx.weak_entity();

        let opening = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                PluginWindowView::new(owner, plugin_id, view_id, title, bound_session, window, cx)
            })
        });
        cx.spawn(async move |_this, _cx| {
            if let Err(err) = opening.await {
                tracing::warn!(?err, "failed to open standalone plugin window");
            }
        })
        .detach();
    }

    /// Opens the guided 4-step OOBE Setup Wizard from Preferences or Command Palette
    /// and applies any saved choices live onto this running workbench window.
    pub fn open_oobe_setup_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_popover = None;
        self.state.active_overlay = None;
        if self.state.settings_open {
            self.state.settings_open = false;
            self.settings_motion.set_open(false);
            self.state.terminal_ui.font_input_focused = false;
        }
        self.sync_pane_scroll_suppression(cx);
        cx.notify();

        let mut launch = OobeLaunchConfig::from_app_config(&self.state.config, self.system_tone);
        if let Some(accent) = self.system_accent {
            launch.system_accent = Some(accent);
        }
        let available_themes = launch.themes.clone();
        let main_window_handle = window.window_handle();
        let wb_weak = cx.weak_entity();

        let on_finish: OobeFinishCallback = Box::new(move |result, oobe_window, cx| {
            let themes_for_apply = available_themes.clone();
            let wb_for_apply = wb_weak.clone();
            oobe_window.remove_window();

            // Defer applying OOBE changes onto the main workbench window until after the OOBE
            // click/key handler unwinds so GPUI never sees nested window borrows.
            cx.spawn(async move |cx| {
                let _ = main_window_handle.update(cx, |_, main_window, cx| {
                    let _ = wb_for_apply.update(cx, |wb, cx| {
                        wb.apply_oobe_result_live(&result, &themes_for_apply, main_window, cx);
                    });
                });
            })
            .detach();
        });

        open_oobe_window(launch, on_finish, cx);
    }

    /// Applies a completed or skipped [`OobeResult`] live onto this running workbench window
    /// with zero restarts and zero compile-time coupling to optional plugin crates.
    pub fn apply_oobe_result_live(
        &mut self,
        result: &OobeResult,
        available_themes: &[OobeThemeOption],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if result.skipped {
            self.state.config.ui.oobe_completed = true;
            // Restore persisted locale in case the user previewed another language before skipping.
            let persisted = self.state.config.ui.resolved_locale();
            pawsh_core::set_global_locale(persisted);
            self.schedule_debounced_save(cx);
            cx.notify();
            return;
        }

        // 1. Persist customized theme overrides to `<config_root>/themes/<id>.toml` before
        //    reloading `pawsh.themes` so custom colors take effect immediately.
        let root_dir = self.state.config_store.root_dir().to_path_buf();
        result.persist_color_overrides(&root_dir, available_themes);

        // 2. Apply locale, cursor blink, plugin toggles, and `pawsh.themes` settings onto AppConfig.
        result.apply_to_app_config(&mut self.state.config);

        let mut follow = VecDeque::new();

        // 3. Apply locale live across Core + active plugins + peer windows.
        self.apply_locale_setting(self.state.config.ui.locale, &mut follow, window, cx);

        // 4. Synchronize all compiled/registered plugins live against the chosen OOBE states.
        let registered: Vec<(PluginId, bool)> = self
            .plugin_host
            .descriptors(&self.state.config.plugins)
            .into_iter()
            .map(|d| (d.manifest.id, d.state == PluginState::Active))
            .collect();

        for (plugin_id, was_active) in registered {
            let Some(&desired) = result.enabled_plugins.get(plugin_id.as_str()) else {
                continue;
            };
            if plugin_id.as_str() == "pawsh.themes" && desired && was_active {
                // Reload `pawsh.themes` cleanly to pick up updated active/dark/light theme IDs
                // and newly persisted `themes/<id>.toml` color overrides with zero plugin coupling.
                self.set_plugin_enabled_live(plugin_id.clone(), false, &mut follow, window, cx);
                self.set_plugin_enabled_live(plugin_id, true, &mut follow, window, cx);
            } else if desired != was_active {
                self.set_plugin_enabled_live(plugin_id, desired, &mut follow, window, cx);
            }
        }

        // 5. Refresh appearance, cursor blink, and persist updated configuration.
        self.refresh_appearance(window, cx);
        self.push_appearance_to_all_panes(cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.schedule_debounced_save(cx);
        Self::bump_shared_ui_revision(cx);
        cx.notify();
    }

    /// Opens an additional independent `PawshWorkbench` window sharing [`AppSharedContext`].
    pub fn open_new_workbench_window(&mut self, cx: &mut Context<Self>) {
        let config_store = self.state.config_store.clone();
        let config = self.state.config.clone();
        let cli_opts = if cx.has_global::<AppSharedContext>() {
            let mut opts = cx.global::<AppSharedContext>().cli_opts.clone();
            opts.initial_command = None;
            opts.open_settings = false;
            opts
        } else {
            CliLaunchOptions::default()
        };

        let mut plugin_host = PluginHost::with_global_i18n();
        let mut ui_extensions = UiExtensionRegistry::new();
        let (domain_plugins, ui_plugins) = create_builtin_plugins(config_store.root_dir());
        for plugin in domain_plugins {
            if let Err(err) = plugin_host.register(plugin) {
                tracing::warn!(%err, "failed to register domain plugin in new window");
            }
        }
        for ui_plugin in ui_plugins {
            ui_extensions.register(ui_plugin);
        }

        let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);
        let bg_appearance = gpui_background_appearance(self.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options(bounds, bg_appearance);

        let opening = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                PawshWorkbench::new(
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_this, _cx| {
            if let Err(err) = opening.await {
                tracing::warn!(?err, "failed to open new Pawsh window");
            }
        })
        .detach();
    }

    fn handle_power_net_event(
        &mut self,
        event: PowerNetEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut follow = VecDeque::new();
        match event {
            PowerNetEvent::SystemWake => {
                self.sessions
                    .broadcast_control_all(&TransportControl::new(CONTROL_SYSTEM_WAKE, ""));
                self.broadcast_host_event(&HostEvent::SystemWake, &mut follow, window, cx);
            }
            PowerNetEvent::NetworkChanged { online } => {
                let payload = if online { "online" } else { "offline" };
                self.sessions.broadcast_control_all(&TransportControl::new(
                    CONTROL_NETWORK_CHANGED,
                    payload,
                ));
                self.broadcast_host_event(
                    &HostEvent::NetworkChanged { online },
                    &mut follow,
                    window,
                    cx,
                );
            }
        }
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
    }

    fn show_session_notice(
        &mut self,
        session_id: SessionId,
        notice: SessionNotice,
        cx: &mut Context<Self>,
    ) {
        let ttl = match notice.level {
            NoticeLevel::Info | NoticeLevel::Success => Duration::from_millis(4500),
            NoticeLevel::Warning | NoticeLevel::Error => Duration::from_millis(6500),
        };
        let expires_at = Instant::now() + ttl;
        self.state.active_notice = Some(ActiveSessionNotice {
            session_id,
            notice,
            expires_at,
        });
        self.notice_dismiss_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ttl).await;
            let _ = this.update(cx, |wb, cx| {
                if wb
                    .state
                    .active_notice
                    .as_ref()
                    .is_some_and(|n| Instant::now() >= n.expires_at)
                {
                    wb.state.active_notice = None;
                    cx.notify();
                }
            });
        }));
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
        target: &SessionTarget,
        initial_size: TerminalSize,
        focused: bool,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sink = Self::make_action_sink(cx);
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
        let highlighter = self.active_highlighter.clone();
        let env_style = self.resolve_env_style_for_target(target);
        let is_local = target.is_local();

        let hover_wb = cx.weak_entity();
        let on_file_hover: Option<FileHoverCallback> = (!is_local).then(|| {
            Rc::new(
                move |pid: PaneId,
                      sid: SessionId,
                      hovering: bool,
                      count: usize,
                      window: &mut Window,
                      cx: &mut gpui::App| {
                    let _ = hover_wb.update(cx, |wb, cx| {
                        let mut follow = VecDeque::new();
                        wb.broadcast_host_event(
                            &HostEvent::ExternalFilesHover {
                                pane_id: pid,
                                session_id: sid,
                                hovering,
                                count,
                            },
                            &mut follow,
                            window,
                            cx,
                        );
                        if !follow.is_empty() {
                            wb.dispatch_host_actions(follow.into(), window, cx);
                        }
                        cx.notify();
                    });
                },
            ) as FileHoverCallback
        });

        let overlay_wb = cx.weak_entity();
        let on_overlay_sync: Option<OverlaySyncCallback> =
            Some(Rc::new(move |cx: &mut gpui::App| {
                let _ = overlay_wb.update(cx, |_wb, cx| {
                    cx.notify();
                });
            }));

        let pane_entity = cx.new(|cx| {
            let mut pane = TerminalPaneView::new(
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
            );
            pane.set_is_local(is_local);
            pane.set_on_file_hover(on_file_hover);
            pane.set_on_overlay_sync(on_overlay_sync);
            if highlighter.is_some() {
                pane.set_highlighter(highlighter, cx);
            }
            if env_style.is_some() {
                pane.set_env_style(env_style, cx);
            }
            pane
        });

        self.pane_views.insert(pane_id, pane_entity);
        self.start_session_worker(pane_id, session_id, target, initial_size, window, cx);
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
                self.sync_workspace_hub();
                Self::bump_shared_ui_revision(cx);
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
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let initial_size = self.state.active_session_meta().map_or_default(|m| m.size);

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
        self.broadcast_host_event(
            &HostEvent::ActiveTabChanged(tab_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        cx.notify();
    }

    pub fn split_pane_with_target(
        &mut self,
        target_pane: PaneId,
        direction: SplitDirection,
        target: &SessionTarget,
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
            if !tab.is_plugin_view()
                && tab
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
            if !tab.is_plugin_view()
                && let Some(sid) = tab.layout.session_for_pane(pane_id)
            {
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
            self.sync_workspace_hub();
            Self::bump_shared_ui_revision(cx);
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

    pub fn close_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.state.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };

        let removed = self.state.tabs.remove(idx);
        let mut closed_sessions = Vec::new();
        for (pid, sid) in removed.terminal_leaves() {
            self.pane_views.remove(&pid);
            self.sessions.close_session(sid);
            self.state.sessions.remove(&sid);
            if self.state.zoomed_pane == Some(pid) {
                self.state.zoomed_pane = None;
            }
            closed_sessions.push(sid);
        }
        self.sync_workspace_hub();
        Self::bump_shared_ui_revision(cx);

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
            let target = self.state.default_local_target();
            self.open_new_tab(&target, window, cx);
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

    pub fn select_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_tab == tab_id || !self.state.tabs.iter().any(|t| t.id == tab_id) {
            return;
        }
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.terminal_ui.font_input_focused = false;
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::ActiveTabChanged(tab_id),
            &mut follow,
            window,
            cx,
        );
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
        if self.state.terminal_ui.font_input_focused {
            self.state.terminal_ui.font_input_focused = false;
            changed = true;
        }
        for tab in &mut self.state.tabs {
            if !tab.is_plugin_view() && tab.layout.session_for_pane(pane_id).is_some() {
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
        if changed {
            self.sync_all_pane_focus_and_visibility(cx);
        }

        // Always emit `ActivePaneChanged` on explicit pane focus (including clicking the
        // already-focused terminal while a plugin bar input such as Broadcast holds focus).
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
        if changed {
            cx.notify();
        }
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
            .flat_map(WorkspaceTab::terminal_leaves)
            .find_map(|(pid, sid)| (sid == session_id).then_some(pid));
        let Some(pane_id) = pane_id else {
            return;
        };

        if let Some(meta) = self.state.sessions.get_mut(&session_id) {
            meta.connection_state = if target.is_local() {
                ConnectionState::Connected
            } else {
                ConnectionState::Connecting
            };
        }

        // Seamless hot-swap preserves 100% of terminal scrollback, grid, CWD, and OSC 133 blocks!
        if self
            .sessions
            .replace_transport(session_id, &target, &self.plugin_host)
            .is_err()
        {
            self.sessions.close_session(session_id);
            self.start_session_worker(pane_id, session_id, &target, size, window, cx);
        }
        self.sync_workspace_hub();
        Self::bump_shared_ui_revision(cx);
        cx.notify();
    }

    pub fn sync_all_pane_focus_and_visibility(&mut self, cx: &mut Context<Self>) {
        let active_tab = self.state.active_tab;
        let zoomed = self.state.zoomed_pane;
        let focused_pane = self.state.active_pane_and_session().map(|(pid, _)| pid);

        for tab in &self.state.tabs {
            let tab_visible = tab.id == active_tab && !tab.is_plugin_view();
            for (pid, _) in tab.terminal_leaves() {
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
        let suppress = self.state.active_overlay.is_some()
            || self.state.active_popover.is_some()
            || self.state.settings_open;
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
        let mut hub_dirty = false;
        let mut follow = VecDeque::new();

        for (session_id, ev) in batch {
            match ev {
                SessionControlEvent::StateChanged(new_state) => {
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && meta.connection_state != new_state
                    {
                        meta.connection_state = new_state.clone();
                        needs_notify = true;
                        hub_dirty = true;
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
                    if self.state.apply_session_title(session_id, &title) {
                        needs_notify = true;
                        hub_dirty = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionTitleChanged { session_id, title },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::CwdChanged(cwd) => {
                    self.broadcast_host_event(
                        &HostEvent::CwdChanged { session_id, cwd },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::CommandBlockChanged { block_id, marker } => {
                    self.broadcast_host_event(
                        &HostEvent::CommandBlockUpdated {
                            session_id,
                            block_id,
                            marker,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                    if self.ui_extensions.has_pane_overlays() {
                        needs_notify = true;
                    }
                }
                SessionControlEvent::Notice(notice) => {
                    self.show_session_notice(session_id, notice, cx);
                    needs_notify = true;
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
                        hub_dirty = true;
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
                        hub_dirty = true;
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

        if hub_dirty {
            self.sync_workspace_hub();
            Self::bump_shared_ui_revision(cx);
        }
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        if needs_notify {
            Self::bump_shared_ui_revision(cx);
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
        let sink = Self::make_action_sink(cx);
        let term_cb = Self::make_terminal_settings_callback(cx);
        let reduce_motion = cx.reduce_motion();

        // Build lightweight read-only workspace view once per workbench chrome render.
        let i18n = global_i18n().snapshot();
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let active_cursor = self.build_active_cursor_context(cx);
        let active_env_style = self.resolve_active_env_style();
        let plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: &i18n,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
            terminal_settings: &self.state.config.terminal,
            tabs: &tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: active_env_style.as_ref(),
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
            services: self.plugin_host.services(),
        };

        // 1. Minimal 38px Core Titlebar + Plugin Slots + Environment Isolation tint/badge
        let local_profiles_open = self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES);
        let titlebar =
            titlebar::render_core_titlebar(&view, &self.ui_extensions, local_profiles_open, &sink);

        // 2. Active Plugin Left Sidebars & Right Drawers (0 work when none active)
        let sidebars = self.ui_extensions.render_sidebars(&view, window, &sink);
        let right_drawers = self
            .ui_extensions
            .render_right_drawers(&view, window, &sink);
        let drawer_animating =
            sidebars.iter().any(|s| s.is_animating) || right_drawers.iter().any(|d| d.is_animating);
        for pane in self.pane_views.values() {
            pane.update(cx, |p, _cx| p.set_sidebar_animating(drawer_animating));
        }

        // 3. Top & Bottom Terminal Accessory Bars (e.g. Telemetry, Multi-Window Broadcast)
        let top_terminal_bars =
            self.ui_extensions
                .render_terminal_bar(TerminalBarDock::Top, &view, &sink);
        let bottom_terminal_bars =
            self.ui_extensions
                .render_terminal_bar(TerminalBarDock::Bottom, &view, &sink);

        // 4. Workspace Content Area: Plugin View Tab OR Terminal Layout with Per-Pane Overlays
        let has_pane_overlays = self.ui_extensions.has_pane_overlays();
        let padding = self.theme.surface_style.terminal_padding;
        let term_bg = self.theme.term_bg;
        let pane_views = &self.pane_views;
        let sessions_meta = &self.state.sessions;
        let ui_ext_ref = &self.ui_extensions;

        let render_leaf_with_overlays =
            |pane_id: PaneId, session_id: SessionId, focused: bool| -> AnyElement {
                let Some(pane_entity) = pane_views.get(&pane_id) else {
                    return div().size_full().bg(term_bg).into_any_element();
                };

                if !has_pane_overlays {
                    return pane_entity.clone().into_any_element();
                }

                let pane_ref = pane_entity.read(cx);
                let snap = pane_ref.snapshot().clone();
                let bounds = pane_ref.bounds();
                let cursor_rect = pane_ref.cursor_rect();
                let metrics = pane_ref.cell_metrics();
                let is_file_drag_over = pane_ref.is_file_drag_over();

                let overlays = if let Some(meta) = sessions_meta.get(&session_id) {
                    let pane_env = ui_ext_ref
                        .resolve_environment_style(&meta.target)
                        .map(|s| s.clamped());
                    let overlay_ctx = PaneOverlayContext {
                        pane_id,
                        session_id,
                        target: &meta.target,
                        pane_bounds: bounds,
                        cursor_rect,
                        cell_width: metrics.cell_width,
                        line_height: metrics.line_height,
                        padding,
                        visible_blocks: &snap.visible_blocks,
                        is_focused: focused,
                        is_file_drag_over,
                        active_env_style: pane_env.as_ref(),
                    };
                    ui_ext_ref.render_pane_overlay(&overlay_ctx, &view, &sink)
                } else {
                    Vec::new()
                };

                if overlays.is_empty() {
                    return pane_entity.clone().into_any_element();
                }

                div()
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .child(pane_entity.clone())
                    .children(overlays)
                    .into_any_element()
            };

        let workspace_area: AnyElement = if let Some(active_tab) = self.state.active_tab_ref() {
            if let Some(pv) = &active_tab.plugin_view {
                ui_ext_ref
                    .render_workspace_view_for_plugin(
                        &pv.plugin_id,
                        &pv.view_id,
                        pv.bound_session,
                        &view,
                        &sink,
                    )
                    .unwrap_or_else(|| {
                        div()
                            .size_full()
                            .bg(self.theme.window_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .text_color(self.theme.text_muted)
                            .child(i18n.t("core.plugin_view.unavailable").into_owned())
                            .into_any_element()
                    })
            } else {
                let mut leaf_fn = render_leaf_with_overlays;
                let layout_el = ui_ext_ref.render_workspace_layout(
                    &active_tab.layout,
                    active_tab.focused_pane,
                    &view,
                    &sink,
                    &mut leaf_fn,
                );

                if let Some(el) = layout_el {
                    el
                } else if let Some(sid) =
                    active_tab.layout.session_for_pane(active_tab.focused_pane)
                {
                    div()
                        .size_full()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .child(leaf_fn(active_tab.focused_pane, sid, true))
                        .into_any_element()
                } else {
                    div().size_full().bg(self.theme.term_bg).into_any_element()
                }
            }
        } else {
            div().size_full().bg(self.theme.term_bg).into_any_element()
        };

        // 5. Core Preferences Floating Centered Modal (never squeezes terminal or overflows tabs!)
        let settings_modal = self.state.settings_open.then(|| {
            render_core_settings_modal(
                &active_settings_tab,
                &self.state.terminal_ui,
                &self.state.config.ui,
                &self.state.config.logging,
                self.log_runtime.log_dir(),
                &self.state.local_profiles,
                &view,
                &self.ui_extensions,
                &sink,
                &term_cb,
            )
        });

        // 6. Optional Bottom Status Bar (completely omitted when `pawsh.status_bar` is disabled!)
        let bottom_bar = self.ui_extensions.render_bottom_bar(&view, &sink);

        // 7. Floating Popover & Modal Overlays (0 work when none active)
        let popover_el = if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|id| id.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            Some(titlebar::render_local_profiles_popover(
                &self.state.local_profiles,
                self.state.effective_default_profile_id(),
                &view,
                &sink,
            ))
        } else {
            self.state
                .active_popover
                .as_ref()
                .and_then(|id| self.ui_extensions.render_overlay(id, &view, &sink))
        };

        let overlay_el = self
            .state
            .active_overlay
            .as_ref()
            .and_then(|id| self.ui_extensions.render_overlay(id, &view, &sink));

        // 8. Responsive Simultaneous Panel Clamping: guarantee the terminal viewport never
        //    crushes below `min_center_w` even when SSH sidebar + SFTP right drawer are both open.
        let vp_w: f32 = view.viewport_size.width.into();
        let vp_h: f32 = view.viewport_size.height.into();
        let min_center_w = if vp_w >= 560.0 {
            240.0
        } else {
            (vp_w * 0.45).max(160.0)
        };
        let panel_budget = (vp_w - min_center_w).max(0.0);
        let (max_left_panel_w, max_right_panel_w) =
            match (!sidebars.is_empty(), !right_drawers.is_empty()) {
                (true, true) => {
                    let left_cap = (panel_budget * 0.38).clamp(160.0, 320.0).min(panel_budget);
                    let right_cap = (panel_budget - left_cap).max(0.0);
                    (left_cap, right_cap)
                }
                (true, false) => (panel_budget.min(360.0), 0.0),
                (false, true) => (0.0, panel_budget.min(540.0)),
                (false, false) => (0.0, 0.0),
            };

        // 9. Center column: bounded top bars + workspace viewport (+ top-right toast) + bounded bottom bars
        let mut center_col = div()
            .flex_1()
            .min_w(px(min_center_w))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .relative();

        for bar in top_terminal_bars {
            center_col =
                center_col.child(div().w_full().flex_shrink_0().overflow_hidden().child(bar));
        }

        let mut viewport_box = div()
            .flex_1()
            .min_h(px(120.0))
            .min_w(px(0.0))
            .w_full()
            .overflow_hidden()
            .relative()
            .child(workspace_area);

        // Subtle non-blocking seamless reconnect / session notice pill (Feature 13).
        // Anchored top-right inside the workspace viewport (clear of Telemetry top bar,
        // Broadcast bottom bar, bottom-right Env/SCP badges, and right scrollbar).
        if let Some(active_notice) = &self.state.active_notice {
            let notice = &active_notice.notice;
            let accent_rgb = match notice.level {
                NoticeLevel::Info => self.theme.palette.colors.accent,
                NoticeLevel::Success => self.theme.palette.colors.success,
                NoticeLevel::Warning => self.theme.palette.colors.warning,
                NoticeLevel::Error => self.theme.palette.colors.danger,
            };
            let weak_dismiss = cx.weak_entity();
            viewport_box = viewport_box.child(
                div()
                    .id("pawsh-session-notice-toast")
                    .absolute()
                    .top(px(12.0))
                    .right(px(18.0))
                    .max_w(px(360.0))
                    .px(px(11.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(self.theme.popover_bg)
                    .border_1()
                    .border_color(rgb_to_hsla(accent_rgb, 0.55))
                    .shadow(overlay_shadow(&self.theme))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb_to_hsla(accent_rgb, 1.0)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.5))
                            .text_color(self.theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(notice.message.clone()),
                    )
                    .child(
                        div()
                            .id("pawsh-notice-dismiss")
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(self.theme.control_hover_bg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _window, cx| {
                                let _ = weak_dismiss.update(cx, |wb, cx| {
                                    wb.state.active_notice = None;
                                    cx.notify();
                                });
                            })
                            .child(render_icon(IconName::Close, ICON_SM, self.theme.text_muted)),
                    ),
            );
        }

        center_col = center_col.child(viewport_box);

        if !bottom_terminal_bars.is_empty() {
            let max_bottom_h = (vp_h * 0.32).clamp(96.0, 180.0);
            let mut bottom_wrap = div()
                .w_full()
                .flex_shrink_0()
                .max_h(px(max_bottom_h))
                .overflow_hidden()
                .flex()
                .flex_col();
            for bar in bottom_terminal_bars {
                bottom_wrap = bottom_wrap.child(bar);
            }
            center_col = center_col.child(bottom_wrap);
        }

        // Assemble main workspace row: clamped left sidebars + center column + clamped right drawers
        let mut workspace_row = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .relative();

        for sb in sidebars {
            workspace_row = workspace_row.child(
                div()
                    .h_full()
                    .max_w(px(max_left_panel_w))
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .child(sb.element),
            );
        }

        workspace_row = workspace_row.child(center_col);

        for rd in right_drawers {
            workspace_row = workspace_row.child(
                div()
                    .h_full()
                    .max_w(px(max_right_panel_w))
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .child(rd.element),
            );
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
            .on_action(cx.listener(Self::act_toggle_local_profiles))
            .on_action(
                cx.listener(|this, _: &OpenProfile1, w, cx| this.act_open_profile_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile2, w, cx| this.act_open_profile_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile3, w, cx| this.act_open_profile_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile4, w, cx| this.act_open_profile_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile5, w, cx| this.act_open_profile_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile6, w, cx| this.act_open_profile_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile7, w, cx| this.act_open_profile_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile8, w, cx| this.act_open_profile_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile9, w, cx| this.act_open_profile_index(8, w, cx)),
            )
            .on_action(cx.listener(Self::act_new_window))
            .on_action(cx.listener(Self::act_close_tab))
            .on_action(cx.listener(Self::act_next_tab))
            .on_action(cx.listener(Self::act_prev_tab))
            .on_action(
                cx.listener(|this, _: &SelectTab1, w, cx| this.act_select_tab_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab2, w, cx| this.act_select_tab_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab3, w, cx| this.act_select_tab_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab4, w, cx| this.act_select_tab_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab5, w, cx| this.act_select_tab_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab6, w, cx| this.act_select_tab_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab7, w, cx| this.act_select_tab_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab8, w, cx| this.act_select_tab_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab9, w, cx| this.act_select_tab_index(8, w, cx)),
            )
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

        // Non-layout Visual Environment Isolation perimeter border strips (Feature 15):
        // painted absolutely so switching environments causes zero layout shift / SIGWINCH
        // and preserves edge-flush OS window controls.
        if let Some(env_style) = &active_env_style
            && let Some(border_rgb) = env_style.border_color
            && env_style.border_width_px > 0.1
        {
            let bw = px(env_style.border_width_px);
            let border_color = rgb_to_hsla(border_rgb, 0.78);
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(bw)
                        .bg(border_color),
                );
        }

        if let Some(modal) = settings_modal {
            root = root.child(modal);
        }

        if let Some(pop) = popover_el {
            let dismiss_left_sink = sink.clone();
            let dismiss_right_sink = sink.clone();
            root = root.child(
                div()
                    .id("pawsh-popover-layer")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        dismiss_left_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        dismiss_right_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(pop),
            );
        }

        if let Some(modal) = overlay_el {
            root = root.child(modal);
        }

        root.children(render_client_resize_handles(window))
    }
}
