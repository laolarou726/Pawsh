//! Multi-window lifecycle, plugin workspace tabs/windows, live OOBE setup wizard, workspace hub
//! publishing, OS power/network event forwarding, and session notice toast helpers for
//! [`PawshWorkbench`].

use super::plugin_window::PluginWindowView;
use super::services::NoticeToastItem;
use super::state::{ActiveSessionNotice, WorkspaceTab};
use super::workspace_persistence::resolve_startup_window_size;
use super::{PawshWorkbench, WorkbenchStartupMode, window_drag};
use crate::bootstrap::create_builtin_plugins;
use crate::cli::CliLaunchOptions;
use crate::oobe::{
    OobeFinishCallback, OobeLaunchConfig, OobeResult, OobeThemeOption, open_oobe_window,
};
use crate::power_monitor::PowerNetEvent;
use crate::terminal_pane::TerminalPaneView;
use crate::workspace_hub::{AppSharedContext, WindowSessionEntry, WorkspaceHubState};
use gpui_kit::{AnyWindowHandle, AppContext, Bounds, Context, Window, px, size};
use pawsh_config::NewSessionWorkingDirMode;
use pawsh_core::{
    CONTROL_NETWORK_CHANGED, CONTROL_SYSTEM_WAKE, ConnectionState, NoticeLevel, PluginId,
    SessionId, SessionNotice, SessionTarget, TabId, TransportControl,
};
use pawsh_plugin_api::{HostEvent, PluginHost, PluginState};
use pawsh_ui::UiExtensionRegistry;
use pawsh_ui::window_chrome::{
    gpui_background_appearance, pawsh_window_options, pawsh_window_options_on_display,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

impl PawshWorkbench {
    /// Dismisses the active session notice toast smoothly via [`pawsh_motion::PresenceSlot`].
    pub(crate) fn dismiss_active_notice(&mut self, cx: &mut Context<Self>) {
        self.state.active_notice = None;
        self.services.notice_dismiss_task = None;
        let now = cx.background_executor().now();
        self.chrome
            .notice_slot
            .set_target(None, now, &self.chrome.motion);
        cx.notify();
    }

    /// Immediately pulls the latest worker snapshot into the pane hosting `session_id`.
    pub fn refresh_pane_for_session(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        for pane in self.sessions.pane_views.values() {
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
                    self.sessions.manager.get(session_id),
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
                            self.resolve_env_style_for_session(session_id, &meta.target)
                                .map(|s| s.id)
                                .or_else(|| meta.target.env_tag.clone()),
                            matches!(meta.connection_state, ConnectionState::Connected),
                        ),
                        worker: worker.clone(),
                    });
                }
            }
        }
        self.services.workspace_hub.sync_window(window_id, entries);
        self.services.workspace_hub.sync_window_metadata(
            window_id,
            self.state.active_window_title(),
            self.state.tabs.len(),
        );
        self.sync_external_terminal_bridge_snapshot();
    }

    /// Closes every open plugin workspace tab owned by `plugin_id` (e.g. SSH Tunnels or SFTP)
    /// when that plugin is disabled live, ensuring at least one local tab remains open.
    pub(super) fn close_plugin_tabs_for(
        &mut self,
        plugin_id: &PluginId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plugin_tab_ids: Vec<TabId> = self
            .state
            .tabs
            .iter()
            .filter(|tab| {
                tab.plugin_view
                    .as_ref()
                    .is_some_and(|pv| pv.plugin_id == *plugin_id)
            })
            .map(|tab| tab.id)
            .collect();
        if plugin_tab_ids.is_empty() {
            return;
        }
        if plugin_tab_ids.len() == self.state.tabs.len() {
            let target = self.state.default_local_target();
            self.open_new_tab(&target, window, cx);
        }
        self.close_tabs_batch(&plugin_tab_ids, window, cx);
    }

    /// Closes any standalone [`PluginWindowView`] windows owned by `plugin_id` when that plugin
    /// is disabled live.
    pub(super) fn close_plugin_windows_for(
        plugin_id: &PluginId,
        current_window: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matching: Vec<gpui_kit::WindowHandle<PluginWindowView>> = cx
            .windows()
            .into_iter()
            .filter(|&handle| handle != current_window)
            .filter_map(|handle| handle.downcast::<PluginWindowView>())
            .filter(|pw_handle| {
                pw_handle
                    .read_with(cx, |pw, _| pw.plugin_id() == plugin_id)
                    .unwrap_or(false)
            })
            .collect();
        if matching.is_empty() {
            return;
        }
        window.defer(cx, move |_window, cx| {
            for handle in matching {
                let _ = handle.update(cx, |_, win, _| {
                    win.remove_window();
                });
            }
        });
    }

    /// Opens or focuses a plugin-contributed workspace tab (e.g. SSH Tunnels or SFTP).
    #[allow(
        clippy::too_many_arguments,
        reason = "plugin tab opener threads plugin identity, metadata, bound session, and GPUI context"
    )]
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
        if !self.services.ui_extensions.is_active(&plugin_id) {
            tracing::debug!(
                plugin = %plugin_id,
                view_id = %view_id,
                "ignoring OpenPluginTab for disabled plugin"
            );
            return;
        }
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
        self.state.set_active_tab(tab_id);
        self.state.zoomed_pane = None;
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
        self.state.keybindings_ui.search_focused = false;
        self.state.keybindings_ui.search_input.collapse_selection();
        self.state.workspace_ui.clear_input_focus();
        if let Some(drawer) = self.overlays.external_drawer.as_mut() {
            drawer.clear_input_focus();
        }
        self.layout.focus_handle.focus(window, cx);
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
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        cx.notify();
    }

    /// Opens a standalone GPUI OS window hosting a plugin's workspace view (e.g. standalone SFTP).
    #[allow(
        clippy::too_many_arguments,
        reason = "standalone plugin window opener threads plugin identity, dimensions, and GPUI context"
    )]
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
        if !self.services.ui_extensions.is_active(&plugin_id) {
            tracing::debug!(
                plugin = %plugin_id,
                view_id = %view_id,
                "ignoring OpenPluginWindow for disabled plugin"
            );
            return;
        }
        let w = width.clamp(560.0, 1920.0);
        let h = height.clamp(420.0, 1400.0);
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        let bg_appearance =
            gpui_background_appearance(self.chrome.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options(bounds, bg_appearance);
        let owner = cx.weak_entity();

        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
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
        self.set_active_popover(None, cx);
        self.set_active_overlay(None, cx);
        if self.state.settings_open {
            self.set_settings_open(false, cx);
        }
        cx.notify();

        let mut launch =
            OobeLaunchConfig::from_app_config(&self.state.config, self.chrome.system_tone);
        if launch.system_accent.is_none() {
            launch.system_accent = self.chrome.system_accent;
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
            let mut unused_queue = VecDeque::new();
            self.sync_active_locale(persisted, false, &mut unused_queue, window, cx);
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
            .services
            .plugin_host
            .descriptors(&self.state.config.plugins)
            .into_iter()
            .map(|d| (d.manifest.id, d.state == PluginState::Active))
            .collect();

        for (plugin_id, was_active) in registered {
            let Some(&desired) = result.enabled_plugins.get(plugin_id.as_str()) else {
                continue;
            };
            if matches!(plugin_id.as_str(), "pawsh.themes" | "pawsh.motion")
                && desired
                && was_active
            {
                // Reload `pawsh.themes` / `pawsh.motion` cleanly to pick up updated active theme,
                // newly persisted color overrides, or OOBE motion preset with zero plugin coupling.
                self.set_plugin_enabled_live(plugin_id.clone(), false, &mut follow, window, cx);
                self.set_plugin_enabled_live(plugin_id, true, &mut follow, window, cx);
            } else if plugin_id.as_str() == crate::oobe::OOBE_CLOUD_SYNC_PLUGIN_ID
                && desired
                && was_active
                && result.cloud_sync_available
            {
                // Notify live `pawsh.cloud_sync` of updated opt-in auto-sync settings without
                // deactivating or locking an already unlocked vault.
                if let Some(raw) = self
                    .state
                    .config
                    .plugins
                    .raw_settings(crate::oobe::OOBE_CLOUD_SYNC_PLUGIN_ID)
                    .cloned()
                {
                    self.services
                        .plugin_host
                        .notify_config_changed(&plugin_id, &raw);
                }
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
        self.bump_shared_appearance_revision(cx);
        cx.notify();
    }

    /// Opens an additional independent `PawshWorkbench` window sharing [`AppSharedContext`].
    pub fn open_new_workbench_window(
        &mut self,
        source_window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        let inherited_cwd = (self.state.config.terminal.new_session_working_dir_mode
            == NewSessionWorkingDirMode::ReuseCurrent)
            .then(|| self.active_local_working_dir(cx))
            .flatten();
        self.open_new_workbench_window_with_target(None, inherited_cwd, source_window, cx);
    }

    /// Restores the window if it is currently minimized to the OS system tray.
    pub fn restore_from_tray_if_needed(&mut self, window: &Window) {
        if self.chrome.system_tray.in_tray {
            self.chrome.system_tray.restore_from_tray(window);
        }
    }

    /// Opens an additional independent `PawshWorkbench` window initialized either with an explicit
    /// `initial_target` (SSH, container, local directory, etc.) or optional `initial_cwd`.
    pub fn open_new_workbench_window_with_target(
        &mut self,
        initial_target: Option<SessionTarget>,
        initial_cwd: Option<PathBuf>,
        source_window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        tracing::info!(
            source_window_id = %self.state.window_id,
            has_target = initial_target.is_some(),
            has_cwd = initial_cwd.is_some(),
            "opening new Pawsh workbench window"
        );
        let config_store = self.state.config_store.clone();
        let config = self.state.config.clone();
        #[cfg(feature = "external-plugins")]
        let shared_ext_host = cx
            .try_global::<AppSharedContext>()
            .and_then(|s| s.external_plugin_host.clone());
        let mut cli_opts = if cx.has_global::<AppSharedContext>() {
            cx.global::<AppSharedContext>()
                .cli_opts
                .for_secondary_window()
        } else {
            CliLaunchOptions::default()
        };
        if let Some(dir) = initial_cwd {
            cli_opts.initial_cwd = Some(dir);
        }

        let mut plugin_host = PluginHost::with_global_i18n();
        let mut ui_extensions = UiExtensionRegistry::new();
        let (domain_plugins, ui_plugins) = create_builtin_plugins(config_store.root_dir());
        for res in plugin_host.register_batch(domain_plugins) {
            if let Err(err) = res {
                tracing::warn!(%err, "failed to register domain plugin in new window");
            }
        }
        #[cfg(feature = "external-plugins")]
        if let Some(ref ext_host) = shared_ext_host
            && let Err(err) =
                crate::bootstrap::register_external_plugin_host(&mut plugin_host, ext_host)
        {
            tracing::warn!(%err, "failed to register external plugin runtime in new window");
        }
        ui_extensions.register_batch(ui_plugins);

        let default_win_size = resolve_startup_window_size(&self.state.config.window);
        let (bounds, display_id) = window_drag::resolve_cascaded_window_placement_with_default_size(
            source_window,
            default_win_size,
            cx,
        );
        let bg_appearance =
            gpui_background_appearance(self.chrome.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options_on_display(bounds, display_id, bg_appearance);
        let startup_mode = initial_target.map_or(
            WorkbenchStartupMode::Default,
            WorkbenchStartupMode::InitialTarget,
        );

        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                PawshWorkbench::new_with_startup(
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                    startup_mode,
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_this, cx| match opening.await {
            Ok((handle, _)) => {
                let _ = handle.update(cx, |_, new_win, _| {
                    new_win.activate_window();
                });
            }
            Err(err) => {
                tracing::warn!(?err, "failed to open new Pawsh window");
            }
        })
        .detach();
    }

    pub(super) fn handle_power_net_event(
        &mut self,
        event: PowerNetEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut follow = VecDeque::new();
        match event {
            PowerNetEvent::SystemWake => {
                self.sessions
                    .manager
                    .broadcast_control_all(&TransportControl::new(CONTROL_SYSTEM_WAKE, ""));
                self.broadcast_host_event(&HostEvent::SystemWake, &mut follow, window, cx);
            }
            PowerNetEvent::NetworkChanged { online } => {
                let payload = if online { "online" } else { "offline" };
                self.sessions
                    .manager
                    .broadcast_control_all(&TransportControl::new(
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

    pub(super) fn show_session_notice(
        &mut self,
        session_id: SessionId,
        notice: SessionNotice,
        cx: &mut Context<Self>,
    ) {
        match notice.level {
            NoticeLevel::Error => {
                tracing::error!(%session_id, notice = %notice.message, "session error notice");
            }
            NoticeLevel::Warning => {
                tracing::warn!(%session_id, notice = %notice.message, "session warning notice");
            }
            NoticeLevel::Info | NoticeLevel::Success => {
                tracing::debug!(%session_id, level = ?notice.level, notice = %notice.message, "session notice");
            }
        }
        let ttl = match notice.level {
            NoticeLevel::Info | NoticeLevel::Success => Duration::from_millis(4500),
            NoticeLevel::Warning | NoticeLevel::Error => Duration::from_millis(6500),
        };
        let expires_at = Instant::now() + ttl;
        self.chrome.notice_seq = self.chrome.notice_seq.saturating_add(1);
        let toast_item = NoticeToastItem {
            seq: self.chrome.notice_seq,
            message: notice.message.clone(),
            level: notice.level,
        };
        self.state.active_notice = Some(ActiveSessionNotice {
            session_id,
            notice,
            expires_at,
        });
        let now = cx.background_executor().now();
        self.chrome
            .notice_slot
            .set_target(Some(toast_item), now, &self.chrome.motion);
        self.services.notice_dismiss_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ttl).await;
            let _ = this.update(cx, |wb, cx| {
                if wb
                    .state
                    .active_notice
                    .as_ref()
                    .is_some_and(|n| Instant::now() >= n.expires_at)
                {
                    wb.dismiss_active_notice(cx);
                }
            });
        }));
        cx.notify();
    }
}
