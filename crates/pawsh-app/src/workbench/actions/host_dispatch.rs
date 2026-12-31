//! Deferred FIFO [`HostAction`] execution, live plugin enable/disable transitions,
//! cross-window shared revision bumps, and Core/plugin [`CommandId`] routing for [`PawshWorkbench`].

use super::{
    CORE_CMD_PANEL_DOCK_LEFT_PREFIX, CORE_CMD_PANEL_DOCK_RIGHT_PREFIX,
    CORE_CMD_PANEL_DOCK_TOGGLE_PREFIX, CopyLastCommand, CopyLastOutput, CopySelection, NextPrompt,
    PasteClipboard, PrevPrompt, RerunLastCommand, ScrollPageDown, ScrollPageUp, ScrollToBottom,
    SelectAll, SelectLastOutput,
};
use crate::core_settings::{
    CoreTerminalAction, SettingsHighlightTarget, TAB_ABOUT, TAB_KEYBINDINGS, TAB_PLUGINS,
    TAB_TERMINAL,
};
use crate::i18n::AppSettingsKey;
#[cfg(feature = "plugin-recorder")]
use crate::i18n::WorkbenchKey;
use crate::terminal_pane::TerminalPaneView;
use crate::workbench::PawshWorkbench;
use crate::workbench::close_confirm::CloseConfirmIntent;
use crate::workbench::state::PopoverWorkingDirSelection;
use crate::workbench::titlebar::{
    CORE_CMD_NEW_TAB_IN_CURRENT_FOLDER, CORE_CMD_OPEN_FOLDER, CORE_CMD_OPEN_FOLDER_SPLIT,
    CORE_CMD_POPOVER_CWD_BROWSE, CORE_CMD_POPOVER_CWD_CURRENT, CORE_CMD_POPOVER_CWD_DEFAULT,
    CORE_CMD_POPOVER_CWD_SET_PREFIX, CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX,
    CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX, CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX,
    CORE_CMD_WORKSPACE_OPEN_PREFIX, CORE_CMD_WORKSPACE_SPLIT_PREFIX,
    CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX, CORE_POPOVER_LOCAL_PROFILES,
};
use crate::workbench::workspace_persistence::unix_epoch_ms;
use crate::workspace_hub::AppSharedContext;
use gpui_kit::{BorrowAppContext, ClipboardItem, Context, Window};
use pawsh_config::normalize_workspace_folder_path;
use pawsh_core::{
    CommandBlockId, Locale, PluginId, SessionId, SpatialDirection, SplitDirection, TabId, WindowId,
};
use pawsh_plugin_api::{
    CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX, CORE_CMD_MANAGE_LAUNCH_CONFIGS,
    CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX, CORE_CMD_SAVE_LAUNCH_CONFIG, CommandId, HookFlags,
    HostAction, HostEvent, ObserverInterest, OverlayId, SnippetProvider, TerminalInputKind,
    TerminalRawChunkEvent, WorkspaceHub, decode_launch_config_command_id,
};
use pawsh_ui::UiScale;
use std::collections::VecDeque;
use std::sync::Arc;

impl PawshWorkbench {
    /// Processes a single [`HostAction`] plus any follow-up actions emitted by plugins in FIFO order.
    pub fn dispatch_host_action(
        &mut self,
        initial: HostAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut queue = VecDeque::new();
        queue.push_back(initial);
        self.drain_action_queue(&mut queue, window, cx);
    }

    /// Processes a batch of [`HostAction`]s (e.g. from plugin lifecycle, command, or input hooks).
    pub fn dispatch_host_actions(
        &mut self,
        actions: Vec<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if actions.is_empty() {
            return;
        }
        let mut queue: VecDeque<HostAction> = actions.into();
        self.drain_action_queue(&mut queue, window, cx);
    }

    fn drain_action_queue(
        &mut self,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Bound iterations to protect against accidental plugin feedback loops.
        let mut steps = 0usize;
        while let Some(action) = queue.pop_front() {
            steps += 1;
            if steps > 128 {
                tracing::warn!(
                    "host action queue limit reached; dropping remaining follow-up actions"
                );
                break;
            }
            self.execute_single_action(action, queue, window, cx);
        }
    }

    fn execute_single_action(
        &mut self,
        action: HostAction,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            HostAction::OpenTab(target) => {
                if self
                    .state
                    .active_popover
                    .as_ref()
                    .is_some_and(|p| p.as_str() == CORE_POPOVER_LOCAL_PROFILES)
                {
                    self.set_active_popover(None, cx);
                }
                self.open_new_tab(&target, window, cx);
            }
            HostAction::OpenLocalTab => {
                self.open_local_session_with_policy(None, None, window, cx);
            }
            HostAction::CloseTab(tab_id) | HostAction::ClosePluginTab { tab_id } => {
                self.close_tab_by_id(tab_id, window, cx);
            }
            HostAction::CloseTabs(tab_ids) => {
                self.close_tabs_batch(&tab_ids, window, cx);
            }
            HostAction::SelectTab(tab_id) => {
                self.select_tab_by_id(tab_id, window, cx);
                self.on_terminal_focus_changed_for_external(cx);
            }
            HostAction::ReorderTabs(order) => {
                self.apply_tab_reorder(&order, cx);
            }
            HostAction::DuplicateTab(tab_id) => {
                self.duplicate_tab(tab_id, window, cx);
            }
            HostAction::SetTabTitle { tab_id, title } => {
                if self.state.set_tab_title(tab_id, title) {
                    if tab_id == self.state.active_tab {
                        self.sync_window_title(window);
                    }
                    self.sync_workspace_hub();
                    self.bump_shared_ui_revision(cx);
                    cx.notify();
                }
            }
            HostAction::SetTabColor { tab_id, color } => {
                if self.state.set_tab_color(tab_id, color) {
                    cx.notify();
                }
            }
            HostAction::ReconnectSession(session_id) => {
                self.reconnect_session(session_id, window, cx);
            }
            HostAction::ReconnectActiveSession => {
                if let Some((_, sid)) = self.state.active_pane_and_session() {
                    self.reconnect_session(sid, window, cx);
                }
            }
            HostAction::SendTransportControl {
                session_id,
                control,
            } => {
                if let Err(err) = self.sessions.manager.send_control(session_id, control) {
                    tracing::debug!(%session_id, %err, "transport control dispatch failed");
                }
            }
            HostAction::UpdateDesktopLiveSettings {
                session_id,
                settings,
            } => {
                let mut updated_pane = false;
                for desktop in self.sessions.desktop_pane_views.values() {
                    if desktop.read(cx).session_id == session_id {
                        desktop.update(cx, |p, cx| p.apply_live_settings(settings.clone(), cx));
                        updated_pane = true;
                        break;
                    }
                }
                if !updated_pane
                    && let Err(err) = self
                        .sessions
                        .manager
                        .update_desktop_live_settings(session_id, settings)
                {
                    tracing::debug!(%session_id, %err, "desktop live settings update failed");
                }
            }
            HostAction::SplitPane {
                pane_id,
                direction,
                target,
            } => {
                self.split_pane_with_target(pane_id, direction, &target, window, cx);
            }
            HostAction::SplitActive { direction, target } => {
                if self
                    .state
                    .active_popover
                    .as_ref()
                    .is_some_and(|p| p.as_str() == CORE_POPOVER_LOCAL_PROFILES)
                {
                    self.set_active_popover(None, cx);
                }
                if let Some(chosen) = target {
                    if let Some((pane_id, _)) = self.state.active_pane_and_session() {
                        self.split_pane_with_target(pane_id, direction, &chosen, window, cx);
                    }
                } else {
                    self.open_local_session_with_policy(None, Some(direction), window, cx);
                }
            }
            HostAction::ClosePane(pane_id) => {
                self.close_pane_by_id(pane_id, window, cx);
            }
            HostAction::FocusPane(pane_id) => {
                self.focus_pane_by_id(pane_id, window, cx);
                self.on_terminal_focus_changed_for_external(cx);
            }
            HostAction::FocusSession { tab_id, pane_id } => {
                self.select_tab_by_id(tab_id, window, cx);
                self.focus_pane_by_id(pane_id, window, cx);
                self.on_terminal_focus_changed_for_external(cx);
            }
            HostAction::TogglePaneZoom(pane_id) => {
                self.state.zoomed_pane = if self.state.zoomed_pane == Some(pane_id) {
                    None
                } else {
                    Some(pane_id)
                };
                self.sync_all_pane_focus_and_visibility(cx);
                cx.notify();
            }
            HostAction::SetSplitRatio {
                tab_id,
                path,
                ratio,
            } => {
                if let Some(tab) = self.state.tabs.iter_mut().find(|t| t.id == tab_id)
                    && tab.layout.set_ratio_at_path(&path, ratio)
                {
                    cx.notify();
                }
            }
            HostAction::PromoteSplitsToTabs => {
                if self.state.promote_splits_to_tabs() {
                    self.state.recompute_all_tab_progress();
                    self.sync_all_pane_focus_and_visibility(cx);
                    self.sync_taskbar_progress(window);
                    cx.notify();
                }
            }
            HostAction::DockTabIntoSplit {
                source_tab_id,
                target_pane_id,
                side,
            } => {
                self.dock_tab_into_pane_split(source_tab_id, target_pane_id, side, window, cx);
            }
            HostAction::MovePaneIntoSplit {
                source_pane_id,
                target_pane_id,
                side,
            } => {
                self.move_pane_into_split(source_pane_id, target_pane_id, side, window, cx);
            }
            HostAction::BreakPaneToTab {
                pane_id,
                target_tab_id,
                place_after,
            } => {
                self.break_pane_to_tab(pane_id, target_tab_id, place_after, window, cx);
            }
            HostAction::OpenOverlay(id) => {
                self.set_active_popover(None, cx);
                self.set_active_overlay(Some(id), cx);
                self.state.settings_search_ui.clear_input_focus();
                self.state.terminal_ui.clear_input_focus();
                self.state.plugins_ui.clear_input_focus();
                self.state.keybindings_ui.search_focused = false;
                self.state.workspace_ui.clear_input_focus();
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer.clear_input_focus();
                }
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::CloseOverlay => {
                if self.state.active_overlay.is_some() {
                    self.set_active_overlay(None, cx);
                    self.ensure_workbench_focus(window, cx);
                    cx.notify();
                }
            }
            HostAction::ToggleOverlay(id) => {
                self.set_active_popover(None, cx);
                if self.state.active_overlay.as_ref() == Some(&id) {
                    self.set_active_overlay(None, cx);
                } else {
                    self.set_active_overlay(Some(id), cx);
                    self.state.settings_search_ui.clear_input_focus();
                    self.state.terminal_ui.clear_input_focus();
                    self.state.plugins_ui.clear_input_focus();
                    self.state.keybindings_ui.search_focused = false;
                    self.state.workspace_ui.clear_input_focus();
                    if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                        drawer.clear_input_focus();
                    }
                }
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::OpenPopover(id) => {
                self.set_active_overlay(None, cx);
                self.set_active_popover(Some(id), cx);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::ClosePopover => {
                if self.state.active_popover.is_some() {
                    self.set_active_popover(None, cx);
                    self.ensure_workbench_focus(window, cx);
                    cx.notify();
                }
                if self
                    .services
                    .plugin_host
                    .hook_mask()
                    .is_active(HookFlags::ON_INTELLISENSE)
                    && let Some((pane_id, session_id)) = self.state.active_pane_and_session()
                {
                    self.broadcast_host_event(
                        &HostEvent::TerminalInputActivity {
                            session_id,
                            pane_id,
                            kind: TerminalInputKind::ControlOrPaste,
                        },
                        queue,
                        window,
                        cx,
                    );
                }
            }
            HostAction::TogglePopover(id) => {
                if self.state.active_popover.as_ref() == Some(&id) {
                    self.set_active_popover(None, cx);
                } else {
                    self.set_active_overlay(None, cx);
                    self.set_active_popover(Some(id), cx);
                }
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::ToggleSettings => {
                let next = !self.state.settings_open;
                self.set_settings_open(next, cx);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::OpenSettingsTab(slug) => {
                self.open_settings_tab(slug, cx);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            HostAction::CloseSettings => {
                if self.state.settings_open {
                    self.set_settings_open(false, cx);
                    self.ensure_workbench_focus(window, cx);
                    cx.notify();
                }
            }
            HostAction::SetPluginEnabled { plugin_id, enabled } => {
                self.set_plugin_enabled_live(plugin_id, enabled, queue, window, cx);
            }
            HostAction::SavePluginConfig { plugin_id, config } => {
                self.state
                    .config
                    .plugins
                    .set_raw(plugin_id.as_str(), config.clone());
                self.services
                    .plugin_host
                    .notify_config_changed(&plugin_id, &config);
                if cx.has_global::<AppSharedContext>() {
                    let pid = plugin_id.as_str().to_string();
                    let cfg_clone = config;
                    cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                        shared.publish_plugin_config(&pid, cfg_clone);
                    });
                }
                self.state.settings_search_ui.bump_plugin_config_revision();
                self.schedule_debounced_save(cx);
            }
            HostAction::ApplySyncedConfig {
                config,
                reload_custom_themes,
            } => {
                self.apply_synced_config(config, reload_custom_themes, window, cx);
                self.state.settings_search_ui.bump_plugin_config_revision();
            }
            HostAction::SetLocale(locale) => {
                self.apply_locale_setting(Some(locale), queue, window, cx);
            }
            HostAction::SetMcpServerEnabled(enabled) => {
                self.set_mcp_server_enabled(enabled, cx);
            }
            HostAction::SetLogLevel(level) => {
                self.state.config.logging.level = level;
                self.services.log_runtime.set_level(level);
                self.schedule_debounced_save(cx);
                cx.notify();
            }
            HostAction::OpenLogsDirectory => {
                self.services.log_runtime.open_logs_directory();
            }
            HostAction::NotifyAppearanceChanged => {
                self.refresh_appearance(window, cx);
                self.broadcast_host_event(&HostEvent::AppearanceChanged, queue, window, cx);
                self.bump_shared_appearance_revision(cx);
            }
            HostAction::RefreshWindowSurface => {
                let backdrop_tier = pawsh_ui::BackdropQualityTier::from_policy(
                    &self.chrome.motion,
                    self.chrome.theme.palette.high_contrast,
                );
                if self.chrome.theme.palette.high_contrast {
                    pawsh_ui::apply_opaque_surface(window);
                } else {
                    self.services.ui_extensions.apply_window_surface_with_tier(
                        window,
                        self.chrome.theme.palette.is_light,
                        backdrop_tier,
                    );
                }
                self.refresh_visual_effects(cx);
                self.bump_plugin_window_revision();
                cx.notify();
            }
            HostAction::RefreshHighlighter => {
                self.refresh_highlighter(cx);
            }
            HostAction::RefreshEnvironment => {
                self.refresh_environment_styles(cx);
            }
            HostAction::RefreshSessionVisuals => {
                self.sync_all_session_watermarks(cx);
                cx.notify();
            }
            HostAction::RefreshSearchOverlay { session_id } => {
                if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                    pane.update(cx, TerminalPaneView::notify_search_overlay_changed);
                }
            }
            HostAction::RefreshScrollbarStyle => {
                self.sync_all_pane_scrollbars(cx);
                cx.notify();
            }
            HostAction::ScrollSessionToAbsLine {
                session_id,
                abs_line,
            } => {
                if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                    pane.update(cx, |p, cx| p.scroll_to_abs_line(abs_line, cx));
                }
            }
            HostAction::SetSessionScrollOffset {
                session_id,
                display_offset,
            } => {
                if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                    pane.update(cx, |p, cx| p.set_scroll_offset(display_offset, cx));
                }
            }
            HostAction::NotifyPluginUi => {
                self.bump_plugin_window_revision();
                cx.notify();
            }
            HostAction::SendSessionInput { session_id, bytes } => {
                if !bytes.is_empty() {
                    if self
                        .services
                        .plugin_host
                        .output_observers()
                        .has_interest(ObserverInterest::RAW_INPUT)
                    {
                        self.services
                            .plugin_host
                            .dispatch_raw_input(&TerminalRawChunkEvent {
                                session_id,
                                is_output: false,
                                bytes: bytes.clone(),
                                timestamp_ms: unix_epoch_ms(),
                            });
                    }
                    if self.sessions.manager.get(session_id).is_some() {
                        self.sessions.manager.write_bytes(session_id, bytes);
                    } else {
                        let _ = self
                            .services
                            .workspace_hub
                            .send_to_session(session_id, &bytes);
                    }
                }
            }
            HostAction::SendBroadcastInput { session_ids, bytes } => {
                if !session_ids.is_empty() && !bytes.is_empty() {
                    let count = self.services.workspace_hub.send_bytes(&session_ids, &bytes);
                    tracing::debug!(
                        targets = session_ids.len(),
                        sent = count,
                        "command broadcast sent"
                    );
                }
            }
            HostAction::InsertTerminalCommand {
                session_id,
                command,
            } => {
                self.insert_history_command_into_prompt(
                    &command,
                    None,
                    Some(session_id),
                    window,
                    cx,
                );
            }
            HostAction::ShowNotice { session_id, notice } => {
                let target_sid = session_id
                    .or_else(|| self.state.active_pane_and_session().map(|(_, sid)| sid))
                    .unwrap_or_else(SessionId::new);
                self.show_session_notice(target_sid, notice, cx);
            }
            HostAction::SetPluginPanelDock { plugin_id, dock } => {
                self.set_plugin_panel_dock(plugin_id.as_str(), dock, cx);
            }
            HostAction::TogglePluginPanelDock(plugin_id) => {
                self.toggle_plugin_panel_dock(plugin_id.as_str(), cx);
            }
            HostAction::ToggleCommandBlock {
                session_id,
                block_id,
            } => {
                if let Some(worker) = self.sessions.manager.get(session_id).cloned()
                    && worker.toggle_block_collapsed(block_id)
                {
                    self.refresh_pane_for_session(session_id, cx);
                    cx.notify();
                }
            }
            HostAction::CopyCommandBlock {
                session_id,
                block_id,
                copy_output,
            } => {
                if let Some(worker) = self.sessions.manager.get(session_id) {
                    let text = if copy_output {
                        worker.extract_block_output(block_id)
                    } else {
                        worker.extract_block_command(block_id)
                    };
                    if let Some(content) = text
                        && !content.is_empty()
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(content));
                    }
                }
            }
            HostAction::RerunCommandBlock {
                session_id,
                block_id,
            } => {
                self.rerun_command_block(session_id, block_id, window, cx);
            }
            HostAction::ExecuteGuardedCommand {
                session_id,
                command,
            } => {
                if !self.overlays.close_confirm_open
                    && self.overlays.command_guard_pending.is_none()
                    && self.overlays.mcp_approval_pending.is_none()
                {
                    let pane_id = self.tab_and_pane_for_session(session_id).map(|(_, p)| p);
                    self.execute_guarded_command_rerun(session_id, pane_id, &command, window, cx);
                }
            }
            HostAction::ExternalFilesDropped {
                pane_id,
                session_id,
                paths,
            } => {
                if !self.try_handle_transfer_file_drop(session_id, &paths, cx) {
                    self.broadcast_host_event(
                        &HostEvent::ExternalFilesDropped {
                            pane_id,
                            session_id,
                            paths,
                        },
                        queue,
                        window,
                        cx,
                    );
                }
                cx.notify();
            }
            HostAction::OpenNewWindow => {
                self.open_new_workbench_window(Some(window), cx);
            }
            HostAction::OpenNewWindowWithTarget(target) => {
                self.open_new_workbench_window_with_target(Some(target), None, Some(window), cx);
            }
            HostAction::OpenPluginTab {
                plugin_id,
                view_id,
                title,
                icon_path,
                bound_session,
            } => {
                self.open_plugin_tab(
                    plugin_id,
                    view_id,
                    title,
                    icon_path,
                    bound_session,
                    window,
                    cx,
                );
            }
            HostAction::OpenPluginWindow {
                plugin_id,
                view_id,
                title,
                bound_session,
                width,
                height,
            } => {
                self.open_plugin_window(
                    plugin_id,
                    view_id,
                    title,
                    bound_session,
                    width,
                    height,
                    cx,
                );
            }
            HostAction::ResetFontZoom => {
                self.reset_font_zoom(cx);
            }
            HostAction::InvokeCommand(cmd_id) => {
                self.invoke_command(&cmd_id, queue, window, cx);
            }
            HostAction::WriteClipboard(text) => {
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            HostAction::WindowMinimize => {
                if self.state.config.window.minimize_to_tray {
                    self.chrome.system_tray.minimize_to_tray(window);
                } else {
                    window.minimize_window();
                }
            }
            HostAction::WindowMaximize => {
                pawsh_ui::window_chrome::toggle_window_maximize(window);
            }
            HostAction::WindowClose => {
                self.request_window_close(CloseConfirmIntent::CloseWindow, window, cx);
            }
            HostAction::PluginMessage { plugin_id, payload } => {
                #[cfg(feature = "plugin-recorder")]
                if plugin_id.as_str() == pawsh_plugin_recorder::PLUGIN_ID
                    && let Some(pawsh_plugin_recorder::RecorderMessage::ExportActive(fmt)) =
                        payload.downcast_ref::<pawsh_plugin_recorder::RecorderMessage>()
                {
                    self.export_active_session_via_recorder(*fmt, cx);
                    return;
                }
                let emitted = self
                    .services
                    .ui_extensions
                    .handle_message(&plugin_id, payload, window, cx);
                queue.extend(emitted);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn apply_locale_setting(
        &mut self,
        configured: Option<Locale>,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.config.ui.locale = configured;
        let resolved = self.state.config.ui.resolved_locale();
        tracing::info!(locale = ?resolved, "application locale updated");
        self.sync_active_locale(resolved, true, queue, window, cx);
        self.sync_panel_dock_commands();
        self.schedule_debounced_save(cx);
        if cx.has_global::<AppSharedContext>() {
            let mut next_locale_rev = self.services.last_seen_locale_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_locale_revision();
                next_locale_rev = shared.locale_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_locale_rev = next_locale_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }
        self.bump_plugin_window_revision();
        cx.notify();
    }

    pub(crate) fn bump_shared_ui_revision(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_ui_revision();
                next_rev = shared.revision;
            });
            self.services.last_seen_shared_rev = next_rev;
        }
    }

    pub(crate) fn bump_shared_appearance_revision(&mut self, cx: &mut Context<Self>) {
        let motion = self.chrome.motion;
        let ui_reduce = self.state.config.ui.reduce_motion;
        let ui_scale = self.state.config.ui.resolved_ui_scale();
        let ui_density = self.state.config.ui.ui_density;
        let system_accent = self.chrome.system_accent;
        let system_high_contrast = self.chrome.system_high_contrast;
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.services.last_seen_appearance_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_appearance_revision(
                    motion,
                    ui_reduce,
                    ui_scale,
                    ui_density,
                    system_accent,
                    system_high_contrast,
                );
                next_rev = shared.appearance_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_appearance_rev = next_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }
    }

    pub(crate) fn set_plugin_enabled_live(
        &mut self,
        plugin_id: PluginId,
        enabled: bool,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .config
            .plugins
            .set_enabled(plugin_id.as_str(), enabled);
        self.bump_plugin_window_revision();
        tracing::info!(plugin = %plugin_id, enabled, "plugin toggled live");
        let root_dir = self.state.config_store.root_dir().to_path_buf();

        #[cfg(feature = "external-plugins")]
        let prev_ext_host = (plugin_id.as_str() == "pawsh.external_runtime").then(|| {
            self.services
                .plugin_host
                .services()
                .get::<pawsh_plugin_runtime::ExternalPluginHost>()
        });

        if enabled {
            match self.services.plugin_host.activate_plugin(
                &plugin_id,
                &self.state.config.plugins,
                &root_dir,
            ) {
                Ok(()) => {
                    let raw_cfg = self.state.config.plugins.raw_settings(plugin_id.as_str());
                    let ui_actions = self
                        .services
                        .ui_extensions
                        .activate(&plugin_id, raw_cfg, &root_dir, window, cx);
                    queue.extend(ui_actions);
                    #[cfg(feature = "external-plugins")]
                    if plugin_id.as_str() == "pawsh.external_runtime" {
                        self.on_external_runtime_toggled_live(true, None, cx);
                    }
                    self.broadcast_host_event(
                        &HostEvent::PluginEnabled(plugin_id),
                        queue,
                        window,
                        cx,
                    );
                    self.broadcast_host_event(
                        &HostEvent::SystemAppearanceChanged {
                            tone: self.chrome.system_tone,
                        },
                        queue,
                        window,
                        cx,
                    );
                    self.broadcast_host_event(
                        &HostEvent::SystemAccentChanged {
                            accent: self.chrome.system_accent,
                        },
                        queue,
                        window,
                        cx,
                    );
                    self.broadcast_host_event(
                        &HostEvent::SystemHighContrastChanged {
                            state: self.chrome.system_high_contrast,
                        },
                        queue,
                        window,
                        cx,
                    );
                }
                Err(err) => {
                    tracing::error!(plugin = %plugin_id, %err, "failed to activate plugin");
                }
            }
        } else {
            let ui_actions = self
                .services
                .ui_extensions
                .deactivate(&plugin_id, window, cx);
            queue.extend(ui_actions);
            if let Err(err) = self.services.plugin_host.deactivate_plugin(&plugin_id) {
                tracing::warn!(plugin = %plugin_id, %err, "failed to deactivate plugin cleanly");
            }
            #[cfg(feature = "external-plugins")]
            if plugin_id.as_str() == "pawsh.external_runtime" {
                self.on_external_runtime_toggled_live(false, prev_ext_host.flatten(), cx);
            }
            if self
                .state
                .active_overlay
                .as_ref()
                .is_some_and(|id| Self::overlay_belongs_to_plugin(id, &plugin_id))
            {
                self.set_active_overlay(None, cx);
            }
            if self
                .state
                .active_popover
                .as_ref()
                .is_some_and(|id| Self::overlay_belongs_to_plugin(id, &plugin_id))
            {
                self.set_active_popover(None, cx);
            }
            self.close_plugin_tabs_for(&plugin_id, window, cx);
            Self::close_plugin_windows_for(&plugin_id, window.window_handle(), window, cx);
            self.broadcast_host_event(&HostEvent::PluginDisabled(plugin_id), queue, window, cx);
        }

        // Refresh cached plugin descriptors so all cross-plugin UI chrome (`view.is_plugin_active`)
        // updates immediately on the very next frame without per-frame allocations.
        self.refresh_plugin_descriptors_cache();

        // Rebuild GPUI keybindings immediately so disabled plugins have zero active shortcuts.
        self.resync_keybindings(cx);
        self.sync_panel_dock_commands();

        // Recompute appearance, motion policy, highlighter, environment styles, observer bridges, and OS window surface.
        self.services.ui_extensions.refresh_settings_tabs();
        self.sync_all_session_observers();
        if self.should_poll_foreground_process() && self.state.has_non_osc133_live_local_session() {
            self.services.fg_cmd_poll_notify.notify_one();
        }
        self.refresh_appearance(window, cx);
        self.refresh_highlighter(cx);
        self.refresh_environment_styles(cx);
        self.sync_all_session_watermarks(cx);
        self.sync_all_pane_scrollbars(cx);
        self.schedule_debounced_save(cx);
        self.bump_shared_ui_revision(cx);
        self.bump_shared_appearance_revision(cx);
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    fn invoke_command(
        &mut self,
        cmd_id: &CommandId,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(command = %cmd_id, "invoking command");
        // Core built-in commands
        match cmd_id.as_str() {
            "core.new_tab" => {
                queue.push_back(HostAction::OpenLocalTab);
                return;
            }
            "core.toggle_local_profiles" => {
                queue.push_back(HostAction::TogglePopover(OverlayId::new(
                    CORE_POPOVER_LOCAL_PROFILES,
                )));
                return;
            }
            "core.refresh_local_profiles" => {
                self.refresh_local_profiles_async(cx);
                return;
            }
            CORE_CMD_OPEN_FOLDER => {
                self.open_workspace_folder_picker_for_target(None, None, window, cx);
                return;
            }
            CORE_CMD_OPEN_FOLDER_SPLIT => {
                self.open_workspace_folder_picker_for_target(
                    None,
                    Some(SplitDirection::Horizontal),
                    window,
                    cx,
                );
                return;
            }
            CORE_CMD_NEW_TAB_IN_CURRENT_FOLDER => {
                self.open_local_tab_in_current_folder(window, cx);
                return;
            }
            CORE_CMD_SAVE_LAUNCH_CONFIG => {
                self.open_save_launch_config_modal(window, cx);
                return;
            }
            CORE_CMD_MANAGE_LAUNCH_CONFIGS => {
                self.open_manage_launch_configs_modal(window, cx);
                return;
            }
            other if decode_launch_config_command_id(other).is_some() => {
                if let Some((name, repo_root)) = decode_launch_config_command_id(other) {
                    self.launch_config_by_ref_async(&name, repo_root, window, cx);
                }
                return;
            }
            other if other.starts_with(CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX) => {
                let name = &other[CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX.len()..];
                self.delete_user_launch_config(name, window, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX) => {
                let raw_repo = &other[CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX.len()..];
                self.revoke_workspace_trust(std::path::Path::new(raw_repo), window, cx);
                return;
            }
            CORE_CMD_POPOVER_CWD_DEFAULT => {
                self.state.popover_working_dir = PopoverWorkingDirSelection::Default;
                cx.notify();
                return;
            }
            CORE_CMD_POPOVER_CWD_CURRENT => {
                if self.active_local_working_dir(cx).is_some() {
                    self.state.popover_working_dir = PopoverWorkingDirSelection::CurrentTab;
                    cx.notify();
                }
                return;
            }
            CORE_CMD_POPOVER_CWD_BROWSE => {
                self.open_popover_working_dir_picker(window, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_POPOVER_CWD_SET_PREFIX) => {
                let raw_path = &other[CORE_CMD_POPOVER_CWD_SET_PREFIX.len()..];
                if let Some(norm) = normalize_workspace_folder_path(raw_path) {
                    self.state.popover_working_dir =
                        PopoverWorkingDirSelection::Custom(std::path::PathBuf::from(norm));
                    cx.notify();
                }
                return;
            }
            other if other.starts_with(CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX) => {
                if let Ok(idx) =
                    other[CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX.len()..].parse::<usize>()
                {
                    self.launch_local_profile_from_popover(idx, None, window, cx);
                }
                return;
            }
            other if other.starts_with(CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX) => {
                if let Ok(idx) =
                    other[CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX.len()..].parse::<usize>()
                {
                    self.launch_local_profile_from_popover(
                        idx,
                        Some(SplitDirection::Horizontal),
                        window,
                        cx,
                    );
                }
                return;
            }
            other if other.starts_with(CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX) => {
                if let Ok(idx) =
                    other[CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX.len()..].parse::<usize>()
                    && let Some(profile) = self.state.local_profiles.profiles.get(idx)
                {
                    let target = profile.to_session_target();
                    self.open_workspace_folder_picker_for_target(Some(target), None, window, cx);
                }
                return;
            }
            other if other.starts_with(CORE_CMD_WORKSPACE_OPEN_PREFIX) => {
                let raw_path = &other[CORE_CMD_WORKSPACE_OPEN_PREFIX.len()..];
                self.open_workspace_folder(std::path::Path::new(raw_path), false, window, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_WORKSPACE_SPLIT_PREFIX) => {
                let raw_path = &other[CORE_CMD_WORKSPACE_SPLIT_PREFIX.len()..];
                self.open_workspace_folder(std::path::Path::new(raw_path), true, window, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX) => {
                let raw_path = &other[CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX.len()..];
                self.toggle_workspace_folder_pin(raw_path, cx);
                return;
            }
            other if other.starts_with("core.profile.") => {
                if let Ok(idx) = other["core.profile.".len()..].parse::<usize>()
                    && let Some(profile) = self.state.local_profiles.profiles.get(idx)
                {
                    let target = profile.to_session_target();
                    self.open_local_session_with_policy(Some(target), None, window, cx);
                }
                return;
            }
            "core.new_window" => {
                queue.push_back(HostAction::OpenNewWindow);
                return;
            }
            "core.close_tab" => {
                queue.push_back(HostAction::CloseTab(self.state.active_tab));
                return;
            }
            "core.reopen_closed_tab" => {
                self.reopen_last_closed_tab(window, cx);
                return;
            }
            "core.open_keybindings" => {
                queue.push_back(HostAction::OpenSettingsTab(TAB_KEYBINDINGS.to_string()));
                return;
            }
            "core.toggle_always_on_top" => {
                self.toggle_always_on_top(window, cx);
                return;
            }
            "core.toggle_quake_window" => {
                self.toggle_quake_window(window, cx);
                return;
            }
            "core.exit_quake_mode" => {
                self.set_quake_enabled(false, window, cx);
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.quake_swap_bars" => {
                self.state.config.window.quake.layout.swap_bars =
                    !self.state.config.window.quake.layout.swap_bars;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.quake_toggle_compact_bars" => {
                self.state.config.window.quake.layout.compact_bars =
                    !self.state.config.window.quake.layout.compact_bars;
                self.chrome.quake_controller.saved_pre_zen_layout = None;
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.quake_toggle_zen" => {
                let zen = pawsh_config::QuakeLayoutPreset::Zen.layout();
                if self.state.config.window.quake.layout == zen {
                    self.state.config.window.quake.layout = self
                        .chrome
                        .quake_controller
                        .saved_pre_zen_layout
                        .take()
                        .unwrap_or_else(|| pawsh_config::QuakeLayoutPreset::Standard.layout());
                } else {
                    self.chrome.quake_controller.saved_pre_zen_layout =
                        Some(self.state.config.window.quake.layout.clone());
                    self.state.config.window.quake.layout = zen;
                }
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.quake_cycle_edge" => {
                self.state.config.window.quake.edge = self.state.config.window.quake.edge.next();
                self.refresh_active_quake_visor(window, cx);
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.quake_toggle_keep_open" => {
                self.chrome.quake_controller.keep_open_pinned =
                    !self.chrome.quake_controller.keep_open_pinned;
                cx.notify();
                return;
            }
            "core.minimize_to_tray" => {
                self.chrome.system_tray.minimize_to_tray(window);
                return;
            }
            "core.ui.set_active_sessions_display:top_tab" => {
                let follow = self.apply_active_sessions_display(
                    pawsh_config::ActiveSessionsDisplay::TopTab,
                    window,
                    cx,
                );
                queue.extend(follow);
                return;
            }
            "core.ui.set_active_sessions_display:left_list" => {
                let follow = self.apply_active_sessions_display(
                    pawsh_config::ActiveSessionsDisplay::LeftList,
                    window,
                    cx,
                );
                queue.extend(follow);
                return;
            }
            "core.ui.set_active_sessions_display:both" => {
                let follow = self.apply_active_sessions_display(
                    pawsh_config::ActiveSessionsDisplay::Both,
                    window,
                    cx,
                );
                queue.extend(follow);
                return;
            }
            other if other.starts_with("core.tabs.detach:") => {
                let raw_tab = &other["core.tabs.detach:".len()..];
                if let Ok(tab_id) =
                    serde_json::from_value::<TabId>(serde_json::Value::String(raw_tab.to_string()))
                {
                    self.detach_tab_to_new_window(tab_id, window, cx);
                }
                return;
            }
            other if other.starts_with("core.tabs.move_to_window:") => {
                let parts: Vec<&str> = other["core.tabs.move_to_window:".len()..]
                    .split(':')
                    .collect();
                if parts.len() == 2
                    && let (Ok(tab_id), Ok(target_window_id)) = (
                        serde_json::from_value::<TabId>(serde_json::Value::String(
                            parts[0].to_string(),
                        )),
                        serde_json::from_value::<WindowId>(serde_json::Value::String(
                            parts[1].to_string(),
                        )),
                    )
                {
                    let payload = pawsh_plugin_api::TabDragPayload::Tab {
                        source_window_id: self.state.window_id,
                        tab_id,
                        title: String::new(),
                        color: None,
                        pinned: false,
                    };
                    self.transfer_payload_to_window(
                        &payload,
                        target_window_id,
                        None,
                        None,
                        true,
                        None,
                        window,
                        cx,
                    );
                }
                return;
            }
            other if other.starts_with("core.tabs.core_drag_indicator:") => {
                let raw = &other["core.tabs.core_drag_indicator:".len()..];
                let next = if raw == "none" {
                    None
                } else if let Some((kind, id_str)) = raw.split_once(':')
                    && let Ok(tab_id) = serde_json::from_value::<TabId>(serde_json::Value::String(
                        id_str.to_string(),
                    ))
                {
                    match kind {
                        "before" => Some(pawsh_plugin_api::TabDropIndicator::BeforeTab(tab_id)),
                        "after" => Some(pawsh_plugin_api::TabDropIndicator::AfterTab(tab_id)),
                        _ => None,
                    }
                } else {
                    None
                };
                if self.layout.core_tab_drag_indicator != next {
                    self.layout.core_tab_drag_indicator = next;
                    cx.notify();
                }
                return;
            }
            other if other.starts_with("core.tabs.adopt:") => {
                let parts: Vec<&str> = other["core.tabs.adopt:".len()..].split(':').collect();
                if parts.len() == 4
                    && let (Ok(src_win_id), Ok(tab_id), Ok(after_num)) = (
                        serde_json::from_value::<WindowId>(serde_json::Value::String(
                            parts[0].to_string(),
                        )),
                        serde_json::from_value::<TabId>(serde_json::Value::String(
                            parts[1].to_string(),
                        )),
                        parts[3].parse::<u8>(),
                    )
                {
                    let target_tab_id = if parts[2] == "none" || parts[2] == "0" {
                        None
                    } else {
                        serde_json::from_value::<TabId>(serde_json::Value::String(
                            parts[2].to_string(),
                        ))
                        .ok()
                    };
                    self.request_cross_window_tab_adopt(
                        src_win_id,
                        tab_id,
                        target_tab_id,
                        after_num != 0,
                        cx,
                    );
                }
                return;
            }
            // Wave 1 spatial split-pane operations (`P1.7`): handle both `pawsh.split_panes.*` and `split.*`.
            "pawsh.split_panes.focus_up" | "split.focus_up" => {
                self.focus_pane_direction(SpatialDirection::Up, window, cx);
                return;
            }
            "pawsh.split_panes.focus_down" | "split.focus_down" => {
                self.focus_pane_direction(SpatialDirection::Down, window, cx);
                return;
            }
            "pawsh.split_panes.focus_left" | "split.focus_left" => {
                self.focus_pane_direction(SpatialDirection::Left, window, cx);
                return;
            }
            "pawsh.split_panes.focus_right" | "split.focus_right" => {
                self.focus_pane_direction(SpatialDirection::Right, window, cx);
                return;
            }
            "pawsh.split_panes.resize_up" | "split.resize_up" => {
                self.resize_pane_direction(SpatialDirection::Up, 0.05, cx);
                return;
            }
            "pawsh.split_panes.resize_down" | "split.resize_down" => {
                self.resize_pane_direction(SpatialDirection::Down, 0.05, cx);
                return;
            }
            "pawsh.split_panes.resize_left" | "split.resize_left" => {
                self.resize_pane_direction(SpatialDirection::Left, 0.05, cx);
                return;
            }
            "pawsh.split_panes.resize_right" | "split.resize_right" => {
                self.resize_pane_direction(SpatialDirection::Right, 0.05, cx);
                return;
            }
            "pawsh.split_panes.equalize" | "split.equalize" => {
                self.equalize_active_panes(cx);
                return;
            }
            "pawsh.split_panes.swap_next" | "split.swap_next" => {
                self.swap_focused_pane_next(cx);
                return;
            }
            "pawsh.split_panes.swap_up" | "split.swap_up" => {
                self.swap_focused_pane_direction(SpatialDirection::Up, cx);
                return;
            }
            "pawsh.split_panes.swap_down" | "split.swap_down" => {
                self.swap_focused_pane_direction(SpatialDirection::Down, cx);
                return;
            }
            "pawsh.split_panes.swap_left" | "split.swap_left" => {
                self.swap_focused_pane_direction(SpatialDirection::Left, cx);
                return;
            }
            "pawsh.split_panes.swap_right" | "split.swap_right" => {
                self.swap_focused_pane_direction(SpatialDirection::Right, cx);
                return;
            }
            "pawsh.split_panes.break_to_tab" | "split.break_to_tab" => {
                self.break_focused_pane_to_tab(window, cx);
                return;
            }
            "pawsh.split_panes.rotate_clockwise" | "split.rotate_clockwise" => {
                if self
                    .services
                    .plugin_host
                    .is_active(&PluginId::from("pawsh.split_panes"))
                {
                    self.rotate_active_panes(true, cx);
                }
                return;
            }
            "pawsh.split_panes.rotate_counter_clockwise" | "split.rotate_counter_clockwise" => {
                if self
                    .services
                    .plugin_host
                    .is_active(&PluginId::from("pawsh.split_panes"))
                {
                    self.rotate_active_panes(false, cx);
                }
                return;
            }
            "core.next_tab" => {
                self.cycle_tab(true, window, cx);
                return;
            }
            "core.prev_tab" => {
                self.cycle_tab(false, window, cx);
                return;
            }
            "core.select_tab_1_9" => {
                return;
            }
            "core.quit" => {
                self.request_window_close(CloseConfirmIntent::QuitApp, window, cx);
                return;
            }
            "core.toggle_settings" => {
                queue.push_back(HostAction::ToggleSettings);
                return;
            }
            "core.open_plugins" => {
                queue.push_back(HostAction::OpenSettingsTab(TAB_PLUGINS.to_string()));
                return;
            }
            "core.open_logs" => {
                queue.push_back(HostAction::OpenLogsDirectory);
                return;
            }
            "core.remove_legacy_shell_integration" => {
                self.open_settings_tab(TAB_TERMINAL.to_string(), cx);
                let title = self
                    .i18n_snapshot()
                    .msg(AppSettingsKey::ShellIntegrationSection)
                    .into_owned();
                self.state.settings_search_ui.highlighted_target = Some(SettingsHighlightTarget {
                    tab_id: TAB_TERMINAL.to_string(),
                    anchor_id: "shell_integration".to_string(),
                    title,
                });
                self.state
                    .settings_search_ui
                    .pending_anchor_scroll
                    .set(true);
                self.start_legacy_rc_scan_async(cx);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
                return;
            }
            "core.open_oobe" => {
                self.open_oobe_setup_window(window, cx);
                return;
            }
            "core.check_updates" => {
                if self.services.updater.is_enabled() {
                    self.services.updater.check_now(true);
                }
                queue.push_back(HostAction::OpenSettingsTab(TAB_ABOUT.to_string()));
                return;
            }
            "core.open_about" | "core.open_updates" => {
                queue.push_back(HostAction::OpenSettingsTab(TAB_ABOUT.to_string()));
                return;
            }
            "core.copy_selection" | "core.copy" => {
                self.act_copy(&CopySelection, window, cx);
                return;
            }
            "core.paste_clipboard" | "core.paste" => {
                self.act_paste(&PasteClipboard, window, cx);
                return;
            }
            "core.select_all" => {
                self.act_select_all(&SelectAll, window, cx);
                return;
            }
            "core.clear_scrollback" => {
                self.clear_active_scrollback(cx);
                return;
            }
            "core.toggle_line_timestamps" => {
                let next = !self.state.config.terminal.show_line_timestamps;
                self.state.config.terminal.show_line_timestamps = next;
                self.push_appearance_to_all_panes(cx);
                self.schedule_debounced_save(cx);
                cx.notify();
                return;
            }
            "core.toggle_auto_switch_ime_to_english" => {
                let next = !self.state.config.terminal.auto_switch_ime_to_english;
                self.handle_terminal_advanced_action(
                    &crate::core_settings::TerminalAdvancedAction::SetAutoSwitchImeToEnglish(next),
                    window,
                    cx,
                );
                return;
            }
            "core.history_search" => {
                self.open_history_search_overlay(window, cx);
                return;
            }
            "core.clear_history" => {
                self.open_clear_history_confirm(window, cx);
                return;
            }
            "core.history_ctrl_r_toggle" => {
                self.toggle_ctrl_r_mode_command(cx);
                return;
            }
            "core.scroll_page_up" => {
                self.act_scroll_page_up(&ScrollPageUp, window, cx);
                return;
            }
            "core.scroll_page_down" => {
                self.act_scroll_page_down(&ScrollPageDown, window, cx);
                return;
            }
            "core.scroll_to_bottom" => {
                self.act_scroll_to_bottom(&ScrollToBottom, window, cx);
                return;
            }
            "core.prev_prompt" => {
                self.act_prev_prompt(&PrevPrompt, window, cx);
                return;
            }
            "core.next_prompt" => {
                self.act_next_prompt(&NextPrompt, window, cx);
                return;
            }
            "core.select_last_output" => {
                self.act_select_last_output(&SelectLastOutput, window, cx);
                return;
            }
            "core.copy_last_output" => {
                self.act_copy_last_output(&CopyLastOutput, window, cx);
                return;
            }
            "core.copy_last_command" => {
                self.act_copy_last_command(&CopyLastCommand, window, cx);
                return;
            }
            "core.rerun_last_command" => {
                self.act_rerun_last_command(&RerunLastCommand, window, cx);
                return;
            }
            "core.font_zoom_in" => {
                self.adjust_font_size(0.5, cx);
                return;
            }
            "core.font_zoom_out" => {
                self.adjust_font_size(-0.5, cx);
                return;
            }
            "core.font_zoom_reset" => {
                self.reset_font_zoom(cx);
                return;
            }
            "core.ui_scale_in" => {
                self.adjust_ui_scale(UiScale::STEP, window, cx);
                return;
            }
            "core.ui_scale_out" => {
                self.adjust_ui_scale(-UiScale::STEP, window, cx);
                return;
            }
            "core.ui_scale_reset" => {
                self.set_ui_scale(UiScale::DEFAULT, window, cx);
                return;
            }
            "core.ui_density_toggle" => {
                self.toggle_ui_density(window, cx);
                return;
            }
            "core.ui_density_comfortable" => {
                self.set_ui_density(pawsh_config::UiDensity::Comfortable, window, cx);
                return;
            }
            "core.ui_density_compact" => {
                self.set_ui_density(pawsh_config::UiDensity::Compact, window, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_PANEL_DOCK_LEFT_PREFIX) => {
                let pid = &other[CORE_CMD_PANEL_DOCK_LEFT_PREFIX.len()..];
                self.set_plugin_panel_dock(pid, pawsh_config::SidePanelDock::Left, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_PANEL_DOCK_RIGHT_PREFIX) => {
                let pid = &other[CORE_CMD_PANEL_DOCK_RIGHT_PREFIX.len()..];
                self.set_plugin_panel_dock(pid, pawsh_config::SidePanelDock::Right, cx);
                return;
            }
            other if other.starts_with(CORE_CMD_PANEL_DOCK_TOGGLE_PREFIX) => {
                let pid = &other[CORE_CMD_PANEL_DOCK_TOGGLE_PREFIX.len()..];
                self.toggle_plugin_panel_dock(pid, cx);
                return;
            }
            "core.option_as_alt_cycle" => {
                let next = self.state.config.terminal.option_as_alt.next();
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetOptionAsAlt(next),
                    window,
                    cx,
                );
                return;
            }
            "core.option_as_alt_none" => {
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetOptionAsAlt(pawsh_config::OptionAsAlt::None),
                    window,
                    cx,
                );
                return;
            }
            "core.option_as_alt_left" => {
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetOptionAsAlt(pawsh_config::OptionAsAlt::Left),
                    window,
                    cx,
                );
                return;
            }
            "core.option_as_alt_right" => {
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetOptionAsAlt(pawsh_config::OptionAsAlt::Right),
                    window,
                    cx,
                );
                return;
            }
            "core.option_as_alt_both" => {
                self.handle_core_terminal_action(
                    CoreTerminalAction::SetOptionAsAlt(pawsh_config::OptionAsAlt::Both),
                    window,
                    cx,
                );
                return;
            }
            // Wave 3b Recorder export bridge -> live `SessionWorkerHandle` / `TerminalEngine` scrollback
            #[cfg(feature = "plugin-recorder")]
            "pawsh.recorder.export_text" => {
                self.export_active_session_via_recorder(pawsh_term::ExportFormat::PlainText, cx);
                return;
            }
            #[cfg(feature = "plugin-recorder")]
            "pawsh.recorder.export_ansi" => {
                self.export_active_session_via_recorder(pawsh_term::ExportFormat::RawAnsi, cx);
                return;
            }
            #[cfg(feature = "plugin-recorder")]
            "pawsh.recorder.export_html" => {
                self.export_active_session_via_recorder(pawsh_term::ExportFormat::StyledHtml, cx);
                return;
            }
            // Wave 3b Command Palette -> Snippets runtime launch bridge
            other if other.starts_with("pawsh.snippets.launch:") => {
                self.launch_snippet_command(&other["pawsh.snippets.launch:".len()..], queue);
                return;
            }
            // Wave 3b Command Blocks failed block -> AI "Explain & Fix" bridge
            other if other.starts_with("pawsh.ai.explain_failed_command:") => {
                self.invoke_ai_explain_failed_block(
                    &other["pawsh.ai.explain_failed_command:".len()..],
                    queue,
                    window,
                    cx,
                );
                return;
            }
            _ => {}
        }

        let Some(owner) = self
            .services
            .plugin_host
            .commands()
            .owner_of(cmd_id)
            .cloned()
            .or_else(|| {
                let (prefix, _) = cmd_id.as_str().split_once(':')?;
                let pid = PluginId::new(prefix);
                self.services.plugin_host.is_active(&pid).then_some(pid)
            })
        else {
            return;
        };

        #[cfg(feature = "external-plugins")]
        if let Some(ext_host) = self
            .services
            .plugin_host
            .services()
            .get::<pawsh_plugin_runtime::ExternalPluginHost>()
            && ext_host.command_specs().iter().any(|c| c.id == *cmd_id)
        {
            self.invoke_external_palette_command_async(cmd_id.clone(), cx);
            return;
        }

        let emitted = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_command(&owner, cmd_id, view, window, cx)
        });
        queue.extend(emitted);
        cx.notify();
    }

    /// Exports the active session's live `TerminalEngine` scrollback/viewport via `RecorderService`
    /// (`pawsh.recorder.export_text` / `export_ansi` / `export_html` & Settings export buttons).
    #[cfg(feature = "plugin-recorder")]
    fn export_active_session_via_recorder(
        &mut self,
        format: pawsh_term::ExportFormat,
        cx: &mut Context<Self>,
    ) {
        use pawsh_core::SessionNotice;

        let i18n = self.i18n_snapshot();
        let Some((_, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(service) = self
            .services
            .plugin_host
            .services()
            .get::<pawsh_plugin_recorder::RecorderService>()
        else {
            return;
        };
        let Some(worker) = self.sessions.manager.get(session_id).cloned() else {
            self.show_session_notice(
                session_id,
                SessionNotice::warning(i18n.msg(WorkbenchKey::RecorderExportNoSession), 4000),
                cx,
            );
            return;
        };
        let target = self
            .state
            .sessions
            .get(&session_id)
            .map_or_else(pawsh_core::SessionTarget::local_default, |m| {
                m.target.clone()
            });
        let palette = self.chrome.theme.palette.clone();
        let result = worker
            .with_engine(|engine| service.export_engine(engine, format, None, &palette, &target));
        let fmt_label = match format {
            pawsh_term::ExportFormat::PlainText => "TXT",
            pawsh_term::ExportFormat::RawAnsi => "ANSI",
            pawsh_term::ExportFormat::StyledHtml => "HTML",
        };
        match result {
            Ok(path) => {
                let path_str = path.display().to_string();
                let msg = i18n.fmt(WorkbenchKey::recorder_export_saved(fmt_label, &path_str));
                self.show_session_notice(session_id, SessionNotice::success(msg, 4500), cx);
            }
            Err(err) => {
                let err_str = err.to_string();
                let msg = i18n.fmt(WorkbenchKey::recorder_export_failed(&err_str));
                self.show_session_notice(session_id, SessionNotice::warning(msg, 5000), cx);
            }
        }
    }

    /// Launches a snippet chosen in Command Palette (`pawsh.snippets.launch:<mode>:<id>`).
    ///
    /// Routes through `pawsh.snippets` (`SnippetsMessage::LaunchSnippet`) when active so full
    /// `{{host}}`/`{{cwd}}` expansion and interactive parameter prompts run natively, with a
    /// decoupled fallback to `SnippetProvider::get_snippet` + `SendSessionInput`.
    fn launch_snippet_command(&mut self, rest: &str, queue: &mut VecDeque<HostAction>) {
        let Some((mode_str, snippet_id)) = rest.split_once(':') else {
            return;
        };
        let snippet_id = snippet_id.trim();
        if snippet_id.is_empty() {
            return;
        }
        let execute = mode_str.eq_ignore_ascii_case("execute");

        let active_session = self.state.active_pane_and_session().map(|(_, sid)| sid);

        #[cfg(feature = "plugin-snippets")]
        if self
            .services
            .plugin_host
            .is_active(&PluginId::from(pawsh_plugin_snippets::PLUGIN_ID))
        {
            let meta = active_session.and_then(|sid| self.state.sessions.get(&sid));
            let mode = if execute {
                pawsh_plugin_snippets::ExecutionMode::Execute
            } else {
                pawsh_plugin_snippets::ExecutionMode::Insert
            };
            let req = pawsh_plugin_snippets::LaunchSnippetRequest {
                snippet_id: snippet_id.to_string(),
                mode,
                active_session,
                target: meta.map(|m| m.target.clone()),
                session_title: meta.map(|m| m.title.clone()),
                cwd: meta.and_then(|m| m.cwd.clone()),
                broadcast_targets: Vec::new(),
            };
            queue.push_back(HostAction::plugin_message(
                pawsh_plugin_snippets::PLUGIN_ID,
                pawsh_plugin_snippets::SnippetsMessage::LaunchSnippet(Box::new(req)),
            ));
            return;
        }

        // Decoupled fallback for any external/mock `SnippetProvider` without `pawsh.snippets`.
        if let Some(session_id) = active_session
            && let Some(provider_arc) = self
                .services
                .plugin_host
                .services()
                .get::<Arc<dyn SnippetProvider>>()
            && let Some(snippet) = provider_arc.get_snippet(snippet_id)
        {
            let mut bytes = snippet.command.into_bytes();
            if execute && !bytes.ends_with(b"\r") && !bytes.ends_with(b"\n") {
                bytes.push(b'\r');
            }
            if !bytes.is_empty() {
                queue.push_back(HostAction::SendSessionInput { session_id, bytes });
            }
        }
    }

    /// Bridges a failed OSC 133 command block's "Explain & Fix" action
    /// (`pawsh.ai.explain_failed_command:<session_id>:<block_id>`) into `pawsh.ai`.
    fn invoke_ai_explain_failed_block(
        &mut self,
        rest: &str,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base_cmd = CommandId::from("pawsh.ai.explain_failed_command");
        let Some(owner) = self
            .services
            .plugin_host
            .commands()
            .owner_of(&base_cmd)
            .cloned()
        else {
            return;
        };

        // Drain pending observer lines first so `pawsh.ai` has the freshest output tail.
        self.drain_observer_lines(window, cx);

        if let Some((sid_raw, block_raw)) = rest.split_once(':')
            && let (Ok(session_id), Ok(block_num)) = (
                serde_json::from_value::<SessionId>(serde_json::Value::String(sid_raw.to_string())),
                block_raw.parse::<u64>(),
            )
        {
            let block_id = CommandBlockId(block_num);
            if let Some((tab_id, pane_id)) = self.tab_and_pane_for_session(session_id) {
                self.select_tab_by_id(tab_id, window, cx);
                self.focus_pane_by_id(pane_id, window, cx);

                // Seed the exact failed block's command, exit code, and CWD into domain
                // `ON_COMMAND_FINISHED` subscribers (`pawsh.ai`, not desktop notifications).
                if let Some(worker) = self.sessions.manager.get(session_id).cloned() {
                    let (command, exit_code, duration_ms, cwd) = worker.with_engine(|engine| {
                        let block = engine
                            .command_blocks()
                            .iter()
                            .rev()
                            .find(|b| b.id == block_id);
                        let cmd = block
                            .map(|b| b.command_text.clone())
                            .filter(|s| !s.is_empty())
                            .or_else(|| engine.extract_block_command(block_id))
                            .unwrap_or_default();
                        let exit = block.and_then(|b| match b.state {
                            pawsh_core::CommandBlockState::Finished { exit_code } => exit_code,
                            _ => None,
                        });
                        let dur = block.and_then(|b| b.duration_ms).unwrap_or(0);
                        let cwd = block
                            .and_then(|b| b.cwd.clone())
                            .or_else(|| engine.cwd().map(ToOwned::to_owned));
                        (cmd, exit, dur, cwd)
                    });
                    if let Some(code) = exit_code
                        && code != 0
                    {
                        let session_title = self
                            .state
                            .sessions
                            .get(&session_id)
                            .map_or_default(|m| m.title.clone());
                        let seed_ev = HostEvent::CommandFinished {
                            window_id: self.state.window_id.as_u64(),
                            tab_id,
                            pane_id,
                            session_id,
                            block_id: block_num,
                            command,
                            exit_code: Some(code),
                            duration_ms,
                            cwd,
                            session_title,
                            window_focused: window.is_window_active(),
                            pane_focused: true,
                        };
                        let domain_actions =
                            self.services.plugin_host.dispatch_host_event(&seed_ev);
                        queue.extend(domain_actions);
                    }
                }
            }
        }

        let emitted = self.with_render_view(window, cx, |ui_ext, view, window, cx| {
            ui_ext.handle_command(&owner, &base_cmd, view, window, cx)
        });
        queue.extend(emitted);
        cx.notify();
    }
}
