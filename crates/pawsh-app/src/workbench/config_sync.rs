//! Always-on-top & Quake drop-down visor controllers, external config hot-reload,
//! cloud-sync live config application, and window close-confirmation lifecycle.

use super::close_confirm::{CloseConfirmAction, CloseConfirmCallback, CloseConfirmIntent};
use super::config_recovery_banner::{
    ConfigRecoveryAction, ConfigRecoveryCallback, format_recovery_detail,
    format_recovery_reload_error, open_config_file_in_os_editor,
};
use super::workspace_persistence::{capture_window_snapshot, persisted_bounds_from_window};
use super::{
    PawshWorkbench, a11y, any_other_workbench_visor_active, backdrop_blur, other_workbench_windows,
    quake_hotkey, window_modes,
};
use crate::i18n::{AppSettingsKey, WorkbenchKey};
use crate::workspace_hub::{AppSharedContext, SharedConfigWatchEvent};
use gpui_kit::{AnyWindowHandle, BorrowAppContext, Context, Entity, Window};
use pawsh_config::{AppConfig, ConfigWatchEvent, KeybindingPlatform, WindowCloseBehavior};
use pawsh_core::{NoticeLevel, PluginId, SessionId, SessionNotice};
use pawsh_plugin_api::{HostEvent, TabOrganizationProvider, TerminalProgressUpdate};
use pawsh_ui::ModifierCancelReason;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

impl PawshWorkbench {
    // --- P2.6 Window Modes (Always on Top & Quake Visor) ---

    pub(super) fn toggle_always_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.state.always_on_top;
        self.state.always_on_top = next;
        self.state.config.window.always_on_top = next;
        window_modes::apply_always_on_top(window, next, &self.chrome.window_alive, cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    /// Synchronizes the process-wide OS global Quake hotkey with the current Quake & keybindings
    /// configuration. Returns `true` when an OS-level global hotkey is live.
    pub(crate) fn sync_quake_global_hotkey(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        let Some(mgr) = cx
            .try_global::<AppSharedContext>()
            .and_then(|s| s.quake_hotkey_manager.as_ref())
        else {
            return false;
        };
        let chord = quake_hotkey::effective_quake_hotkey(
            &self.state.config.window.quake,
            &self.state.config.keybindings,
            KeybindingPlatform::current(),
        );
        let allow_x11 = window_modes::is_window_x11(window);
        mgr.sync(
            self.state.config.window.quake.enabled,
            chord.as_deref(),
            allow_x11,
        )
    }

    /// Returns `true` when hiding the Quake visor completely off the taskbar/window list is safe
    /// (because either the OS global hotkey is registered or macOS Dock reopen can summon it).
    pub(crate) fn quake_can_hide_completely(cx: &gpui_kit::App) -> bool {
        if cfg!(target_os = "macos") {
            return true;
        }
        cx.try_global::<AppSharedContext>()
            .and_then(|s| s.quake_hotkey_manager.as_ref())
            .is_some_and(|mgr| mgr.is_registered())
    }

    pub(super) fn apply_quake_layout(
        &mut self,
        window: &mut Window,
        visible: bool,
        cx: &gpui_kit::App,
    ) {
        self.apply_quake_layout_with_focus(window, visible, true, cx);
    }

    pub(super) fn apply_quake_layout_with_focus(
        &mut self,
        window: &mut Window,
        visible: bool,
        return_focus_to_prev_app: bool,
        cx: &gpui_kit::App,
    ) {
        let can_hide = Self::quake_can_hide_completely(cx);
        window_modes::apply_quake_window_geometry_with_focus(
            window,
            &self.state.config.window.quake,
            visible,
            can_hide,
            return_focus_to_prev_app,
            Some(&self.chrome.quake_controller.saved_macos_collection_behavior),
            &self.chrome.window_alive,
            cx,
        );
    }

    /// Synchronizes macOS's Dock icon visibility (`NSApplicationActivationPolicyAccessory` vs
    /// `Regular`) with `config.window.quake.enabled && config.window.quake.hide_dock_icon`.
    ///
    /// When exiting Quake mode, this always restores the Dock icon cleanly regardless of whether
    /// `hide_dock_icon` remains opted-in for the next time Quake mode is enabled.
    pub(crate) fn sync_macos_quake_dock_icon(&mut self, window: &Window, cx: &mut Context<Self>) {
        let should_hide_dock =
            self.state.config.window.quake.enabled && self.state.config.window.quake.hide_dock_icon;
        if window_modes::apply_macos_dock_icon_hidden(
            should_hide_dock,
            window,
            &self.chrome.window_alive,
            cx,
        ) && self.chrome.quake_controller.visor_active
            && self.chrome.quake_controller.visible
        {
            // macOS briefly deactivates the app when switching Regular -> Accessory; refresh the
            // summon grace window so that transition bounce never triggers `hide_on_blur`.
            self.chrome.quake_controller.mark_shown(Instant::now());
            self.services.quake_blur_recheck_task = None;
        }
    }

    /// Returns `true` when this window currently owns the active Quake drop-down visor.
    #[must_use]
    pub const fn is_quake_visor_active(&self) -> bool {
        self.chrome.quake_controller.visor_active
    }

    /// Returns `true` when this window currently owns a visible Quake visor with `hide_on_blur`
    /// active and no blocking modal, settings overlay, popover, or file transfer open.
    #[must_use]
    pub(crate) fn is_quake_blur_hide_eligible(&self) -> bool {
        self.chrome.quake_controller.visor_active
            && self.state.config.window.quake.enabled
            && self.state.config.window.quake.hide_on_blur
            && !self.chrome.quake_controller.keep_open_pinned
            && self.chrome.quake_controller.visible
            && !self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.active_popover.is_none()
            && !self.overlays.close_confirm_open
            && self.overlays.command_guard_pending.is_none()
            && self.overlays.mcp_approval_pending.is_none()
            && self.sessions.active_transfer.is_none()
            && !self.has_blocking_launch_modal()
    }

    /// Evaluates whether the Quake visor should auto-hide in response to a window deactivation,
    /// native macOS `NSApplicationDidResignActive` / `NSWorkspace` activation notification,
    /// Space transition, or post-grace deferred re-check.
    ///
    /// Returns `true` when the visor was hidden.
    pub fn handle_quake_blur(
        &mut self,
        reason: window_modes::QuakeBlurReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_quake_blur_hide_eligible() {
            return false;
        }

        let now = Instant::now();
        if let Some(remaining) = self.chrome.quake_controller.remaining_show_grace(now) {
            // If focus genuinely left during the summon grace window (e.g. quick click away or
            // Space transition blur that never re-focuses), schedule a single post-grace recheck
            // so the visor does not stay stranded on screen forever.
            let win_handle = window.window_handle();
            let delay = remaining + Duration::from_millis(25);
            self.services.quake_blur_recheck_task = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        let _ = wb.handle_quake_blur(
                            window_modes::QuakeBlurReason::PostGraceRecheck,
                            window,
                            cx,
                        );
                    });
                });
            }));
            tracing::debug!(
                ?reason,
                remaining_ms = remaining.as_millis(),
                "deferred Quake blur-hide recheck until summon grace window expires"
            );
            return false;
        }

        let should_hide = match reason {
            window_modes::QuakeBlurReason::SpaceChanged => {
                !window_modes::is_native_window_on_active_space(window)
                    || window_modes::is_native_window_blurred_to_external_app(window)
            }
            window_modes::QuakeBlurReason::PostGraceRecheck => {
                #[cfg(target_os = "macos")]
                {
                    window_modes::is_native_window_blurred_to_external_app(window)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    !window.is_window_active()
                        && window_modes::is_native_window_blurred_to_external_app(window)
                }
            }
            window_modes::QuakeBlurReason::WindowDeactivated
            | window_modes::QuakeBlurReason::AppDeactivated => {
                window_modes::is_native_window_blurred_to_external_app(window)
            }
        };

        if !should_hide {
            tracing::debug!(
                ?reason,
                window_active = window.is_window_active(),
                "skipped Quake blur-hide because focus remained within Pawsh"
            );
            return false;
        }

        tracing::debug!(?reason, "auto-hiding Quake visor on focus loss");
        self.services.quake_blur_recheck_task = None;
        self.chrome.quake_controller.visible = false;
        self.layout.last_terminal_ime_focus = None;
        self.apply_quake_layout_with_focus(window, false, false, cx);
        cx.notify();
        true
    }

    /// Enables or disables Quake visor mode on this window, saving/restoring normal window
    /// bounds, synchronizing the OS global hotkey, and updating window level & geometry.
    pub(crate) fn set_quake_enabled(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services.quake_blur_recheck_task = None;
        if enabled {
            if !self.chrome.quake_controller.visor_active
                && self.chrome.quake_controller.saved_normal_bounds.is_none()
            {
                self.chrome.quake_controller.saved_normal_bounds =
                    Some(persisted_bounds_from_window(window));
            }
            self.state.config.window.quake.enabled = true;
            self.chrome.quake_controller.visor_active = true;
            self.chrome.quake_controller.mark_shown(Instant::now());
            self.sync_quake_global_hotkey(window, cx);
            self.sync_macos_quake_dock_icon(window, cx);
            self.apply_quake_layout(window, true, cx);
        } else {
            let was_visor = self.chrome.quake_controller.visor_active;
            self.state.config.window.quake.enabled = false;
            self.chrome.quake_controller.visor_active = false;
            self.chrome.quake_controller.visible = true;
            self.chrome.quake_controller.keep_open_pinned = false;
            self.chrome.quake_controller.saved_pre_zen_layout = None;
            self.sync_quake_global_hotkey(window, cx);
            self.sync_macos_quake_dock_icon(window, cx);
            if was_visor {
                let saved = self.chrome.quake_controller.saved_normal_bounds.take();
                window_modes::restore_normal_window_geometry(
                    window,
                    saved,
                    self.state.always_on_top,
                    Some(&self.chrome.quake_controller.saved_macos_collection_behavior),
                    &self.chrome.window_alive,
                    cx,
                );
            } else {
                // If Quake mode was disabled from a secondary window, also exit visor mode on
                // whichever sibling window currently owns the Quake visor.
                let other_visors: Vec<(AnyWindowHandle, Entity<Self>)> =
                    other_workbench_windows(window.window_handle(), cx)
                        .into_iter()
                        .filter(|(_, wb)| wb.read(cx).chrome.quake_controller.visor_active)
                        .collect();
                if !other_visors.is_empty() {
                    cx.spawn(async move |_, cx| {
                        for (handle, wb) in other_visors {
                            let _ = handle.update(cx, |_, other_win, cx| {
                                wb.update(cx, |other_wb, cx| {
                                    other_wb.set_quake_enabled(false, other_win, cx);
                                    cx.notify();
                                });
                            });
                        }
                    })
                    .detach();
                }
            }
        }
        self.resync_keybindings(cx);
    }

    /// Toggles the Quake visor window, coalescing duplicate global/in-window deliveries and
    /// reconciling native OS minimized/hidden state. Returns the resulting visibility.
    pub fn toggle_quake_window_with_source(
        &mut self,
        _from_global_hotkey: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = Instant::now();
        if self.chrome.quake_controller.should_debounce_toggle(now) {
            return self.chrome.quake_controller.visible;
        }
        if !self.state.config.window.quake.enabled || !self.chrome.quake_controller.visor_active {
            self.set_quake_enabled(true, window, cx);
            self.schedule_debounced_save(cx);
            cx.notify();
            return true;
        }
        let _ = self.sync_quake_global_hotkey(window, cx);
        let currently_hidden = !self.chrome.quake_controller.visible
            || window_modes::is_native_window_hidden_or_minimized(window);
        let next_visible = currently_hidden;
        self.services.quake_blur_recheck_task = None;
        if next_visible {
            self.chrome.quake_controller.mark_shown(now);
            self.apply_quake_layout(window, true, cx);
        } else {
            self.chrome.quake_controller.visible = false;
            self.layout.last_terminal_ime_focus = None;
            self.apply_quake_layout(window, false, cx);
        }
        cx.notify();
        next_visible
    }

    pub(super) fn toggle_quake_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.toggle_quake_window_with_source(false, window, cx);
    }

    /// Unhides and focuses this window when it is a hidden Quake visor (invoked by macOS Dock
    /// reopen, notification clicks, URL opens, and IPC commands).
    pub fn ensure_quake_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.wake_hidden_quake_if_needed(window, cx);
    }

    /// Unhides and focuses this window if and only if it owns an active Quake visor that is
    /// currently hidden or minimized. Returns `true` when the visor was woken.
    pub fn wake_hidden_quake_if_needed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.chrome.quake_controller.visor_active
            && (!self.chrome.quake_controller.visible
                || window_modes::is_native_window_hidden_or_minimized(window))
        {
            self.services.quake_blur_recheck_task = None;
            self.chrome.quake_controller.mark_shown(Instant::now());
            self.apply_quake_layout(window, true, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    // --- P0.7 External Configuration Hot-Reload & P1.2 Config Recovery ---

    pub(crate) fn sync_config_recovery_a11y(&mut self) {
        let Some(recovery) = self.chrome.config_recovery.clone() else {
            a11y::sync_config_recovery_a11y(&mut self.overlays.a11y, None);
            return;
        };
        let i18n = self.i18n_snapshot();
        let detail = format_recovery_detail(&recovery, &i18n);
        let banner_label = i18n.fmt(WorkbenchKey::config_recovery_banner_a11y(detail.as_str()));
        let open_label = i18n.msg(WorkbenchKey::ConfigRecoveryOpenFile);
        let reload_label = i18n.msg(WorkbenchKey::ConfigRecoveryReload);
        let reset_label = i18n.msg(WorkbenchKey::ConfigRecoveryReset);
        a11y::sync_config_recovery_a11y(
            &mut self.overlays.a11y,
            Some(a11y::ConfigRecoveryA11yLabels {
                banner_label: banner_label.as_str(),
                open_file_label: open_label.as_str(),
                reload_label: reload_label.as_str(),
                reset_label: reset_label.as_str(),
                busy: self.chrome.config_recovery_busy,
            }),
        );
    }

    pub(crate) fn sync_update_rollback_a11y(&mut self) {
        let Some(notice) = self.services.updater.snapshot().rollback_notice else {
            a11y::sync_update_rollback_a11y(&mut self.overlays.a11y, None);
            return;
        };
        let i18n = self.i18n_snapshot();
        let detail = super::update_rollback_banner::format_rollback_detail(&notice, &i18n);
        let banner_label = i18n.fmt(WorkbenchKey::update_rollback_banner_a11y(detail.as_str()));
        let releases_label = i18n.msg(WorkbenchKey::UpdateRollbackViewReleases);
        let dismiss_label = i18n.msg(WorkbenchKey::UpdateRollbackDismiss);
        a11y::sync_update_rollback_a11y(
            &mut self.overlays.a11y,
            Some(a11y::UpdateRollbackA11yLabels {
                banner: banner_label.as_str(),
                view_releases: releases_label.as_str(),
                dismiss: dismiss_label.as_str(),
            }),
        );
    }

    pub(crate) fn announce_config_recovery_alert(&mut self) {
        if let Some(recovery) = self.chrome.config_recovery.clone() {
            let i18n = self.i18n_snapshot();
            let detail = format_recovery_detail(&recovery, &i18n);
            let msg = i18n.fmt(WorkbenchKey::config_recovery_banner_a11y(detail.as_str()));
            a11y::announce_config_recovery(&self.overlays.a11y, msg.as_str(), true);
        }
    }

    pub(super) fn publish_config_watch_event_to_siblings(
        &mut self,
        event: ConfigWatchEvent,
        cx: &mut Context<Self>,
    ) {
        if cx.has_global::<AppSharedContext>() {
            let mut next_watch_rev = self.services.last_seen_config_watch_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.publish_config_watch_event(event);
                next_watch_rev = shared.config_watch_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_config_watch_rev = next_watch_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }
    }

    pub(super) fn apply_reloaded_config(
        &mut self,
        next_cfg: &AppConfig,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next_cfg = next_cfg.clamped();
        let prev_locale = self.state.config.ui.locale;
        let prev_plugins = self.state.config.plugins.clone();
        let prev_always_on_top = self.state.config.window.always_on_top;
        let prev_quake = self.state.config.window.quake.clone();
        let prev_auto_ime = self.state.config.terminal.auto_switch_ime_to_english;

        self.services.suppress_config_saved_event = true;
        self.state.config = next_cfg;
        self.layout
            .panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.sync_local_profile_appearances();
        self.state.base_font_size = self.state.config.terminal.font_size;
        self.state.terminal_ui.bold_as_bright = self.state.config.terminal.bold_as_bright;
        self.state
            .terminal_ui
            .sync_inputs_from_terminal(&self.state.config.terminal);
        self.state.always_on_top = self.state.config.window.always_on_top;

        self.services.last_sync_config_hash = None;
        self.services.last_sync_baseline_config = Some(self.state.config.clone());
        let _ = self
            .services
            .settings_snapshot_mirror
            .write()
            .update_lazy(self.state.config.clone());

        // Live-apply logging & updater preferences.
        self.services
            .log_runtime
            .set_enabled(self.state.config.logging.enabled);
        self.services
            .log_runtime
            .set_level(self.state.config.logging.level);
        self.services
            .log_runtime
            .update_rotation(&self.state.config.logging);
        match self.services.log_runtime.set_log_dir(
            &self.state.config.logging,
            self.state.config_store.root_dir(),
        ) {
            Ok(_) => {
                self.state.terminal_ui.log_dir_error = None;
            }
            Err(err) => {
                tracing::warn!(%err, "failed to switch log directory on config reload");
                let i18n = self.i18n_snapshot();
                let err_msg = err.to_string();
                self.state.terminal_ui.log_dir_error =
                    Some(i18n.fmt(AppSettingsKey::logging_dir_invalid(err_msg.as_str())));
            }
        }
        self.state
            .terminal_ui
            .sync_inputs_from_logging(&self.state.config.logging);
        self.services
            .updater
            .update_settings(&self.state.config.update);

        let mut follow = VecDeque::new();
        if self.state.config.ui.locale != prev_locale {
            let resolved = self.state.config.ui.resolved_locale();
            self.sync_active_locale(resolved, true, &mut follow, window, cx);
        }
        if self.should_poll_foreground_process() {
            self.services.fg_cmd_poll_notify.notify_one();
        }

        // Apply plugin enable/disable diffs and per-plugin config updates.
        let descriptors = self
            .services
            .plugin_host
            .descriptors(&self.state.config.plugins);
        for desc in descriptors {
            let pid_str = desc.manifest.id.as_str();
            let was_enabled = prev_plugins.is_enabled(pid_str, desc.manifest.enabled_by_default);
            let now_enabled = self
                .state
                .config
                .plugins
                .is_enabled(pid_str, desc.manifest.enabled_by_default);
            if was_enabled != now_enabled {
                self.set_plugin_enabled_live(
                    desc.manifest.id.clone(),
                    now_enabled,
                    &mut follow,
                    window,
                    cx,
                );
            }
        }
        let updated_settings: Vec<(String, toml::Value)> = self
            .state
            .config
            .plugins
            .settings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (pid_str, val) in updated_settings {
            if prev_plugins.raw_settings(&pid_str) != Some(&val) {
                self.services
                    .plugin_host
                    .notify_config_changed(&PluginId::from(pid_str.as_str()), &val);
            }
        }

        self.state
            .workspace_ui
            .sync_inputs_from_window(&self.state.config.window);
        self.state.workspace_ui.mcp_server_enabled =
            crate::mcp_server::read_mcp_server_config(&self.state.config).enabled;
        if self.state.always_on_top != prev_always_on_top {
            window_modes::apply_always_on_top(
                window,
                self.state.always_on_top,
                &self.chrome.window_alive,
                cx,
            );
        }
        if self.state.config.window.quake != prev_quake {
            let now_enabled = self.state.config.window.quake.enabled;
            if now_enabled == prev_quake.enabled {
                if self.state.config.window.quake.hide_dock_icon != prev_quake.hide_dock_icon {
                    self.sync_macos_quake_dock_icon(window, cx);
                }
                if self.chrome.quake_controller.visor_active {
                    self.sync_quake_global_hotkey(window, cx);
                    let geom_changed = self.state.config.window.quake.edge != prev_quake.edge
                        || self.state.config.window.quake.height_percent
                            != prev_quake.height_percent
                        || self.state.config.window.quake.width_percent != prev_quake.width_percent
                        || self.state.config.window.quake.edge_margin_px
                            != prev_quake.edge_margin_px
                        || self.state.config.window.quake.monitor != prev_quake.monitor;
                    if geom_changed && self.chrome.quake_controller.visible {
                        self.chrome.quake_controller.mark_shown(Instant::now());
                        self.apply_quake_layout(window, true, cx);
                    }
                }
            } else if now_enabled {
                if self.chrome.quake_controller.visor_active
                    || !any_other_workbench_visor_active(window.window_handle(), cx)
                {
                    self.set_quake_enabled(true, window, cx);
                }
            } else {
                self.set_quake_enabled(false, window, cx);
            }
        } else if self.chrome.quake_controller.visor_active {
            self.sync_quake_global_hotkey(window, cx);
        }
        self.sessions
            .manager
            .set_scrollback_all(self.state.config.terminal.scrollback_lines);
        self.sessions
            .manager
            .set_auto_shell_integration(self.state.config.terminal.shell_integration.is_auto());
        self.sync_history_settings_to_service_and_panes(cx);
        self.sessions
            .manager
            .set_terminal_term(self.state.config.terminal.effective_term());
        self.sessions
            .manager
            .set_word_separators_all(self.state.config.terminal.word_separators.clone());
        self.sessions
            .manager
            .set_ambiguous_width_all(self.state.config.terminal.ambiguous_width);
        self.resync_keybindings(cx);
        self.sync_panel_dock_commands();
        self.refresh_appearance(window, cx);
        self.refresh_highlighter(cx);
        self.refresh_environment_styles(cx);
        self.sync_all_session_watermarks(cx);
        self.sync_all_pane_scrollbars(cx);
        self.sync_window_title(window);
        if self.state.config.terminal.auto_switch_ime_to_english != prev_auto_ime {
            self.layout.last_terminal_ime_focus = None;
            self.sync_terminal_auto_ime(window, cx);
        }
        self.broadcast_host_event(
            &HostEvent::ConfigReloadedExternally { revision },
            &mut follow,
            window,
            cx,
        );
        self.broadcast_host_event(&HostEvent::AppearanceChanged, &mut follow, window, cx);
        self.broadcast_host_event(&HostEvent::TerminalConfigChanged, &mut follow, window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.services.suppress_config_saved_event = false;
    }

    pub(super) fn apply_external_config_watch_event(
        &mut self,
        event: &SharedConfigWatchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SharedConfigWatchEvent::ConfigReloaded { revision, config } => {
                let was_in_recovery = self.chrome.config_recovery.is_some();
                self.chrome.config_recovery = self.state.config_store.recovery_state();
                self.apply_reloaded_config(config.as_ref(), *revision, window, cx);
                self.sync_config_recovery_a11y();
                self.refresh_config_load_report();
                if self.should_show_unknown_keys_banner() {
                    self.announce_unknown_keys_warning();
                }
                if was_in_recovery && self.chrome.config_recovery.is_none() {
                    let i18n = self.i18n_snapshot();
                    let msg = i18n.msg(WorkbenchKey::ConfigRecoveryReloadSuccess);
                    a11y::announce_config_recovery(&self.overlays.a11y, msg.as_str(), false);
                    let notice_sid = self
                        .state
                        .active_pane_and_session()
                        .map_or_else(SessionId::new, |(_, sid)| sid);
                    self.show_session_notice(notice_sid, SessionNotice::success(msg, 4000), cx);
                }
                tracing::info!(
                    revision = *revision,
                    recovered = was_in_recovery && self.chrome.config_recovery.is_none(),
                    "applied external config.toml hot-reload"
                );
                cx.notify();
            }
            SharedConfigWatchEvent::ThemesChanged { paths } => {
                tracing::info!(count = paths.len(), "applied external theme hot-reload");
                let empty = toml::Value::Table(toml::Table::new());
                let theme_cfg = self
                    .state
                    .config
                    .plugins
                    .raw_settings("pawsh.themes")
                    .unwrap_or(&empty)
                    .clone();
                self.services
                    .plugin_host
                    .notify_config_changed(&PluginId::from("pawsh.themes"), &theme_cfg);
                let mut follow = VecDeque::new();
                self.broadcast_host_event(
                    &HostEvent::ThemesChangedExternally {
                        paths: paths.clone(),
                    },
                    &mut follow,
                    window,
                    cx,
                );
                self.refresh_appearance(window, cx);
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
                cx.notify();
            }
            SharedConfigWatchEvent::ReloadFailed {
                path,
                error,
                recovery,
            } => {
                tracing::error!(
                    path = %path.display(),
                    backup = ?recovery.backup_path,
                    line = ?recovery.error_line,
                    column = ?recovery.error_column,
                    %error,
                    "external configuration hot-reload failed; keeping active settings and entering recovery mode"
                );
                self.chrome.config_recovery = Some(recovery.clone());
                self.sync_config_recovery_a11y();
                self.announce_config_recovery_alert();
                let i18n = self.i18n_snapshot();
                let msg = format_recovery_reload_error(recovery, &i18n);
                let notice_sid = self
                    .state
                    .active_pane_and_session()
                    .map_or_else(SessionId::new, |(_, sid)| sid);
                self.show_session_notice(notice_sid, SessionNotice::warning(msg, 6500), cx);
                cx.notify();
            }
        }
    }

    /// Executes an interactive recovery banner action (`Open file`, `Reload`, or `Reset to defaults`)
    /// with all filesystem and OS-launcher I/O offloaded to the background executor.
    pub(crate) fn handle_config_recovery_action(
        &mut self,
        action: ConfigRecoveryAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.state.config_store.clone();
        match action {
            ConfigRecoveryAction::OpenFile => {
                let target_path = self
                    .chrome
                    .config_recovery
                    .as_ref()
                    .map_or_else(|| store.config_path(), |r| r.config_path.clone());
                cx.spawn(async move |this, cx| {
                    let open_res = cx
                        .background_executor()
                        .spawn(async move { open_config_file_in_os_editor(&target_path) })
                        .await;
                    if let Err(err_msg) = open_res
                        && let Err(update_err) = this.update(cx, |wb, cx| {
                            tracing::warn!(error = %err_msg, "failed to open config.toml in OS editor");
                            let i18n = wb.i18n_snapshot();
                            let msg = i18n.fmt(WorkbenchKey::config_recovery_open_failed(
                                err_msg.as_str(),
                            ));
                            let sid = wb
                                .state
                                .active_pane_and_session()
                                .map_or_else(SessionId::new, |(_, sid)| sid);
                            wb.show_session_notice(
                                sid,
                                SessionNotice {
                                    level: NoticeLevel::Error,
                                    message: msg,
                                    transient_ms: 6500,
                                },
                                cx,
                            );
                        })
                    {
                        tracing::debug!(error = %update_err, "workbench dropped before reporting open-config error");
                    }
                })
                .detach();
            }
            ConfigRecoveryAction::Reload => {
                if self.chrome.config_recovery_busy {
                    return;
                }
                self.chrome.config_recovery_busy = true;
                self.sync_config_recovery_a11y();
                cx.notify();

                let win_handle = window.window_handle();
                self.services.config_recovery_task = Some(cx.spawn(async move |this, cx| {
                    let reload_res = cx
                        .background_executor()
                        .spawn(async move {
                            let res = store.reload_after_fix();
                            let next_recovery = store.recovery_state();
                            (res, next_recovery)
                        })
                        .await;

                    if let Err(win_err) = win_handle.update(cx, |_, window, cx| {
                        if let Err(ent_err) = this.update(cx, |wb, cx| {
                            wb.chrome.config_recovery_busy = false;
                            match reload_res {
                                (Ok(cfg), next_recovery) => {
                                    wb.chrome.config_recovery = next_recovery;
                                    let rev = wb.services.last_seen_config_watch_rev.saturating_add(1);
                                    wb.apply_reloaded_config(&cfg, rev, window, cx);
                                    wb.sync_config_recovery_a11y();
                                    wb.refresh_config_load_report();
                                    wb.publish_config_watch_event_to_siblings(
                                        ConfigWatchEvent::ConfigReloaded(cfg),
                                        cx,
                                    );
                                    let i18n = wb.i18n_snapshot();
                                    let msg =
                                        i18n.msg(WorkbenchKey::ConfigRecoveryReloadSuccess);
                                    a11y::announce_config_recovery(
                                        &wb.overlays.a11y,
                                        msg.as_str(),
                                        false,
                                    );
                                    let sid = wb
                                        .state
                                        .active_pane_and_session()
                                        .map_or_else(SessionId::new, |(_, sid)| sid);
                                    wb.show_session_notice(
                                        sid,
                                        SessionNotice::success(msg, 4000),
                                        cx,
                                    );
                                }
                                (Err(err), next_recovery) => {
                                    tracing::warn!(%err, "manual config.toml recovery reload failed");
                                    wb.chrome.config_recovery = next_recovery;
                                    wb.sync_config_recovery_a11y();
                                    let i18n = wb.i18n_snapshot();
                                    let msg = if let Some(ref rec) = wb.chrome.config_recovery {
                                        format_recovery_reload_error(rec, &i18n)
                                    } else {
                                        let err_text = err.to_string();
                                        i18n.fmt(WorkbenchKey::config_recovery_reload_failed(
                                            err_text.as_str(),
                                        ))
                                    };
                                    if let Some(rec) = wb.chrome.config_recovery.clone() {
                                        wb.publish_config_watch_event_to_siblings(
                                            ConfigWatchEvent::ReloadFailed {
                                                path: rec.config_path.clone(),
                                                error: rec.error_message.clone(),
                                                recovery: rec,
                                            },
                                            cx,
                                        );
                                    }
                                    a11y::announce_config_recovery(&wb.overlays.a11y, msg.as_str(), true);
                                    let sid = wb
                                        .state
                                        .active_pane_and_session()
                                        .map_or_else(SessionId::new, |(_, sid)| sid);
                                    wb.show_session_notice(
                                        sid,
                                        SessionNotice {
                                            level: NoticeLevel::Error,
                                            message: msg,
                                            transient_ms: 6500,
                                        },
                                        cx,
                                    );
                                }
                            }
                            cx.notify();
                        }) {
                            tracing::debug!(error = %ent_err, "workbench dropped before applying reload result");
                        }
                    }) {
                        tracing::debug!(error = %win_err, "window closed before applying config reload result");
                    }
                }));
            }
            ConfigRecoveryAction::ResetToDefaults => {
                if self.chrome.config_recovery_busy {
                    return;
                }
                let preserved_backup = self
                    .chrome
                    .config_recovery
                    .as_ref()
                    .and_then(|r| r.backup_file_name().map(str::to_string));
                self.chrome.config_recovery_busy = true;
                self.sync_config_recovery_a11y();
                cx.notify();

                let win_handle = window.window_handle();
                self.services.config_recovery_task = Some(cx.spawn(async move |this, cx| {
                    let reset_res = cx
                        .background_executor()
                        .spawn(async move {
                            let res = store.reset_to_defaults();
                            let next_recovery = store.recovery_state();
                            (res, next_recovery)
                        })
                        .await;

                    if let Err(win_err) = win_handle.update(cx, |_, window, cx| {
                        if let Err(ent_err) = this.update(cx, |wb, cx| {
                            wb.chrome.config_recovery_busy = false;
                            match reset_res {
                                (Ok(defaults), next_recovery) => {
                                    wb.chrome.config_recovery = next_recovery;
                                    let rev = wb.services.last_seen_config_watch_rev.saturating_add(1);
                                    wb.apply_reloaded_config(&defaults, rev, window, cx);
                                    wb.sync_config_recovery_a11y();
                                    wb.refresh_config_load_report();
                                    wb.publish_config_watch_event_to_siblings(
                                        ConfigWatchEvent::ConfigReloaded(defaults),
                                        cx,
                                    );
                                    let i18n = wb.i18n_snapshot();
                                    let msg = if let Some(ref backup) = preserved_backup {
                                        i18n.fmt(
                                            WorkbenchKey::config_recovery_reset_success_with_backup(
                                                backup.as_str(),
                                            ),
                                        )
                                    } else {
                                        i18n.msg(WorkbenchKey::ConfigRecoveryResetSuccess)
                                            .into_owned()
                                    };
                                    a11y::announce_config_recovery(
                                        &wb.overlays.a11y,
                                        msg.as_str(),
                                        false,
                                    );
                                    let sid = wb
                                        .state
                                        .active_pane_and_session()
                                        .map_or_else(SessionId::new, |(_, sid)| sid);
                                    wb.show_session_notice(
                                        sid,
                                        SessionNotice::success(msg, 5000),
                                        cx,
                                    );
                                }
                                (Err(err), next_recovery) => {
                                    tracing::error!(%err, "failed to reset config.toml to defaults");
                                    wb.chrome.config_recovery = next_recovery;
                                    wb.sync_config_recovery_a11y();
                                    let i18n = wb.i18n_snapshot();
                                    let err_text = err.to_string();
                                    let msg = i18n.fmt(WorkbenchKey::config_recovery_reset_failed(
                                        err_text.as_str(),
                                    ));
                                    a11y::announce_config_recovery(&wb.overlays.a11y, msg.as_str(), true);
                                    let sid = wb
                                        .state
                                        .active_pane_and_session()
                                        .map_or_else(SessionId::new, |(_, sid)| sid);
                                    wb.show_session_notice(
                                        sid,
                                        SessionNotice {
                                            level: NoticeLevel::Error,
                                            message: msg,
                                            transient_ms: 6500,
                                        },
                                        cx,
                                    );
                                }
                            }
                            cx.notify();
                        }) {
                            tracing::debug!(error = %ent_err, "workbench dropped before applying reset result");
                        }
                    }) {
                        tracing::debug!(error = %win_err, "window closed before applying config reset result");
                    }
                }));
            }
        }
    }

    pub(super) fn make_config_recovery_callback(cx: &mut Context<Self>) -> ConfigRecoveryCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, app| {
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                if let Err(err) = weak.update(app, |wb, cx| {
                    wb.handle_config_recovery_action(action, window, cx);
                }) {
                    tracing::debug!(error = %err, "workbench dropped before config recovery callback ran");
                }
            });
        })
    }

    pub(super) fn handle_window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.chrome.force_closing {
            return true;
        }
        if self.overlays.close_confirm_open {
            return false;
        }
        if self.state.config.ui.window_close_behavior == WindowCloseBehavior::ExitImmediately
            || self.state.active_sessions_for_close_confirm().is_empty()
        {
            let has_other_windows = self.services.workspace_hub.window_count() > 1;
            if has_other_windows {
                self.services
                    .workspace_hub
                    .unregister_window(self.state.window_id);
                self.flush_workspace_state_sync_excluding(self.state.window_id, window);
            } else {
                self.flush_workspace_state_sync(window);
                self.services
                    .workspace_hub
                    .unregister_window(self.state.window_id);
            }
            self.chrome.force_closing = true;
            tracing::info!(
                window_id = %self.state.window_id,
                open_tabs = self.state.tabs.len(),
                has_other_windows,
                "closing Pawsh window"
            );
            self.chrome.window_alive.store(false, Ordering::Release);
            self.chrome.last_applied_taskbar_progress = Some(TerminalProgressUpdate::hidden());
            window_modes::apply_taskbar_progress(window, TerminalProgressUpdate::hidden());
            self.chrome.system_tray.remove_tray_icon();
            self.bump_shared_ui_revision(cx);
            backdrop_blur::remove_window_backdrop_blur(window, cx);
            self.sessions.observer_bridge.detach_all();
            self.sessions.manager.close_all();
            return true;
        }
        self.open_close_confirm(CloseConfirmIntent::CloseWindow, window, cx);
        false
    }

    /// Initiates a window close or app quit, popping up the confirmation modal when configured
    /// and live terminal sessions are open.
    pub(super) fn request_window_close(
        &mut self,
        intent: CloseConfirmIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chrome.force_closing
            || self.state.config.ui.window_close_behavior == WindowCloseBehavior::ExitImmediately
            || self
                .collect_sessions_for_close_confirm(intent, window.window_handle(), cx)
                .is_empty()
        {
            self.perform_window_close(intent, window, cx);
            return;
        }
        if self.overlays.close_confirm_open {
            return;
        }
        self.open_close_confirm(intent, window, cx);
    }

    pub(super) fn open_close_confirm(
        &mut self,
        intent: CloseConfirmIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.close_confirm_intent = intent;
        self.overlays.close_confirm_remember = false;
        self.overlays.close_confirm_open = true;
        let i18n = self.i18n_snapshot();
        let (title_key, confirm_key) = match intent {
            CloseConfirmIntent::CloseWindow => (
                WorkbenchKey::CloseConfirmTitleWindow,
                WorkbenchKey::CloseConfirmWindow,
            ),
            CloseConfirmIntent::QuitApp => (
                WorkbenchKey::CloseConfirmTitleQuit,
                WorkbenchKey::CloseConfirmQuit,
            ),
        };
        a11y::push_close_confirm_modal_scope(
            &mut self.overlays.a11y,
            &i18n.msg(title_key),
            &i18n.msg(WorkbenchKey::CloseConfirmDontAskAgain),
            &i18n.msg(WorkbenchKey::CloseConfirmCancel),
            &i18n.msg(confirm_key),
        );
        if self.services.ui_extensions.has_modifier_observers() {
            let actions = self
                .services
                .ui_extensions
                .dispatch_modifier_gesture_cancel(ModifierCancelReason::WindowBlur, window, cx);
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
        let now = cx.background_executor().now();
        self.overlays
            .close_confirm_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.close_confirm_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Dismisses the close-window confirmation modal without closing the window.
    pub(super) fn cancel_close_confirm(&mut self, cx: &mut Context<Self>) {
        if !self.overlays.close_confirm_open {
            return;
        }
        self.overlays.close_confirm_open = false;
        self.overlays.close_confirm_remember = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_CLOSE_CONFIRM,
            a11y::A11Y_NODE_CLOSE_CONFIRM_DIALOG,
        );
        let now = cx.background_executor().now();
        self.overlays.close_confirm_motion.set_open_at(false, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Confirms window close (or app quit), synchronously flushing any "Don't ask again"
    /// preference before closing sessions and removing the window.
    pub(super) fn confirm_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_remember {
            self.state.config.ui.window_close_behavior = WindowCloseBehavior::ExitImmediately;
            if let Err(err) = self.state.config_store.save_config(&self.state.config) {
                tracing::warn!(%err, "failed to flush ExitImmediately close behavior before exit");
            }
        }
        self.overlays.close_confirm_open = false;
        self.overlays.close_confirm_remember = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_CLOSE_CONFIRM,
            a11y::A11Y_NODE_CLOSE_CONFIRM_DIALOG,
        );
        let intent = self.overlays.close_confirm_intent;
        self.perform_window_close(intent, window, cx);
    }

    pub(super) fn perform_window_close(
        &mut self,
        intent: CloseConfirmIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::info!(
            window_id = %self.state.window_id,
            ?intent,
            open_tabs = self.state.tabs.len(),
            "performing window close"
        );
        self.chrome.force_closing = true;
        self.chrome.system_tray.remove_tray_icon();
        backdrop_blur::remove_window_backdrop_blur(window, cx);
        match intent {
            CloseConfirmIntent::CloseWindow => {
                let has_other_windows = self.services.workspace_hub.window_count() > 1;
                if has_other_windows {
                    self.services
                        .workspace_hub
                        .unregister_window(self.state.window_id);
                    self.services
                        .workspace_hub
                        .remove_window_snapshot(self.state.window_id);
                    self.flush_workspace_state_sync_excluding(self.state.window_id, window);
                } else {
                    self.flush_workspace_state_sync(window);
                    self.services
                        .workspace_hub
                        .unregister_window(self.state.window_id);
                }
                self.chrome.window_alive.store(false, Ordering::Release);
                self.bump_shared_ui_revision(cx);
                self.sessions.manager.close_all();
                window.remove_window();
            }
            CloseConfirmIntent::QuitApp => {
                let self_window: AnyWindowHandle = window.window_handle();
                if self.state.config.workspace.restore_workspace {
                    for (_, wb_entity) in other_workbench_windows(self_window, cx) {
                        let wb = wb_entity.read(cx);
                        if wb.state.window_id != self.state.window_id {
                            let tab_org = wb
                                .services
                                .plugin_host
                                .services()
                                .get::<Arc<dyn TabOrganizationProvider>>()
                                .map(|p| p.snapshot());
                            let bounds =
                                wb.state.config.workspace.restore_window_bounds.then(|| {
                                    pawsh_config::WindowBoundsState {
                                        x: f32::from(wb.layout.last_window_bounds.origin.x),
                                        y: f32::from(wb.layout.last_window_bounds.origin.y),
                                        width: f32::from(wb.layout.last_window_bounds.size.width)
                                            .max(720.0),
                                        height: f32::from(wb.layout.last_window_bounds.size.height)
                                            .max(480.0),
                                        maximized: false,
                                        fullscreen: false,
                                        display_id: None,
                                    }
                                });
                            let snap = capture_window_snapshot(&wb.state, bounds, tab_org.as_ref());
                            self.services
                                .workspace_hub
                                .update_window_snapshot(wb.state.window_id, snap);
                        }
                    }
                }
                self.flush_workspace_state_sync(window);
                self.services
                    .workspace_hub
                    .unregister_window(self.state.window_id);
                self.bump_shared_ui_revision(cx);
                self.services.plugin_host.shutdown_all();
                self.sessions.manager.close_all();
                self.services.log_runtime.flush();
                cx.quit();
            }
        }
    }

    pub(super) fn make_close_confirm_callback(cx: &mut Context<Self>) -> CloseConfirmCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, app| {
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                let _ = weak.update(app, |wb, cx| match action {
                    CloseConfirmAction::Cancel => wb.cancel_close_confirm(cx),
                    CloseConfirmAction::ToggleRemember => {
                        wb.overlays.close_confirm_remember = !wb.overlays.close_confirm_remember;
                        cx.notify();
                    }
                    CloseConfirmAction::Confirm => wb.confirm_window_close(window, cx),
                });
            });
        })
    }

    /// Live-applies a merged settings table pulled from `pawsh.cloud_sync` without restarting
    /// Pawsh, preserving local `pawsh.cloud_sync`, `[logging]`, and `[update]` tables.
    pub(super) fn apply_synced_config(
        &mut self,
        mut config: toml::Table,
        reload_custom_themes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::info!(reload_custom_themes, "applying cloud-synced configuration");
        // Defense-in-depth: preserve local `logging`, `update`, and `pawsh.cloud_sync` settings.
        if let Ok(local_log) = toml::Value::try_from(self.state.config.logging.clone()) {
            config.insert("logging".to_string(), local_log);
        }
        if let Ok(local_upd) = toml::Value::try_from(self.state.config.update.clone()) {
            config.insert("update".to_string(), local_upd);
        }
        let local_cloud_sync_raw = self
            .state
            .config
            .plugins
            .raw_settings("pawsh.cloud_sync")
            .cloned();
        let local_cloud_sync_enabled = self
            .state
            .config
            .plugins
            .enabled
            .get("pawsh.cloud_sync")
            .copied();

        let next_cfg = match toml::Value::Table(config).try_into::<AppConfig>() {
            Ok(mut parsed) => {
                if let Some(raw) = local_cloud_sync_raw {
                    parsed.plugins.set_raw("pawsh.cloud_sync", raw);
                }
                if let Some(flag) = local_cloud_sync_enabled {
                    parsed.plugins.set_enabled("pawsh.cloud_sync", flag);
                }
                parsed.clamped()
            }
            Err(err) => {
                tracing::warn!(%err, "rejected invalid synced config table");
                return;
            }
        };

        let prev_locale = self.state.config.ui.locale;
        let prev_plugins = self.state.config.plugins.clone();
        let prev_auto_ime = self.state.config.terminal.auto_switch_ime_to_english;

        if let Err(err) = self.state.config_store.save_config(&next_cfg) {
            tracing::warn!(%err, "failed to persist synced config.toml");
        }

        self.services.suppress_config_saved_event = true;
        self.state.config = next_cfg;
        self.layout
            .panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.publish_panel_docks_to_siblings(cx);
        self.sync_local_profile_appearances();
        self.state.base_font_size = self.state.config.terminal.font_size;
        self.state.terminal_ui.bold_as_bright = self.state.config.terminal.bold_as_bright;
        self.state
            .terminal_ui
            .sync_inputs_from_terminal(&self.state.config.terminal);

        self.services.last_sync_config_hash = None;
        self.services.last_sync_baseline_config = Some(self.state.config.clone());
        let _ = self
            .services
            .settings_snapshot_mirror
            .write()
            .update_lazy(self.state.config.clone());
        if self.should_poll_foreground_process() {
            self.services.fg_cmd_poll_notify.notify_one();
        }

        let mut follow = VecDeque::new();
        if self.state.config.ui.locale != prev_locale {
            self.apply_locale_setting(self.state.config.ui.locale, &mut follow, window, cx);
        }

        // Apply plugin enable/disable diffs (never disabling `pawsh.cloud_sync` mid-pull).
        let descriptors = self
            .services
            .plugin_host
            .descriptors(&self.state.config.plugins);
        for desc in descriptors {
            let pid_str = desc.manifest.id.as_str();
            if pid_str == "pawsh.cloud_sync" {
                continue;
            }
            let was_enabled = prev_plugins.is_enabled(pid_str, desc.manifest.enabled_by_default);
            let now_enabled = self
                .state
                .config
                .plugins
                .is_enabled(pid_str, desc.manifest.enabled_by_default);
            if was_enabled != now_enabled {
                self.set_plugin_enabled_live(
                    desc.manifest.id.clone(),
                    now_enabled,
                    &mut follow,
                    window,
                    cx,
                );
            }
        }

        // Notify active plugins whose configuration tables changed (and reload custom themes if pulled).
        let updated_settings: Vec<(String, toml::Value)> = self
            .state
            .config
            .plugins
            .settings
            .iter()
            .filter(|(pid, _)| pid.as_str() != "pawsh.cloud_sync")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (pid_str, val) in updated_settings {
            let changed = prev_plugins.raw_settings(&pid_str) != Some(&val)
                || (reload_custom_themes && pid_str == "pawsh.themes");
            if changed {
                self.services
                    .plugin_host
                    .notify_config_changed(&PluginId::from(pid_str.as_str()), &val);
                if cx.has_global::<AppSharedContext>() {
                    cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                        shared.publish_plugin_config(&pid_str, val.clone());
                    });
                }
            }
        }
        if reload_custom_themes
            && !self
                .state
                .config
                .plugins
                .settings
                .contains_key("pawsh.themes")
        {
            let empty = toml::Value::Table(toml::Table::new());
            self.services
                .plugin_host
                .notify_config_changed(&PluginId::from("pawsh.themes"), &empty);
        }

        self.sessions
            .manager
            .set_scrollback_all(self.state.config.terminal.scrollback_lines);
        self.sessions
            .manager
            .set_auto_shell_integration(self.state.config.terminal.shell_integration.is_auto());
        self.sync_history_settings_to_service_and_panes(cx);
        self.sessions
            .manager
            .set_terminal_term(self.state.config.terminal.effective_term());
        self.sessions
            .manager
            .set_word_separators_all(self.state.config.terminal.word_separators.clone());
        self.sessions
            .manager
            .set_ambiguous_width_all(self.state.config.terminal.ambiguous_width);
        self.sync_panel_dock_commands();
        // Live-resync user keybindings & Quake global hotkey immediately on synced pull!
        self.resync_keybindings(cx);
        if self.state.config.window.quake.enabled {
            let _ = self.sync_quake_global_hotkey(window, cx);
        }
        // Live-reload user launch_configs.toml off the UI thread (preserving local workspace_trust.json!).
        let lc_store =
            pawsh_config::LaunchConfigStore::in_config_dir(self.state.config_store.root_dir());
        let bg_load = cx
            .background_executor()
            .spawn(async move { lc_store.load() });
        cx.spawn(async move |this, cx| {
            let load_res = bg_load.await;
            let _ = this.update(cx, |this, cx| match load_res {
                Ok(reloaded_lc) => {
                    {
                        let mut guard = this.services.launch_configs_state.write();
                        guard.user_file = reloaded_lc;
                        guard.revision = guard.revision.saturating_add(1);
                    }
                    this.sync_launch_config_commands();
                    cx.notify();
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to reload synced launch_configs.toml");
                }
            });
        })
        .detach();
        self.refresh_appearance(window, cx);
        self.refresh_highlighter(cx);
        self.refresh_environment_styles(cx);
        self.sync_all_session_watermarks(cx);
        self.sync_all_pane_scrollbars(cx);
        self.sync_window_title(window);
        if self.state.config.terminal.auto_switch_ime_to_english != prev_auto_ime {
            self.layout.last_terminal_ime_focus = None;
            self.sync_terminal_auto_ime(window, cx);
        }
        self.broadcast_host_event(&HostEvent::AppearanceChanged, &mut follow, window, cx);
        self.broadcast_host_event(&HostEvent::TerminalConfigChanged, &mut follow, window, cx);
        self.bump_shared_appearance_revision(cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.services.suppress_config_saved_event = false;
        cx.notify();
    }
}
