//! Window title synchronization, OS taskbar progress indicators, and batched
//! SessionControlEvent processing (OSC 133 markers, CWD, notifications, exit, bell).

use super::workspace_persistence::unix_epoch_ms;
use super::{PawshWorkbench, a11y, backdrop_blur, window_modes};
use gpui_kit::{ClipboardItem, Context, Window};
use pawsh_core::{
    ConnectionState, NotificationProtocol, Osc133Marker, SessionControlEvent, SessionId,
    SessionReconnectUpdate, TerminalNotificationUrgency,
    TerminalProgressState as CoreProgressState, TerminalProtocolEvent,
};
use pawsh_plugin_api::{
    HookFlags, HostAction, HostEvent, NotificationUrgency, SessionCwdUpdate,
    TerminalNotificationPayload, TerminalNotificationSource, TerminalProgressState,
    TerminalProgressUpdate,
};
use pawsh_term::worker::SessionWorkerHandle;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;

impl PawshWorkbench {
    /// Synchronizes the native OS window title with the active tab and optional running command.
    pub(super) fn sync_window_title(&mut self, window: &mut Window) {
        let title = self.state.active_window_title();
        window.set_window_title(&title);
        a11y::sync_window_root_title(&mut self.overlays.a11y, &title);
    }

    /// Synchronizes OS taskbar progress (`OSC 9;4`) with this window's live session progress,
    /// deduplicating steady-state no-op updates.
    pub(super) fn sync_taskbar_progress(&mut self, window: &Window) {
        let next = self.state.effective_window_taskbar_progress();
        if self.chrome.last_applied_taskbar_progress == Some(next) {
            return;
        }
        self.chrome.last_applied_taskbar_progress = Some(next);
        window_modes::apply_taskbar_progress(window, next);
    }

    /// Unconditionally pushes this window's current effective taskbar progress to the OS
    /// (used at startup and on window activation to recover cleanly if Explorer restarted).
    pub(super) fn force_sync_taskbar_progress(&mut self, window: &Window) {
        let next = self.state.effective_window_taskbar_progress();
        self.chrome.last_applied_taskbar_progress = Some(next);
        window_modes::apply_taskbar_progress(window, next);
    }

    /// Clears any active OSC 9;4 progress indicator for `session_id` across the terminal engine,
    /// `CoreState`, plugins (status bar & tab strip), and OS taskbar. Returns `true` if active
    /// progress was cleared.
    pub(super) fn clear_session_progress(
        &mut self,
        session_id: SessionId,
        follow: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let engine_cleared = self
            .sessions
            .manager
            .get(session_id)
            .is_some_and(SessionWorkerHandle::clear_progress);
        let meta_cleared = self
            .state
            .sessions
            .get_mut(&session_id)
            .is_some_and(|meta| meta.progress.take().is_some());
        let tab_pane = self.tab_and_pane_for_session(session_id);
        if let Some((tid, _)) = tab_pane {
            let _ = self.state.recompute_tab_progress(tid);
        }
        let changed = engine_cleared || meta_cleared;
        if changed {
            self.broadcast_host_event(
                &HostEvent::TerminalProgressChanged {
                    session_id,
                    pane_id: tab_pane.map(|(_, pid)| pid),
                    tab_id: tab_pane.map(|(tid, _)| tid),
                    progress: TerminalProgressUpdate::hidden(),
                },
                follow,
                window,
                cx,
            );
        }
        self.sync_taskbar_progress(window);
        changed
    }

    pub(super) fn handle_control_event_batch(
        &mut self,
        batch: Vec<(SessionId, SessionControlEvent)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut needs_notify = false;
        let mut hub_dirty = false;
        let mut title_dirty = false;
        let mut follow = VecDeque::new();
        let mut reconnect_updated_sessions: Vec<SessionId> = Vec::new();

        for (session_id, ev) in batch {
            match ev {
                SessionControlEvent::StateChanged(new_state) => {
                    let mut cleared_running_cmd = false;
                    let mut entered_inactive_state = false;
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && meta.connection_state != new_state
                    {
                        match &new_state {
                            ConnectionState::Failed { error } => {
                                tracing::error!(
                                    %session_id,
                                    transport = %meta.target.transport_id,
                                    %error,
                                    "session entered failed state"
                                );
                            }
                            ConnectionState::Reconnecting { attempt } => {
                                tracing::warn!(
                                    %session_id,
                                    transport = %meta.target.transport_id,
                                    attempt,
                                    "session reconnecting"
                                );
                            }
                            ConnectionState::Connected => {
                                tracing::info!(
                                    %session_id,
                                    transport = %meta.target.transport_id,
                                    "session connected"
                                );
                            }
                            ConnectionState::Disconnected { reason } => {
                                tracing::info!(
                                    %session_id,
                                    transport = %meta.target.transport_id,
                                    reason = ?reason,
                                    "session disconnected"
                                );
                            }
                            ConnectionState::Connecting | ConnectionState::Authenticating => {
                                tracing::debug!(
                                    %session_id,
                                    transport = %meta.target.transport_id,
                                    state = ?new_state,
                                    "session state changed"
                                );
                            }
                        }
                        if matches!(
                            new_state,
                            ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
                        ) {
                            entered_inactive_state = true;
                            meta.last_submitted_remote_command = None;
                            if meta.last_broadcast_running_command.take().is_some() {
                                cleared_running_cmd = true;
                            }
                            if meta.running_command.take().is_some() {
                                title_dirty = true;
                            }
                        }
                        meta.connection_state = new_state.clone();
                        if matches!(
                            new_state,
                            ConnectionState::Connecting
                                | ConnectionState::Authenticating
                                | ConnectionState::Connected
                        ) {
                            meta.reconnect_status = None;
                        }
                        if matches!(new_state, ConnectionState::Connected)
                            && meta.target.is_local()
                            && !meta.has_osc133
                            && self.should_poll_foreground_process()
                        {
                            self.services.fg_cmd_poll_notify.notify_one();
                        }
                        needs_notify = true;
                        hub_dirty = true;
                        self.bump_plugin_window_revision();
                    }
                    if cleared_running_cmd {
                        self.broadcast_host_event(
                            &HostEvent::SessionRunningCommandChanged {
                                session_id,
                                command: None,
                            },
                            &mut follow,
                            window,
                            cx,
                        );
                    }
                    if entered_inactive_state
                        && self.clear_session_progress(session_id, &mut follow, window, cx)
                    {
                        needs_notify = true;
                    }
                    if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                        pane.update(cx, |p, cx| p.set_connection_state(new_state.clone(), cx));
                    }
                    for desktop in self.sessions.desktop_pane_views.values() {
                        if desktop.read(cx).session_id == session_id {
                            desktop
                                .update(cx, |p, cx| p.set_connection_state(new_state.clone(), cx));
                            break;
                        }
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
                        title_dirty = true;
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionTitleChanged { session_id, title },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::CwdChanged(cwd) => {
                    let pane_id = self
                        .tab_and_pane_for_session(session_id)
                        .map(|(_, pid)| pid);
                    let parsed = SessionCwdUpdate::parse_osc7(session_id, pane_id, &cwd);
                    if let Some(ref update) = parsed
                        && let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && meta.cwd.as_deref() != Some(update.cwd.as_str())
                    {
                        meta.cwd = Some(update.cwd.clone());
                        self.schedule_workspace_state_save(window, cx);
                    }
                    self.broadcast_host_event(
                        &HostEvent::CwdChanged { session_id, cwd },
                        &mut follow,
                        window,
                        cx,
                    );
                    if let Some(update) = parsed {
                        self.broadcast_host_event(
                            &HostEvent::SessionCwdUpdated(update),
                            &mut follow,
                            window,
                            cx,
                        );
                    }
                }
                SessionControlEvent::CommandBlockChanged { block_id, marker } => {
                    let prev_running_cmd = self
                        .state
                        .sessions
                        .get(&session_id)
                        .and_then(|m| m.running_command.clone());
                    // Track live running command in session title via OSC 133 (instant, 0 polling).
                    let mut broadcast_running_cmd: Option<Option<String>> = None;
                    let running_cmd_changed = match marker {
                        Osc133Marker::CommandExecuted => {
                            let raw_cmd = self
                                .sessions
                                .manager
                                .get(session_id)
                                .and_then(SessionWorkerHandle::running_command);
                            if let Some(meta) = self.state.sessions.get_mut(&session_id)
                                && meta.last_broadcast_running_command != raw_cmd
                            {
                                meta.last_broadcast_running_command.clone_from(&raw_cmd);
                                broadcast_running_cmd = Some(raw_cmd.clone());
                            }
                            self.state.set_session_running_command(
                                session_id,
                                raw_cmd.as_deref(),
                                true,
                            )
                        }
                        Osc133Marker::CommandFinished { .. } | Osc133Marker::PromptStart => {
                            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                meta.last_submitted_remote_command = None;
                                if meta.last_broadcast_running_command.take().is_some() {
                                    broadcast_running_cmd = Some(None);
                                }
                            }
                            self.state
                                .set_session_running_command(session_id, None, true)
                        }
                        Osc133Marker::CommandStart => {
                            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                meta.has_osc133 = true;
                            }
                            false
                        }
                    };
                    if let Some(command) = broadcast_running_cmd {
                        self.broadcast_host_event(
                            &HostEvent::SessionRunningCommandChanged {
                                session_id,
                                command,
                            },
                            &mut follow,
                            window,
                            cx,
                        );
                    }
                    if running_cmd_changed {
                        needs_notify = true;
                        hub_dirty = true;
                        title_dirty = true;
                    }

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
                    if let Osc133Marker::CommandFinished { exit_code } = marker {
                        let a11y_active = self.refresh_a11y_active_hint();
                        let plugin_wants = self
                            .services
                            .plugin_host
                            .hook_mask()
                            .is_active(HookFlags::ON_COMMAND_FINISHED);
                        let history_wants = self.state.config.history.enabled;
                        if a11y_active || plugin_wants || history_wants {
                            let tab_pane = self.tab_and_pane_for_session(session_id);
                            if plugin_wants && tab_pane.is_some() {
                                // Flush any completed output lines into observers (e.g. `pawsh.ai`) BEFORE
                                // broadcasting `CommandFinished` so failed command diagnosis captures the full tail.
                                self.drain_observer_lines(window, cx);
                            }
                            let (command, started_with_space, duration_ms, cwd) =
                                match self.sessions.manager.get(session_id) {
                                    Some(worker) => worker.with_engine(|engine| {
                                        let block = engine
                                            .command_blocks()
                                            .iter()
                                            .rev()
                                            .find(|b| b.id == block_id);
                                        let cmd = block
                                            .map(|b| b.command_text.clone())
                                            .filter(|s| !s.trim().is_empty())
                                            .or(prev_running_cmd)
                                            .unwrap_or_default();
                                        let space = engine.block_started_with_space(block_id);
                                        let dur = block.and_then(|b| b.duration_ms);
                                        let cwd = block
                                            .and_then(|b| b.cwd.clone())
                                            .or_else(|| engine.cwd().map(ToOwned::to_owned));
                                        (cmd, space, dur, cwd)
                                    }),
                                    None => {
                                        (prev_running_cmd.unwrap_or_default(), false, None, None)
                                    }
                                };
                            if history_wants {
                                self.record_osc133_completed_command(
                                    session_id,
                                    command.clone(),
                                    started_with_space,
                                    exit_code,
                                    duration_ms,
                                    cwd.clone(),
                                );
                            }
                            if a11y_active {
                                let cmd_opt =
                                    (!command.trim().is_empty()).then_some(command.as_str());
                                let _ = self
                                    .overlays
                                    .a11y
                                    .terminal_mut()
                                    .announce_command_finished(cmd_opt, exit_code, unix_epoch_ms());
                                let _ = self.overlays.a11y.flush_announcements();
                            }
                            if plugin_wants && let Some((tab_id, pane_id)) = tab_pane {
                                let session_title = self
                                    .state
                                    .sessions
                                    .get(&session_id)
                                    .map_or_default(|m| m.title.clone());
                                let window_focused = window.is_window_active();
                                let pane_focused = self
                                    .state
                                    .active_pane_and_session()
                                    .is_some_and(|(active_pid, _)| {
                                        tab_id == self.state.active_tab && active_pid == pane_id
                                    });
                                self.broadcast_host_event(
                                    &HostEvent::CommandFinished {
                                        window_id: self.state.window_id.as_u64(),
                                        tab_id,
                                        pane_id,
                                        session_id,
                                        block_id: block_id.0,
                                        command,
                                        exit_code,
                                        duration_ms: duration_ms.unwrap_or(0),
                                        cwd,
                                        session_title,
                                        window_focused,
                                        pane_focused,
                                    },
                                    &mut follow,
                                    window,
                                    cx,
                                );
                            }
                        }
                    }
                    if self.services.ui_extensions.has_pane_overlays() {
                        needs_notify = true;
                    }
                }
                SessionControlEvent::BackgroundActivity => {
                    if self
                        .services
                        .plugin_host
                        .hook_mask()
                        .is_active(HookFlags::ON_OUTPUT_BURST)
                    {
                        self.broadcast_host_event(
                            &HostEvent::SessionBackgroundActivity { session_id },
                            &mut follow,
                            window,
                            cx,
                        );
                        needs_notify = true;
                    }
                }
                SessionControlEvent::ClipboardStore(text) => {
                    let allow_clipboard = if let Some(desktop) = self
                        .sessions
                        .desktop_pane_views
                        .values()
                        .find(|p| p.read(cx).session_id == session_id)
                    {
                        desktop
                            .read(cx)
                            .live_settings()
                            .clipboard_mode
                            .allows_receive()
                    } else {
                        self.state.config.terminal.osc52_clipboard
                    };
                    if allow_clipboard && !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                SessionControlEvent::Notice(notice) => {
                    let is_visible_pane_showing_reconnect = self
                        .find_pane_entity_by_session(session_id)
                        .is_some_and(|pane| {
                            let p = pane.read(cx);
                            p.is_visible_pane() && p.has_visible_connection_banner()
                        });
                    let is_reconnect_notice = reconnect_updated_sessions.contains(&session_id)
                        || (notice.transient_ms == 0
                            && self
                                .state
                                .sessions
                                .get(&session_id)
                                .is_some_and(|m| m.connection_state.is_reconnecting()));
                    if !(is_visible_pane_showing_reconnect && is_reconnect_notice) {
                        self.show_session_notice(session_id, notice, cx);
                    }
                    needs_notify = true;
                }
                SessionControlEvent::Bell => {
                    window_modes::play_audio_bell(&self.state.config.terminal.audio_bell);
                    if self.state.config.terminal.visual_bell
                        && let Some(pane) = self.find_pane_entity_by_session(session_id)
                    {
                        pane.update(cx, |view, cx| {
                            view.trigger_visual_bell(cx);
                        });
                    }
                    self.broadcast_host_event(
                        &HostEvent::SessionBell { session_id },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                SessionControlEvent::PluginEvent(plugin_ev) => {
                    match TerminalProtocolEvent::from_plugin_event(&plugin_ev) {
                        Some(TerminalProtocolEvent::ProgressChanged(prog)) => {
                            let api_state = match prog.state {
                                CoreProgressState::Hidden => TerminalProgressState::Hidden,
                                CoreProgressState::Normal => TerminalProgressState::Normal,
                                CoreProgressState::Error => TerminalProgressState::Error,
                                CoreProgressState::Indeterminate => {
                                    TerminalProgressState::Indeterminate
                                }
                                CoreProgressState::Paused => TerminalProgressState::Paused,
                            };
                            let mut update = TerminalProgressUpdate {
                                state: api_state,
                                progress: prog.progress,
                            }
                            .clamped();
                            let mut wake_fg_poll = false;
                            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                if matches!(
                                    meta.connection_state,
                                    ConnectionState::Disconnected { .. }
                                        | ConnectionState::Failed { .. }
                                ) {
                                    update = TerminalProgressUpdate::hidden();
                                }
                                meta.progress = (update.state != TerminalProgressState::Hidden)
                                    .then_some(update);
                                if update.state != TerminalProgressState::Hidden
                                    && meta.target.is_local()
                                    && !meta.has_osc133
                                    && matches!(meta.connection_state, ConnectionState::Connected)
                                {
                                    wake_fg_poll = true;
                                }
                            }
                            let tab_pane = self.tab_and_pane_for_session(session_id);
                            if let Some((tid, _)) = tab_pane {
                                let _ = self.state.recompute_tab_progress(tid);
                            }
                            self.sync_taskbar_progress(window);
                            if wake_fg_poll {
                                self.services.fg_cmd_poll_notify.notify_one();
                            }
                            self.broadcast_host_event(
                                &HostEvent::TerminalProgressChanged {
                                    session_id,
                                    pane_id: tab_pane.map(|(_, pid)| pid),
                                    tab_id: tab_pane.map(|(tid, _)| tid),
                                    progress: update,
                                },
                                &mut follow,
                                window,
                                cx,
                            );
                            needs_notify = true;
                        }
                        Some(TerminalProtocolEvent::Notification(notif)) => {
                            if self.refresh_a11y_active_hint() {
                                let _ = self
                                    .overlays
                                    .a11y
                                    .terminal_mut()
                                    .announce_notification(&notif, unix_epoch_ms());
                                let _ = self.overlays.a11y.flush_announcements();
                            }
                            let source = match notif.protocol {
                                NotificationProtocol::Osc9 => TerminalNotificationSource::Osc9,
                                NotificationProtocol::Osc99 => TerminalNotificationSource::Osc99,
                                NotificationProtocol::Osc777 => TerminalNotificationSource::Osc777,
                            };
                            let urgency = match notif.urgency {
                                TerminalNotificationUrgency::Low => NotificationUrgency::Low,
                                TerminalNotificationUrgency::Normal => NotificationUrgency::Normal,
                                TerminalNotificationUrgency::Critical => {
                                    NotificationUrgency::Critical
                                }
                            };
                            let tab_pane = self.tab_and_pane_for_session(session_id);
                            let pane_focused = tab_pane.is_some_and(|(tid, pid)| {
                                tid == self.state.active_tab
                                    && self
                                        .state
                                        .active_pane_and_session()
                                        .is_some_and(|(active_pid, _)| active_pid == pid)
                            });
                            let payload = TerminalNotificationPayload {
                                source,
                                title: notif.title,
                                body: notif.body,
                                id: notif.id,
                                urgency,
                            };
                            self.broadcast_host_event(
                                &HostEvent::TerminalNotification {
                                    session_id,
                                    pane_id: tab_pane.map(|(_, pid)| pid),
                                    tab_id: tab_pane.map(|(tid, _)| tid),
                                    window_id: Some(self.state.window_id.as_u64()),
                                    window_focused: window.is_window_active(),
                                    pane_focused,
                                    notification: payload,
                                },
                                &mut follow,
                                window,
                                cx,
                            );
                        }
                        Some(TerminalProtocolEvent::ClipboardLoad(req)) => {
                            if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                                pane.update(cx, |pane, cx| {
                                    pane.handle_clipboard_load_request(req, cx);
                                });
                            }
                        }
                        Some(TerminalProtocolEvent::PromptCommandSubmitted(captured)) => {
                            if self.record_prompt_submitted_command(
                                session_id,
                                &captured.command,
                                captured.started_with_space,
                                captured.cwd,
                            ) {
                                needs_notify = true;
                            }
                        }
                        None => {
                            if let Some(reconn) =
                                SessionReconnectUpdate::from_plugin_event(&plugin_ev)
                            {
                                if !reconnect_updated_sessions.contains(&session_id) {
                                    reconnect_updated_sessions.push(session_id);
                                }
                                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                    meta.reconnect_status = Some(reconn.clone());
                                }
                                if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                                    pane.update(cx, |p, cx| {
                                        p.apply_reconnect_update(&reconn, cx);
                                    });
                                }
                                self.broadcast_host_event(
                                    &HostEvent::SessionTransportEvent(plugin_ev),
                                    &mut follow,
                                    window,
                                    cx,
                                );
                                hub_dirty = true;
                                self.bump_plugin_window_revision();
                            } else if let Some(xfer_ev) =
                                pawsh_term::transfer::TerminalTransferEvent::from_plugin_event(
                                    &plugin_ev,
                                )
                            {
                                self.handle_terminal_transfer_event(
                                    session_id, xfer_ev, window, cx,
                                );
                            } else {
                                self.broadcast_host_event(
                                    &HostEvent::SessionTransportEvent(plugin_ev),
                                    &mut follow,
                                    window,
                                    cx,
                                );
                            }
                            needs_notify = true;
                        }
                    }
                }
                SessionControlEvent::Exited { code } => {
                    let should_auto_close =
                        self.sessions.auto_close_sessions.remove(&session_id) && code == Some(0);
                    if code.is_some_and(|c| c != 0) {
                        tracing::warn!(%session_id, exit_code = ?code, auto_closed = should_auto_close, "session exited with non-zero status");
                    } else {
                        tracing::info!(%session_id, exit_code = ?code, auto_closed = should_auto_close, "session exited");
                    }
                    if should_auto_close {
                        let target_pane = self.state.tabs.iter().find_map(|tab| {
                            tab.terminal_leaves()
                                .into_iter()
                                .find_map(|(pid, sid)| (sid == session_id).then_some((tab.id, pid)))
                        });
                        if let Some((tab_id, pane_id)) = target_pane {
                            let is_sole_pane_in_window =
                                self.state.tabs.len() == 1
                                    && self.state.tabs.first().is_some_and(|t| {
                                        t.id == tab_id && t.layout.pane_count() <= 1
                                    });
                            if is_sole_pane_in_window {
                                self.sessions.observer_bridge.cleanup_session(session_id);
                                self.sessions.workers_map.write().remove(&session_id);
                                self.overlays.search_overlay_store.remove(session_id);
                                self.sessions
                                    .command_line_tracker
                                    .remove_session(session_id);
                                self.sessions.manager.close_session(session_id);
                                self.state.sessions.remove(&session_id);
                                self.chrome.force_closing = true;
                                self.chrome.last_applied_taskbar_progress =
                                    Some(TerminalProgressUpdate::hidden());
                                window_modes::apply_taskbar_progress(
                                    window,
                                    TerminalProgressUpdate::hidden(),
                                );
                                self.chrome.system_tray.remove_tray_icon();
                                self.chrome.window_alive.store(false, Ordering::Release);
                                self.services
                                    .workspace_hub
                                    .unregister_window(self.state.window_id);
                                self.services
                                    .workspace_hub
                                    .remove_window_snapshot(self.state.window_id);
                                if !self.chrome.ephemeral_exec_window {
                                    self.flush_workspace_state_sync_excluding(
                                        self.state.window_id,
                                        window,
                                    );
                                }
                                self.bump_shared_ui_revision(cx);
                                backdrop_blur::remove_window_backdrop_blur(window, cx);
                                window.remove_window();
                                return;
                            }
                            self.close_pane_by_id(pane_id, window, cx);
                            continue;
                        }
                    }

                    let reason = code.filter(|&c| c != 0).map(|c| format!("exit {c}"));
                    let next = ConnectionState::Disconnected { reason };
                    if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                        meta.connection_state = next.clone();
                        if meta.running_command.take().is_some() {
                            title_dirty = true;
                        }
                        needs_notify = true;
                        hub_dirty = true;
                        self.bump_plugin_window_revision();
                    }
                    if self.clear_session_progress(session_id, &mut follow, window, cx) {
                        needs_notify = true;
                    }
                    if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                        pane.update(cx, |p, cx| p.set_connection_state(next.clone(), cx));
                    }
                    for desktop in self.sessions.desktop_pane_views.values() {
                        if desktop.read(cx).session_id == session_id {
                            desktop.update(cx, |p, cx| p.set_connection_state(next.clone(), cx));
                            break;
                        }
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
                    tracing::error!(%session_id, error = %msg, "session reported error");
                    let next = ConnectionState::Failed { error: msg };
                    let mut entered_failed = false;
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && !matches!(meta.connection_state, ConnectionState::Connected)
                    {
                        meta.connection_state = next.clone();
                        entered_failed = true;
                        if meta.running_command.take().is_some() {
                            title_dirty = true;
                        }
                        needs_notify = true;
                        hub_dirty = true;
                        self.bump_plugin_window_revision();
                    }
                    if entered_failed {
                        if self.clear_session_progress(session_id, &mut follow, window, cx) {
                            needs_notify = true;
                        }
                        if let Some(pane) = self.find_pane_entity_by_session(session_id) {
                            pane.update(cx, |p, cx| p.set_connection_state(next.clone(), cx));
                        }
                    }
                    for desktop in self.sessions.desktop_pane_views.values() {
                        if desktop.read(cx).session_id == session_id {
                            desktop.update(cx, |p, cx| p.set_connection_state(next.clone(), cx));
                            break;
                        }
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

        if title_dirty {
            self.sync_window_title(window);
        }
        if hub_dirty {
            self.sync_workspace_hub();
            self.bump_shared_ui_revision(cx);
        }
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        if needs_notify {
            cx.notify();
        }
    }
}
