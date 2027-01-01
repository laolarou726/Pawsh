//! Terminal & desktop pane factories, tab/split/pane lifecycle, spatial split operations,
//! reconnects, closed-tab restoration, and command-guard confirmation modal handling.

use super::command_guard::{CommandGuardAction, CommandGuardModalRequest, PendingCommandGuard};
use super::mcp_approval::{
    MAX_PENDING_MCP_APPROVAL_QUEUE, McpApprovalAction, PendingMcpApproval,
    classify_mcp_tool_hazard, format_mcp_tool_params_preview,
};

/// Parameter bundle for enqueueing an external `pawsh mcp` tool approval request.
pub(crate) struct McpApprovalEnqueueRequest {
    pub tool: crate::ipc::McpServerToolRequest,
    pub pinned_session_id: Option<SessionId>,
    pub target_session_label: String,
    pub target_cwd: Option<String>,
    pub target_env_tag: Option<String>,
    pub timeout_secs: u64,
    pub reply_tx: tokio::sync::oneshot::Sender<crate::ipc::IpcResponse>,
}
use super::state::{CoreSessionMeta, WorkspaceTab, layout_leaves};
use super::workspace_persistence::{
    capture_closed_tab_entry, push_closed_tab_history, restore_workspace_tab, unix_epoch_ms,
};
use super::{PawshWorkbench, a11y, backdrop_blur, ipc_handler};
use crate::desktop_pane::{DesktopOverlaySyncCallback, DesktopPaneView};
use crate::i18n::WorkbenchKey;
use crate::terminal_pane::{
    A11yEventCallback, FileHoverCallback, OverlaySyncCallback, TerminalPaneView,
};
use crate::workspace_hub::DetachedSessionBundle;
use gpui_kit::{AppContext, Context, Entity, Window};
use pawsh_components::TextEditState;
use pawsh_core::{
    CONTROL_SILENT_RECONNECT, ConnectionState, DesktopSize, EnvironmentVisualStyle, LayoutNode,
    PaneId, SessionId, SessionReconnectUpdate, SessionTarget, SpatialDirection, SplitDirection,
    TabId, TerminalInputEvent, TerminalSize, TransportControl,
};
use pawsh_plugin_api::{
    CommandInterceptDecision, HostEvent, ObserverInterest, TabOrganizationProvider,
};
use pawsh_ui::ModifierCancelReason;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::Notify;

impl PawshWorkbench {
    #[allow(
        clippy::too_many_arguments,
        reason = "pane factory threads pane/session IDs, target, size, visibility flags, and GPUI context"
    )]
    pub(super) fn create_and_start_pane(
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
        if self
            .services
            .plugin_host
            .desktop_provider(&target.transport_id)
            .is_some()
        {
            self.create_and_start_desktop_pane(
                pane_id, session_id, target, focused, visible, window, cx,
            );
            return;
        }
        let sink = Self::make_action_sink(cx);
        let on_size_changed = Some(Self::make_size_changed_callback(cx));

        let resolved_pane = self.resolve_pane_appearance(session_id, target);
        let theme = resolved_pane.theme;
        let terminal_settings = resolved_pane.terminal_settings;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let motion = self.chrome.motion;
        let highlighter = self.sessions.active_highlighter.clone();
        let visual_effects = resolved_pane.visual_effects;
        let env_style = resolved_pane.env_style;
        let tab_id = self
            .tab_id_for_pane(pane_id)
            .unwrap_or(self.state.active_tab);
        let session_watermark = self
            .services
            .ui_extensions
            .resolve_session_watermark(tab_id, session_id);
        let search_store = Arc::clone(&self.overlays.search_overlay_store);
        let search_available = self.is_search_plugin_active();
        let custom_sb_active = self.services.ui_extensions.has_pane_scrollbar();
        let custom_sb_inset = self.services.ui_extensions.pane_scrollbar_inset_px();
        let custom_sb_visual_width = if custom_sb_active {
            self.services.ui_extensions.pane_scrollbar_visual_width_px()
        } else {
            0.0
        };
        let has_pane_overlays = self.services.ui_extensions.has_pane_overlays();
        let is_local = target.is_local();

        let on_file_hover: Option<FileHoverCallback> =
            (!is_local).then(|| Self::make_file_hover_callback(cx));

        let on_overlay_sync: Option<OverlaySyncCallback> =
            Some(Self::make_overlay_sync_callback(cx));
        let on_a11y_event: Option<A11yEventCallback> = Some(Self::make_a11y_event_callback(cx));
        let a11y_active_hint = Arc::clone(&self.overlays.a11y_active_hint);
        let window_active = window.is_window_active();
        let drawer_animating = self.layout.last_drawer_animating;
        let initial_conn_state = self.state.sessions.get(&session_id).map_or_else(
            || {
                if is_local {
                    ConnectionState::Connected
                } else {
                    ConnectionState::Connecting
                }
            },
            |m| m.connection_state.clone(),
        );
        let initial_reconnect = self
            .state
            .sessions
            .get(&session_id)
            .and_then(|m| m.reconnect_status.clone());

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
            pane.set_initial_connection_state(initial_conn_state, initial_reconnect.as_ref(), cx);
            if !window_active {
                pane.set_window_active(false, cx);
            }
            if drawer_animating {
                pane.set_sidebar_animating(true, cx);
            }
            pane.set_command_blocks_overlay_active(has_pane_overlays);
            pane.set_host_renders_context_menu(true);
            pane.set_on_file_hover(on_file_hover);
            pane.set_on_overlay_sync(on_overlay_sync);
            pane.set_on_a11y_event(a11y_active_hint, on_a11y_event);
            pane.set_search_overlay_store(Some(search_store), cx);
            pane.set_search_available(search_available, cx);
            if custom_sb_active || custom_sb_inset > 0.0 || custom_sb_visual_width > 0.0 {
                pane.set_custom_scrollbar_metrics(
                    custom_sb_active,
                    custom_sb_inset,
                    custom_sb_visual_width,
                    cx,
                );
            }
            if highlighter.is_some() {
                pane.set_highlighter(highlighter, cx);
            }
            if env_style.is_some() {
                pane.set_env_style(env_style, cx);
            }
            if session_watermark.is_some() {
                pane.set_session_watermark(session_watermark, cx);
            }
            if !visual_effects.is_empty() {
                pane.set_visual_effects(visual_effects, cx);
            }
            pane
        });

        let history_service = Arc::clone(&self.services.history_service);
        let history_host = super::history_controller::history_host_for_target(target);
        let ghost_text_enabled = self.state.config.history.ghost_text_enabled;
        pane_entity.update(cx, |pane, cx| {
            pane.set_history_service(Some(history_service), history_host, ghost_text_enabled, cx);
        });

        self.sessions.pane_views.insert(pane_id, pane_entity);
        self.start_session_worker(pane_id, session_id, target, initial_size, window, cx);
    }

    pub(super) fn initial_desktop_viewport(window: &Window) -> DesktopSize {
        let vp = window.viewport_size();
        let scale = window.scale_factor();
        let safe_scale = if scale.is_finite() && scale > 0.5 {
            scale
        } else {
            1.0
        };
        let logical_w = f32::from(vp.width);
        let logical_h = (f32::from(vp.height) - 72.0).max(0.0);
        if !logical_w.is_finite()
            || !logical_h.is_finite()
            || logical_w < 320.0
            || logical_h < 240.0
        {
            return DesktopSize::default();
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "viewport dimensions are finite and clamped strictly within valid u32 desktop bounds"
        )]
        let raw_w = (logical_w * safe_scale).round().clamp(320.0, 8192.0) as u32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "viewport dimensions are finite and clamped strictly within valid u32 desktop bounds"
        )]
        let raw_h = (logical_h * safe_scale).round().clamp(240.0, 4320.0) as u32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "DPI scale percent is clamped into [100, 500]"
        )]
        let scale_pct = (safe_scale * 100.0).round().clamp(100.0, 500.0) as u16;
        DesktopSize::new((raw_w & !1).max(320), (raw_h & !1).max(240), scale_pct)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "desktop pane factory threads pane/session IDs, target, visibility flags, and GPUI context"
    )]
    pub(super) fn create_and_start_desktop_pane(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: &SessionTarget,
        focused: bool,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sink = Self::make_action_sink(cx);
        let theme = Arc::clone(&self.chrome.theme);
        let motion = self.chrome.motion;
        let window_active = window.is_window_active();
        let target_clone = target.clone();
        let weak_wb = cx.weak_entity();
        let on_overlay_sync: DesktopOverlaySyncCallback = Rc::new(move |cx| {
            let _ = weak_wb.update(cx, |_, cx| cx.notify());
        });

        let desktop_entity = cx.new(|cx| {
            let mut pane = DesktopPaneView::new(
                pane_id,
                session_id,
                target_clone,
                theme,
                motion,
                focused,
                visible,
                sink,
            );
            pane.set_on_overlay_sync(Some(on_overlay_sync));
            if !window_active {
                pane.set_window_active(false, cx);
            }
            pane
        });

        self.sessions
            .desktop_pane_views
            .insert(pane_id, desktop_entity);
        self.start_desktop_session(pane_id, session_id, target, window, cx);
    }

    pub(super) fn start_desktop_session(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let frame_notify = Arc::new(Notify::new());
        let initial_viewport = Self::initial_desktop_viewport(window);
        match self.sessions.manager.spawn_desktop_session(
            session_id,
            target,
            initial_viewport,
            &self.services.plugin_host,
            Arc::clone(&frame_notify),
        ) {
            Ok((session, framebuffer)) => {
                if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                    desktop.update(cx, |pane, cx| {
                        pane.set_connection_state(ConnectionState::Connecting, cx);
                        pane.bind_session(session, framebuffer, frame_notify, cx);
                    });
                }
                self.sync_workspace_hub();
                self.bump_shared_ui_revision(cx);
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
                tracing::error!(
                    %session_id,
                    transport = %target.transport_id,
                    %err,
                    "failed to start desktop session"
                );
                let failed = ConnectionState::Failed {
                    error: err.to_string(),
                };
                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                    meta.connection_state = failed.clone();
                }
                if let Some(desktop) = self.sessions.desktop_pane_views.get(&pane_id).cloned() {
                    desktop.update(cx, |pane, cx| pane.set_connection_state(failed, cx));
                }
                cx.notify();
            }
        }
    }

    pub(super) fn start_session_worker(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: &SessionTarget,
        initial_size: TerminalSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dirty_notify = Arc::new(Notify::new());
        let scrollback = self.state.config.terminal.scrollback_lines;
        match self.sessions.manager.spawn_session(
            session_id,
            target,
            initial_size,
            scrollback,
            &self.services.plugin_host,
            Arc::clone(&dirty_notify),
        ) {
            Ok(handle) => {
                self.sessions
                    .workers_map
                    .write()
                    .insert(session_id, handle.clone());
                let hook_only = self.services.plugin_host.wants_line_output()
                    && !self
                        .services
                        .plugin_host
                        .output_observers()
                        .has_interest(ObserverInterest::LINE);
                self.sessions
                    .observer_bridge
                    .set_hook_line_subscribers(hook_only);
                self.sessions
                    .observer_bridge
                    .attach_session(session_id, Some(pane_id), &handle);
                if target.is_local() && self.should_poll_foreground_process() {
                    self.services.fg_cmd_poll_notify.notify_one();
                }
                if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |pane, cx| {
                        pane.bind_worker(handle, dirty_notify, cx);
                    });
                }
                self.sync_workspace_hub();
                self.bump_shared_ui_revision(cx);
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
                tracing::error!(
                    %session_id,
                    transport = %target.transport_id,
                    %err,
                    "failed to start terminal session worker"
                );
                let failed = ConnectionState::Failed {
                    error: err.to_string(),
                };
                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                    meta.connection_state = failed.clone();
                }
                if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |pane, cx| pane.set_connection_state(failed, cx));
                }
                cx.notify();
            }
        }
    }

    /// Mounts a fresh `TerminalPaneView` bound to an already-running detached session worker
    /// transferred from another window (`P0.6`) with zero PTY/SSH interruption.
    #[allow(
        clippy::too_many_arguments,
        reason = "cross-window pane adoption threads tab/pane/session IDs, detached bundle, and GPUI context"
    )]
    pub(super) fn mount_adopted_pane(
        &mut self,
        tab_id: TabId,
        pane_id: PaneId,
        session_id: SessionId,
        bundle: DetachedSessionBundle,
        focused: bool,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sink = Self::make_action_sink(cx);
        let on_size_changed = Some(Self::make_size_changed_callback(cx));
        let resolved_pane = self.resolve_pane_appearance(session_id, &bundle.meta.target);
        let theme = resolved_pane.theme;
        let terminal_settings = resolved_pane.terminal_settings;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let motion = self.chrome.motion;
        let highlighter = self.sessions.active_highlighter.clone();
        let visual_effects = resolved_pane.visual_effects;
        let env_style = resolved_pane.env_style;
        let session_watermark = self
            .services
            .ui_extensions
            .resolve_session_watermark(tab_id, session_id);
        let search_store = Arc::clone(&self.overlays.search_overlay_store);
        let search_available = self.is_search_plugin_active();
        let custom_sb_active = self.services.ui_extensions.has_pane_scrollbar();
        let custom_sb_inset = self.services.ui_extensions.pane_scrollbar_inset_px();
        let custom_sb_visual_width = if custom_sb_active {
            self.services.ui_extensions.pane_scrollbar_visual_width_px()
        } else {
            0.0
        };
        let has_pane_overlays = self.services.ui_extensions.has_pane_overlays();
        let is_local = bundle.meta.target.is_local();
        let initial_size = bundle.meta.size;

        let on_file_hover: Option<FileHoverCallback> =
            (!is_local).then(|| Self::make_file_hover_callback(cx));
        let on_overlay_sync: Option<OverlaySyncCallback> =
            Some(Self::make_overlay_sync_callback(cx));
        let on_a11y_event: Option<A11yEventCallback> = Some(Self::make_a11y_event_callback(cx));
        let a11y_active_hint = Arc::clone(&self.overlays.a11y_active_hint);
        let window_active = window.is_window_active();
        let drawer_animating = self.layout.last_drawer_animating;
        let adopted_conn_state = bundle.meta.connection_state.clone();
        let adopted_reconnect = bundle.meta.reconnect_status.clone();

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
            pane.set_initial_connection_state(adopted_conn_state, adopted_reconnect.as_ref(), cx);
            if !window_active {
                pane.set_window_active(false, cx);
            }
            if drawer_animating {
                pane.set_sidebar_animating(true, cx);
            }
            pane.set_command_blocks_overlay_active(has_pane_overlays);
            pane.set_host_renders_context_menu(true);
            pane.set_on_file_hover(on_file_hover);
            pane.set_on_overlay_sync(on_overlay_sync);
            pane.set_on_a11y_event(a11y_active_hint, on_a11y_event);
            pane.set_search_overlay_store(Some(search_store), cx);
            pane.set_search_available(search_available, cx);
            if custom_sb_active || custom_sb_inset > 0.0 || custom_sb_visual_width > 0.0 {
                pane.set_custom_scrollbar_metrics(
                    custom_sb_active,
                    custom_sb_inset,
                    custom_sb_visual_width,
                    cx,
                );
            }
            if highlighter.is_some() {
                pane.set_highlighter(highlighter, cx);
            }
            if env_style.is_some() {
                pane.set_env_style(env_style, cx);
            }
            if session_watermark.is_some() {
                pane.set_session_watermark(session_watermark, cx);
            }
            if !visual_effects.is_empty() {
                pane.set_visual_effects(visual_effects, cx);
            }
            pane
        });

        let history_service = Arc::clone(&self.services.history_service);
        let history_host = super::history_controller::history_host_for_target(&bundle.meta.target);
        let ghost_text_enabled = self.state.config.history.ghost_text_enabled;
        pane_entity.update(cx, |pane, cx| {
            pane.set_history_service(Some(history_service), history_host, ghost_text_enabled, cx);
        });

        let dirty_notify = Arc::new(Notify::new());
        let worker_for_pane = bundle.worker.clone();
        self.sessions.manager.adopt_session(
            session_id,
            bundle.worker,
            bundle.dirty_slot,
            Arc::clone(&dirty_notify),
        );
        self.sessions
            .workers_map
            .write()
            .insert(session_id, worker_for_pane.clone());
        let hook_only = self.services.plugin_host.wants_line_output()
            && !self
                .services
                .plugin_host
                .output_observers()
                .has_interest(ObserverInterest::LINE);
        self.sessions
            .observer_bridge
            .set_hook_line_subscribers(hook_only);
        self.sessions
            .observer_bridge
            .attach_session(session_id, Some(pane_id), &worker_for_pane);
        if is_local && self.should_poll_foreground_process() {
            self.services.fg_cmd_poll_notify.notify_one();
        }
        pane_entity.update(cx, |pane, cx| {
            pane.bind_worker(worker_for_pane, Arc::clone(&dirty_notify), cx);
            pane.refresh_snapshot_from_worker(cx);
        });
        dirty_notify.notify_one();
        self.sessions.pane_views.insert(pane_id, pane_entity);
    }

    /// Resolves a local terminal profile by ID, display name, or case-insensitive substring match.
    pub fn resolve_local_profile_target(&mut self, query: &str) -> Option<SessionTarget> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        let find_in = |catalog: &pawsh_term::LocalProfileCatalog| -> Option<SessionTarget> {
            catalog
                .profiles
                .iter()
                .find(|p| {
                    p.id.eq_ignore_ascii_case(trimmed) || p.name.eq_ignore_ascii_case(trimmed)
                })
                .or_else(|| {
                    let lower = trimmed.to_ascii_lowercase();
                    catalog
                        .profiles
                        .iter()
                        .find(|p| p.name.to_ascii_lowercase().contains(&lower))
                })
                .map(pawsh_term::LocalTerminalProfile::to_session_target)
        };
        if let Some(found) = find_in(&self.state.local_profiles) {
            return Some(found);
        }
        let full = pawsh_term::discover_local_profiles();
        let found = find_in(&full);
        self.state.local_profiles = full;
        found
    }

    pub fn open_new_tab(
        &mut self,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.open_new_tab_returning_ids(target, window, cx);
    }

    pub fn open_new_tab_returning_ids(
        &mut self,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (TabId, PaneId, SessionId) {
        let session_id = SessionId::new();
        let pane_id = PaneId::new();
        let initial_size = self.state.active_session_meta().map_or_default(|m| m.size);

        let meta = CoreSessionMeta::new(session_id, target.clone(), initial_size);
        let tab = WorkspaceTab::single_pane(meta.title.clone(), pane_id, session_id);
        let tab_id = tab.id;
        tracing::info!(
            %tab_id,
            %pane_id,
            %session_id,
            transport = %target.transport_id,
            label = %target.label,
            "opening new tab"
        );

        self.state.sessions.insert(session_id, meta);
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
            &HostEvent::TabOpened { tab_id, session_id },
            &mut follow,
            window,
            cx,
        );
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
        self.schedule_workspace_state_save(window, cx);
        cx.notify();
        (tab_id, pane_id, session_id)
    }

    pub fn split_pane_with_target(
        &mut self,
        target_pane: PaneId,
        direction: SplitDirection,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = match direction {
            SplitDirection::Horizontal => crate::ipc::SplitPaneDirection::Right,
            SplitDirection::Vertical => crate::ipc::SplitPaneDirection::Down,
        };
        let _ = self.split_pane_directional_returning_ids(target_pane, dir, target, window, cx);
    }

    pub fn split_pane_directional_returning_ids(
        &mut self,
        target_pane: PaneId,
        direction: crate::ipc::SplitPaneDirection,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(TabId, PaneId, SessionId)> {
        let session_id = SessionId::new();
        let new_pane = PaneId::new();
        let initial_size = TerminalSize::default();
        let meta = CoreSessionMeta::new(session_id, target.clone(), initial_size);

        let mut matched_tab_id = None;
        let mut target_tab_is_active = false;
        for tab in &mut self.state.tabs {
            if !tab.is_plugin_view()
                && ipc_handler::split_layout_pane_directional(
                    &mut tab.layout,
                    target_pane,
                    direction,
                    new_pane,
                    session_id,
                )
            {
                tab.focused_pane = new_pane;
                target_tab_is_active = tab.id == self.state.active_tab;
                matched_tab_id = Some(tab.id);
                break;
            }
        }
        let tab_id = matched_tab_id?;
        tracing::info!(
            %tab_id,
            %target_pane,
            %new_pane,
            %session_id,
            ?direction,
            transport = %target.transport_id,
            "splitting pane"
        );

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
        self.schedule_workspace_state_save(window, cx);
        cx.notify();
        Some((tab_id, new_pane, session_id))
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
        let tab_id = self.state.tabs[tab_idx].id;

        self.sessions.pane_views.remove(&pane_id);
        if let Some(desktop) = self.sessions.desktop_pane_views.remove(&pane_id) {
            desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
        }
        a11y::remove_pane_a11y_node(&mut self.overlays.a11y, pane_id);
        if self.state.zoomed_pane == Some(pane_id) {
            self.state.zoomed_pane = None;
        }
        if let Some(sid) = removed_session {
            tracing::info!(%pane_id, session_id = %sid, "closing pane");
            self.sessions.observer_bridge.cleanup_session(sid);
            self.sessions.workers_map.write().remove(&sid);
            self.overlays.search_overlay_store.remove(sid);
            self.cancel_session_transfer_if_active(sid, cx);
            self.sessions.manager.close_session(sid);
            self.state.sessions.remove(&sid);
            let _ = self.state.recompute_tab_progress(tab_id);
            self.sync_workspace_hub();
            self.bump_shared_ui_revision(cx);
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
        self.sync_taskbar_progress(window);
        cx.notify();
    }

    pub fn close_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.state.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };

        // Snapshot closed terminal tab into closed-tab history BEFORE removing sessions (`P0.6`).
        let tab_org = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|p| p.snapshot());
        let max_hist = self.state.config.workspace.clamped().max_closed_tab_history;
        if let Some(entry) = capture_closed_tab_entry(
            &self.state.tabs[idx],
            idx,
            &self.state.sessions,
            tab_org.as_ref(),
        ) {
            push_closed_tab_history(&mut self.state.closed_tabs, entry, max_hist);
        }

        let removed = self.state.tabs.remove(idx);
        tracing::info!(%tab_id, title = %removed.title, "closing tab");
        self.state.tab_progress.remove(&tab_id);
        let mut closed_sessions = Vec::new();
        for (pid, sid) in removed.terminal_leaves() {
            self.sessions.observer_bridge.cleanup_session(sid);
            self.sessions.pane_views.remove(&pid);
            if let Some(desktop) = self.sessions.desktop_pane_views.remove(&pid) {
                desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
            }
            a11y::remove_pane_a11y_node(&mut self.overlays.a11y, pid);
            self.sessions.workers_map.write().remove(&sid);
            self.overlays.search_overlay_store.remove(sid);
            self.sessions.command_line_tracker.remove_session(sid);
            self.cancel_session_transfer_if_active(sid, cx);
            self.sessions.manager.close_session(sid);
            self.state.sessions.remove(&sid);
            if self.state.zoomed_pane == Some(pid) {
                self.state.zoomed_pane = None;
            }
            closed_sessions.push(sid);
        }
        self.sync_workspace_hub();
        self.bump_shared_ui_revision(cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(&HostEvent::TabClosed { tab_id }, &mut follow, window, cx);
        for sid in closed_sessions {
            self.broadcast_host_event(
                &HostEvent::SessionClosed { session_id: sid },
                &mut follow,
                window,
                cx,
            );
        }

        if self.state.tabs.is_empty() {
            if self.services.workspace_hub.window_count() > 1 {
                self.chrome.force_closing = true;
                self.chrome.system_tray.remove_tray_icon();
                self.chrome.window_alive.store(false, Ordering::Release);
                self.services
                    .workspace_hub
                    .unregister_window(self.state.window_id);
                self.services
                    .workspace_hub
                    .remove_window_snapshot(self.state.window_id);
                self.flush_workspace_state_sync_excluding(self.state.window_id, window);
                self.bump_shared_ui_revision(cx);
                backdrop_blur::remove_window_backdrop_blur(window, cx);
                window.remove_window();
                return;
            }
            let target = self.state.default_local_target();
            self.open_new_tab(&target, window, cx);
        } else if self.state.active_tab == tab_id {
            let next_idx = idx.min(self.state.tabs.len() - 1);
            let next_id = self.state.tabs[next_idx].id;
            if self.state.last_active_tab == Some(tab_id)
                || self.state.last_active_tab == Some(next_id)
            {
                self.state.last_active_tab = None;
            }
            self.state.active_tab = next_id;
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(next_id),
                &mut follow,
                window,
                cx,
            );
        } else if self.state.last_active_tab == Some(tab_id) {
            self.state.last_active_tab = None;
        }

        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.schedule_workspace_state_save(window, cx);
        cx.notify();
    }

    pub fn select_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_tab == tab_id || !self.state.tabs.iter().any(|t| t.id == tab_id) {
            return;
        }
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
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);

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
        // Always ensure root workbench focus handle owns GPUI window focus when clicking a
        // terminal pane so keyboard shortcuts (Copy/Paste/Search) never drop to GPUI's synthetic root.
        self.layout.focus_handle.focus(window, cx);

        let mut changed = false;
        if self.state.settings_search_ui.clear_input_focus() {
            changed = true;
        }
        if self.state.terminal_ui.clear_input_focus() {
            changed = true;
        }
        if self.state.plugins_ui.clear_input_focus() {
            changed = true;
        }
        if self.state.keybindings_ui.search_focused {
            self.state.keybindings_ui.search_focused = false;
            self.state.keybindings_ui.search_input.collapse_selection();
            changed = true;
        }
        if self.state.workspace_ui.clear_input_focus() {
            changed = true;
        }
        if let Some(drawer) = self.overlays.external_drawer.as_mut()
            && drawer.focused_field.is_some()
        {
            drawer.clear_input_focus();
            changed = true;
        }
        let mut switch_to_tab = None;
        for tab in &mut self.state.tabs {
            if !tab.is_plugin_view() && tab.layout.session_for_pane(pane_id).is_some() {
                if self.state.active_tab != tab.id {
                    switch_to_tab = Some(tab.id);
                    changed = true;
                }
                if tab.focused_pane != pane_id {
                    tab.focused_pane = pane_id;
                    changed = true;
                }
                break;
            }
        }
        if let Some(tab_id) = switch_to_tab {
            self.state.set_active_tab(tab_id);
        }
        if changed {
            self.sync_all_pane_focus_and_visibility(cx);
            self.sync_window_title(window);
            self.sync_taskbar_progress(window);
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
        let Some((target, size, can_accelerate_in_place)) =
            self.state.sessions.get(&session_id).map(|m| {
                (
                    m.target.clone(),
                    m.size,
                    should_accelerate_reconnect_in_place(
                        &m.connection_state,
                        m.reconnect_status.as_ref(),
                    ),
                )
            })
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

        // Fast-path: only when the transport is running a managed in-place auto-reconnect loop
        // (e.g. SSH backoff/dial with `can_cancel: true`), accelerate the retry in-place so
        // buffered keystrokes & auth cache survive. Non-managed roaming transports like Mosh
        // (`can_cancel: false`) fall through to `replace_transport` to spawn a fresh client.
        if can_accelerate_in_place
            && !self.sessions.desktop_pane_views.contains_key(&pane_id)
            && !self.sessions.manager.is_desktop_session(session_id)
            && self
                .sessions
                .manager
                .send_control(
                    session_id,
                    TransportControl::new(CONTROL_SILENT_RECONNECT, ()),
                )
                .is_ok()
        {
            tracing::info!(
                %session_id,
                %pane_id,
                transport = %target.transport_id,
                "accelerating active auto-reconnect immediately"
            );
            if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                pane.update(cx, TerminalPaneView::mark_reconnect_attempting_now);
            }
            cx.notify();
            return;
        }

        tracing::info!(
            %session_id,
            %pane_id,
            transport = %target.transport_id,
            "reconnecting session"
        );

        let mut clear_follow = VecDeque::new();
        self.clear_session_progress(session_id, &mut clear_follow, window, cx);
        if !clear_follow.is_empty() {
            self.dispatch_host_actions(clear_follow.into(), window, cx);
        }

        let next_state = if target.is_local() {
            ConnectionState::Connected
        } else {
            ConnectionState::Connecting
        };
        if let Some(meta) = self.state.sessions.get_mut(&session_id) {
            meta.connection_state = next_state.clone();
            meta.reconnect_status = None;
        }
        if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
            pane.update(cx, |p, cx| {
                p.on_manual_reconnect_started(next_state.clone(), cx);
            });
        }
        let mut state_follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::SessionStateChanged {
                session_id,
                state: next_state,
            },
            &mut state_follow,
            window,
            cx,
        );
        if !state_follow.is_empty() {
            self.dispatch_host_actions(state_follow.into(), window, cx);
        }

        if self.sessions.desktop_pane_views.contains_key(&pane_id)
            || self.sessions.manager.is_desktop_session(session_id)
        {
            self.cancel_session_transfer_if_active(session_id, cx);
            self.sessions.manager.close_session(session_id);
            self.start_desktop_session(pane_id, session_id, &target, window, cx);
        } else if self
            .sessions
            .manager
            .replace_transport(session_id, &target, &self.services.plugin_host)
            .is_err()
        {
            self.sessions.observer_bridge.detach_session(session_id);
            self.cancel_session_transfer_if_active(session_id, cx);
            self.sessions.manager.close_session(session_id);
            self.start_session_worker(pane_id, session_id, &target, size, window, cx);
        }
        self.sync_workspace_hub();
        self.bump_shared_ui_revision(cx);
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
                if let Some(pane) = self.sessions.pane_views.get(&pid) {
                    pane.update(cx, |pane, cx| {
                        pane.set_focus_and_visibility(is_focused, is_visible, cx);
                    });
                } else if let Some(desktop) = self.sessions.desktop_pane_views.get(&pid) {
                    desktop.update(cx, |pane, cx| {
                        pane.set_focus_and_visibility(is_focused, is_visible, cx);
                    });
                }
            }
        }
        self.sync_root_a11y_focus_scope();
        if self.refresh_a11y_active_hint() {
            self.sync_active_terminal_a11y(cx);
        }
    }

    pub fn sync_pane_scroll_suppression(&mut self, cx: &mut Context<Self>) {
        let suppress = self.state.active_overlay.is_some()
            || self.state.active_popover.is_some()
            || self.state.settings_open
            || self.overlays.profile_editor.is_some()
            || self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
            || self.overlays.history_overlay.is_some()
            || self.overlays.clear_history_confirm_open
            || self.overlays.settings_bundle_ui.has_blocking_modal();
        for pane in self.sessions.pane_views.values() {
            pane.update(cx, |pane, _cx| {
                pane.set_suppress_scroll(suppress);
            });
        }
        for pane in self.sessions.desktop_pane_views.values() {
            pane.update(cx, |pane, _cx| {
                pane.set_suppress_input(suppress);
            });
        }
    }

    // --- P0.5 Production Dangerous-Command Guard Modal ---

    #[allow(
        clippy::too_many_arguments,
        reason = "command guard modal opener threads session context, intercept decision, and deferred input"
    )]
    pub(super) fn open_command_guard_modal(
        &mut self,
        session_id: SessionId,
        pane_id: PaneId,
        command: String,
        env_style: Option<&EnvironmentVisualStyle>,
        fallback_env_tag: Option<String>,
        decision: CommandInterceptDecision,
        pending_enter_event: TerminalInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_command_guard_modal_req(
            CommandGuardModalRequest {
                session_id,
                pane_id,
                command,
                env_style,
                fallback_env_tag,
                decision,
                pending_enter_event,
                command_already_on_prompt: true,
            },
            window,
            cx,
        );
    }

    pub(super) fn open_command_guard_modal_req(
        &mut self,
        req: CommandGuardModalRequest<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CommandGuardModalRequest {
            session_id,
            pane_id,
            command,
            env_style,
            fallback_env_tag,
            decision,
            pending_enter_event,
            command_already_on_prompt,
        } = req;
        let (rule_id, reason, matched_pattern, severity, blocked, require_typed_confirmation) =
            match decision {
                CommandInterceptDecision::Allow => return,
                CommandInterceptDecision::Confirm {
                    rule_id,
                    reason,
                    matched_pattern,
                    severity,
                    require_typed_confirmation,
                } => (
                    rule_id,
                    reason,
                    matched_pattern,
                    severity,
                    false,
                    require_typed_confirmation,
                ),
                CommandInterceptDecision::Block {
                    rule_id,
                    reason,
                    severity,
                } => (rule_id, reason, None, severity, true, None),
            };

        let env_label = env_style
            .map(|s| s.label.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| fallback_env_tag.map(|t| t.to_ascii_uppercase()))
            .unwrap_or_else(|| "PROTECTED".to_string());
        let env_color = env_style.and_then(|s| s.border_color.or(s.titlebar_tint));

        let danger_summary = a11y::format_danger_guard_summary(&env_label, &command, &reason);
        let wants_typed = require_typed_confirmation
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let pending = PendingCommandGuard {
            session_id,
            pane_id,
            command,
            env_label,
            env_color,
            rule_id,
            matched_pattern,
            reason,
            severity,
            blocked,
            require_typed_confirmation,
            typed_input: TextEditState::default(),
            pending_enter_event,
            command_already_on_prompt,
        };
        let can_execute = pending.can_execute();
        self.overlays.command_guard_pending = Some(pending);

        let i18n = self.i18n_snapshot();
        let modal_title = if blocked {
            i18n.msg(WorkbenchKey::CmdGuardTitleBlocked)
        } else {
            i18n.msg(WorkbenchKey::CmdGuardTitle)
        };
        a11y::push_command_guard_modal_scope(
            &mut self.overlays.a11y,
            &modal_title,
            wants_typed,
            blocked,
            can_execute,
            i18n.locale(),
        );
        if self.refresh_a11y_active_hint() {
            let _ = self
                .overlays
                .a11y
                .terminal_mut()
                .announce_danger_confirmation(&danger_summary, unix_epoch_ms());
            let _ = self.overlays.a11y.flush_announcements();
        }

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
            .command_guard_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.command_guard_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    pub(super) fn handle_command_guard_action(
        &mut self,
        action: CommandGuardAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CommandGuardAction::SetTypedSelection { anchor, cursor } => {
                if let Some(pending) = self.overlays.command_guard_pending.as_mut() {
                    pending.typed_input.set_selection(anchor, cursor);
                    cx.notify();
                }
            }
            CommandGuardAction::Cancel => {
                self.overlays.command_guard_pending = None;
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.overlays.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            CommandGuardAction::CancelAndClearLine => {
                if let Some(pending) = self.overlays.command_guard_pending.take() {
                    self.sessions.command_line_tracker.clear(pending.session_id);
                    if pending.command_already_on_prompt {
                        // Send Ctrl+U (0x15) to clear the unexecuted shell command line safely.
                        self.sessions
                            .manager
                            .write_bytes(pending.session_id, vec![0x15]);
                    }
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.overlays.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            CommandGuardAction::Execute => {
                let can_exec = self
                    .overlays
                    .command_guard_pending
                    .as_ref()
                    .is_some_and(PendingCommandGuard::can_execute);
                if !can_exec {
                    return;
                }
                if let Some(pending) = self.overlays.command_guard_pending.take() {
                    self.sessions.command_line_tracker.clear(pending.session_id);
                    if pending.command_already_on_prompt {
                        if let Some(pane) = self.sessions.pane_views.get(&pending.pane_id).cloned()
                        {
                            if self.should_capture_non_osc133_prompt_history(pending.session_id) {
                                let _ = pane
                                    .read(cx)
                                    .arm_prompt_command_capture(pending.command.starts_with(' '));
                            }
                            pane.update(cx, |pane, cx| {
                                pane.send_input(&pending.pending_enter_event, cx);
                            });
                        } else {
                            self.sessions
                                .manager
                                .write_bytes(pending.session_id, vec![b'\r']);
                        }
                    } else {
                        let pane_cwd_hint = self
                            .sessions
                            .pane_views
                            .get(&pending.pane_id)
                            .and_then(|p| p.read(cx).active_prompt_snapshot())
                            .and_then(|s| s.cwd_hint.map(|c| c.to_string()));
                        if let Some(meta) = self.state.sessions.get_mut(&pending.session_id) {
                            meta.last_submitted_raw_command = Some(pending.command.clone());
                        }
                        let bytes = match pending.pending_enter_event {
                            TerminalInputEvent::RawBytes(bytes) => bytes,
                            _ => crate::workbench::actions::encode_rerun_command_bytes(
                                &pending.command,
                            ),
                        };
                        self.write_rerun_bytes_to_session(
                            pending.session_id,
                            Some(pending.pane_id),
                            bytes,
                            cx,
                        );
                        let _ = self.record_programmatic_non_osc133_command(
                            pending.session_id,
                            &pending.command,
                            pane_cwd_hint,
                        );
                    }
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.overlays.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
        }
    }

    // --- P3.4 Opt-in Pawsh MCP Server Approval Modal (All External Tool Calls Gated) ---

    /// Queues an incoming external `pawsh mcp` tool request for explicit in-app user approval.
    ///
    /// Never auto-approves; enforces a bounded queue and a countdown timer that defaults to Deny.
    pub(crate) fn enqueue_mcp_approval_request(
        &mut self,
        req: McpApprovalEnqueueRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let McpApprovalEnqueueRequest {
            tool,
            pinned_session_id,
            target_session_label,
            target_cwd,
            target_env_tag,
            timeout_secs,
            reply_tx,
        } = req;
        if self.overlays.mcp_approval_pending.is_some()
            && self.overlays.mcp_approval_queue.len() >= MAX_PENDING_MCP_APPROVAL_QUEUE
        {
            let _ = reply_tx.send(crate::ipc::IpcResponse::err(
                crate::ipc::IpcError::unavailable(
                    "too many pending Pawsh MCP approval prompts; please respond to existing prompts first",
                ),
            ));
            return;
        }

        let (hazard, requires_explicit_checkbox) =
            classify_mcp_tool_hazard(&tool, target_env_tag.as_deref());
        let i18n = self.i18n_snapshot();
        let params_preview = format_mcp_tool_params_preview(&tool, &i18n);
        let clamped_timeout = timeout_secs.clamp(
            crate::mcp_server::MIN_MCP_APPROVAL_TIMEOUT_SECS,
            crate::mcp_server::MAX_MCP_APPROVAL_TIMEOUT_SECS,
        );
        self.overlays.mcp_approval_seq = self.overlays.mcp_approval_seq.wrapping_add(1);
        let pending = PendingMcpApproval {
            request_id: self.overlays.mcp_approval_seq,
            tool,
            pinned_session_id,
            target_session_label,
            target_cwd,
            target_env_tag,
            params_preview,
            hazard,
            requires_explicit_checkbox,
            confirmed_checkbox: false,
            remaining_secs: clamped_timeout,
            total_timeout_secs: clamped_timeout,
            reply_tx: Some(reply_tx),
        };

        if self.overlays.mcp_approval_pending.is_some() {
            self.overlays.mcp_approval_queue.push_back(pending);
            cx.notify();
            return;
        }

        self.present_mcp_approval(pending, window, cx);
    }

    fn present_mcp_approval(
        &mut self,
        pending: PendingMcpApproval,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let req_seq = pending.request_id;
        let requires_checkbox = pending.requires_explicit_checkbox;
        let can_approve = pending.can_approve();
        let i18n = self.i18n_snapshot();
        let labels = a11y::McpApprovalA11yLabels {
            title: &i18n.msg(WorkbenchKey::McpApprovalTitle),
            confirm_checkbox_label: &i18n.msg(WorkbenchKey::McpApprovalConfirmCheckbox),
            deny_label: &i18n.msg(WorkbenchKey::McpApprovalDeny),
            approve_label: &i18n.msg(WorkbenchKey::McpApprovalApprove),
        };
        let tool_name = pending.tool_name().to_string();
        self.overlays.mcp_approval_pending = Some(pending);

        a11y::push_mcp_approval_modal_scope(
            &mut self.overlays.a11y,
            &labels,
            requires_checkbox,
            can_approve,
        );
        if self.refresh_a11y_active_hint() {
            let msg = format!("{}: {tool_name}", i18n.msg(WorkbenchKey::McpApprovalTitle));
            let _ = self
                .overlays
                .a11y
                .terminal_mut()
                .announce_danger_confirmation(&msg, unix_epoch_ms());
            let _ = self.overlays.a11y.flush_announcements();
        }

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
            .mcp_approval_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.mcp_approval_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        self.start_mcp_approval_countdown_timer(req_seq, cx);
        cx.notify();
    }

    fn start_mcp_approval_countdown_timer(&mut self, req_seq: u64, cx: &mut Context<Self>) {
        self.overlays.mcp_approval_timer_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep_going = this
                    .update(cx, |wb, cx| {
                        let Some(pending) = wb.overlays.mcp_approval_pending.as_mut() else {
                            return false;
                        };
                        if pending.request_id != req_seq {
                            return false;
                        }
                        if pending.remaining_secs <= 1 {
                            pending.remaining_secs = 0;
                            wb.expire_active_mcp_approval(req_seq, cx);
                            return false;
                        }
                        pending.remaining_secs -= 1;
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

    /// Expires the currently displayed MCP approval modal, resolving it with `TimedOut` (Deny).
    pub(crate) fn expire_active_mcp_approval(&mut self, req_seq: u64, cx: &mut Context<Self>) {
        if self
            .overlays
            .mcp_approval_pending
            .as_ref()
            .is_none_or(|p| p.request_id != req_seq)
        {
            return;
        }
        self.overlays.mcp_approval_timer_task = None;
        if let Some(mut pending) = self.overlays.mcp_approval_pending.take() {
            pending.resolve_with(crate::ipc::IpcResponse::err(
                crate::ipc::IpcError::timed_out(
                    "Pawsh MCP approval prompt timed out (defaulting to Deny)",
                ),
            ));
        }
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_MCP_APPROVAL,
            a11y::A11Y_NODE_MCP_APPROVAL_DIALOG,
        );
        self.advance_mcp_approval_queue_without_window(cx);
    }

    fn advance_mcp_approval_queue_without_window(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.overlays.mcp_approval_queue.pop_front() {
            let req_seq = next.request_id;
            let requires_checkbox = next.requires_explicit_checkbox;
            let can_approve = next.can_approve();
            let i18n = self.i18n_snapshot();
            let labels = a11y::McpApprovalA11yLabels {
                title: &i18n.msg(WorkbenchKey::McpApprovalTitle),
                confirm_checkbox_label: &i18n.msg(WorkbenchKey::McpApprovalConfirmCheckbox),
                deny_label: &i18n.msg(WorkbenchKey::McpApprovalDeny),
                approve_label: &i18n.msg(WorkbenchKey::McpApprovalApprove),
            };
            self.overlays.mcp_approval_pending = Some(next);
            a11y::push_mcp_approval_modal_scope(
                &mut self.overlays.a11y,
                &labels,
                requires_checkbox,
                can_approve,
            );
            let now = cx.background_executor().now();
            self.overlays
                .mcp_approval_motion
                .sync_overlay_policy(&self.chrome.motion);
            self.overlays.mcp_approval_motion.set_open_at(true, now);
            self.start_mcp_approval_countdown_timer(req_seq, cx);
        } else {
            let now = cx.background_executor().now();
            self.overlays.mcp_approval_motion.set_open_at(false, now);
        }
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    pub(crate) fn handle_mcp_approval_action(
        &mut self,
        action: McpApprovalAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            McpApprovalAction::ToggleConfirmCheckbox => {
                if let Some(pending) = self.overlays.mcp_approval_pending.as_mut() {
                    pending.confirmed_checkbox = !pending.confirmed_checkbox;
                    self.sync_mcp_approval_a11y_scope_entries();
                    cx.notify();
                }
            }
            McpApprovalAction::Deny => {
                self.overlays.mcp_approval_timer_task = None;
                if let Some(mut pending) = self.overlays.mcp_approval_pending.take() {
                    pending.resolve_with(crate::ipc::IpcResponse::err(
                        crate::ipc::IpcError::denied("user denied Pawsh MCP tool request"),
                    ));
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_MCP_APPROVAL,
                    a11y::A11Y_NODE_MCP_APPROVAL_DIALOG,
                );
                if let Some(next) = self.overlays.mcp_approval_queue.pop_front() {
                    self.present_mcp_approval(next, window, cx);
                } else {
                    let now = cx.background_executor().now();
                    self.overlays.mcp_approval_motion.set_open_at(false, now);
                    self.sync_pane_scroll_suppression(cx);
                    cx.notify();
                }
            }
            McpApprovalAction::Approve => {
                let can_approve = self
                    .overlays
                    .mcp_approval_pending
                    .as_ref()
                    .is_some_and(PendingMcpApproval::can_approve);
                if !can_approve {
                    return;
                }
                self.overlays.mcp_approval_timer_task = None;
                let approved = self.overlays.mcp_approval_pending.take();
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_MCP_APPROVAL,
                    a11y::A11Y_NODE_MCP_APPROVAL_DIALOG,
                );
                if let Some(next) = self.overlays.mcp_approval_queue.pop_front() {
                    self.present_mcp_approval(next, window, cx);
                } else {
                    let now = cx.background_executor().now();
                    self.overlays.mcp_approval_motion.set_open_at(false, now);
                    self.sync_pane_scroll_suppression(cx);
                    cx.notify();
                }
                if let Some(mut pending) = approved {
                    let tool = pending.tool.clone();
                    let pinned_session_id = pending.pinned_session_id;
                    if let Some(reply_tx) = pending.reply_tx.take() {
                        // Execute outside the current entity & window borrow so `all_workbench_windows(cx)`
                        // sees every open window safely with zero double-lease panics.
                        cx.spawn(async move |_this, cx| {
                            cx.update(|cx| {
                                let resp = ipc_handler::execute_approved_mcp_tool_in_app(
                                    &tool,
                                    pinned_session_id,
                                    cx,
                                );
                                let _ = reply_tx.send(resp);
                            });
                        })
                        .detach();
                    }
                }
            }
        }
    }

    // --- P0.6 Closed Tab Reopen, Workspace Save & Cross-Window Live Tab Transfers ---

    /// Reopens the most recently closed tab from `self.state.closed_tabs` (`P0.6`).
    pub(super) fn reopen_last_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.state.closed_tabs.pop() else {
            return;
        };
        let default_local = self.state.default_local_target();
        let initial_size = self.state.active_session_meta().map_or_default(|m| m.size);
        let (tab, panes) = restore_workspace_tab(&entry.tab, &default_local, initial_size, true);
        let tab_id = tab.id;
        let focused_pane = tab.focused_pane;
        let insert_idx = entry.original_index.min(self.state.tabs.len());

        for spec in &panes {
            self.state
                .sessions
                .insert(spec.session_id, spec.initial_meta.clone());
        }
        self.state.tabs.insert(insert_idx, tab);
        self.state.set_active_tab(tab_id);
        self.state.zoomed_pane = None;

        let mut first_sid = None;
        for spec in panes {
            if first_sid.is_none() {
                first_sid = Some(spec.session_id);
            }
            self.create_and_start_pane(
                spec.pane_id,
                spec.session_id,
                &spec.target,
                initial_size,
                spec.pane_id == focused_pane,
                true,
                window,
                cx,
            );
        }
        self.sync_all_pane_focus_and_visibility(cx);

        let mut follow = VecDeque::new();
        if let Some(sid) = first_sid {
            self.broadcast_host_event(
                &HostEvent::TabOpened {
                    tab_id,
                    session_id: sid,
                },
                &mut follow,
                window,
                cx,
            );
        }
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
        self.schedule_workspace_state_save(window, cx);
        cx.notify();
    }

    // --- P1.7 Wave 1 Spatial Split-Pane Operations ---

    pub(super) fn focus_pane_direction(
        &mut self,
        dir: SpatialDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.state.active_tab_ref().and_then(|tab| {
            if tab.is_plugin_view() {
                None
            } else {
                tab.layout.neighbor_in_direction(tab.focused_pane, dir)
            }
        });
        if let Some(target_pane) = next {
            self.focus_pane_by_id(target_pane, window, cx);
        }
    }

    pub(super) fn resize_pane_direction(
        &mut self,
        dir: SpatialDirection,
        delta: f32,
        cx: &mut Context<Self>,
    ) {
        let changed = self.state.active_tab_mut().is_some_and(|tab| {
            !tab.is_plugin_view() && tab.layout.resize_pane(tab.focused_pane, dir, delta)
        });
        if changed {
            cx.notify();
        }
    }

    pub(super) fn equalize_active_panes(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.state.active_tab_mut()
            && !tab.is_plugin_view()
            && tab.layout.pane_count() > 1
        {
            tab.layout.equalize();
            cx.notify();
        }
    }

    pub(super) fn rotate_active_panes(&mut self, clockwise: bool, cx: &mut Context<Self>) {
        let changed = self.state.active_tab_mut().is_some_and(|tab| {
            if tab.is_plugin_view() || tab.layout.pane_count() <= 1 {
                return false;
            }
            if clockwise {
                tab.layout.rotate_clockwise()
            } else {
                tab.layout.rotate_counter_clockwise()
            }
        });
        if changed {
            cx.notify();
        }
    }

    pub(super) fn swap_focused_pane_next(&mut self, cx: &mut Context<Self>) {
        let changed = self.state.active_tab_mut().is_some_and(|tab| {
            if tab.is_plugin_view() || tab.layout.pane_count() <= 1 {
                return false;
            }
            if let Some(next) = tab.layout.next_pane(tab.focused_pane) {
                tab.layout.swap_panes(tab.focused_pane, next)
            } else {
                false
            }
        });
        if changed {
            cx.notify();
        }
    }

    pub(super) fn swap_focused_pane_direction(
        &mut self,
        dir: SpatialDirection,
        cx: &mut Context<Self>,
    ) {
        let changed = self.state.active_tab_mut().is_some_and(|tab| {
            if tab.is_plugin_view() || tab.layout.pane_count() <= 1 {
                return false;
            }
            if let Some(neighbor) = tab.layout.neighbor_in_direction(tab.focused_pane, dir) {
                tab.layout.swap_panes(tab.focused_pane, neighbor)
            } else {
                false
            }
        });
        if changed {
            cx.notify();
        }
    }

    /// Breaks the focused split pane out into a new top-level tab WITHOUT terminating its session (`P1.7`).
    pub(super) fn break_focused_pane_to_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.state.active_tab;
        let Some(focused) = self
            .state
            .tabs
            .iter()
            .find(|t| t.id == active_id && !t.is_plugin_view() && t.layout.pane_count() > 1)
            .map(|t| t.focused_pane)
        else {
            return;
        };
        self.break_pane_to_tab(focused, Some(active_id), true, window, cx);
    }

    /// Breaks `pane_id` out of a multi-pane tab into a standalone tab positioned relative to
    /// `target_tab_id` (or at the end of the tab strip when `target_tab_id` is `None` and
    /// `place_after` is `true`), preserving live PTY/SSH sessions and per-session metadata.
    pub(super) fn break_pane_to_tab(
        &mut self,
        pane_id: PaneId,
        target_tab_id: Option<TabId>,
        place_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let tab_idx = self.state.tabs.iter().position(|t| {
            !t.is_plugin_view() && t.layout.pane_count() > 1 && t.layout.contains_pane(pane_id)
        })?;
        let source_tab_id = self.state.tabs[tab_idx].id;

        let placeholder = LayoutNode::leaf(pane_id, SessionId::new());
        let old_layout = std::mem::replace(&mut self.state.tabs[tab_idx].layout, placeholder);
        let (extracted, remaining) = match old_layout.extract_pane(pane_id) {
            Ok((extracted, Some(remaining))) => (extracted, remaining),
            Ok((extracted, None)) => {
                self.state.tabs[tab_idx].layout =
                    LayoutNode::leaf(extracted.pane_id, extracted.session_id);
                return None;
            }
            Err(restored) => {
                self.state.tabs[tab_idx].layout = restored;
                return None;
            }
        };
        self.state.tabs[tab_idx].layout = remaining;
        if self.state.tabs[tab_idx].focused_pane == pane_id
            && let Some((next_focus, _)) = layout_leaves(&self.state.tabs[tab_idx].layout)
                .first()
                .copied()
        {
            self.state.tabs[tab_idx].focused_pane = next_focus;
        }

        let title = self
            .state
            .sessions
            .get(&extracted.session_id)
            .map_or_else(|| "Shell".to_string(), |m| m.title.clone());
        let new_tab = WorkspaceTab::single_pane(title, extracted.pane_id, extracted.session_id);
        let new_tab_id = new_tab.id;

        let insert_idx = target_tab_id
            .and_then(|tid| self.state.tabs.iter().position(|t| t.id == tid))
            .map_or_else(
                || {
                    if place_after {
                        self.state.tabs.len()
                    } else {
                        (tab_idx + 1).min(self.state.tabs.len())
                    }
                },
                |idx| {
                    if place_after {
                        (idx + 1).min(self.state.tabs.len())
                    } else {
                        idx
                    }
                },
            );
        self.state.tabs.insert(insert_idx, new_tab);
        self.state.set_active_tab(new_tab_id);
        self.state.zoomed_pane = None;

        if let Some(provider) = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
        {
            provider.migrate_sessions_to_tab(source_tab_id, new_tab_id, &[extracted.session_id]);
        }

        self.state.recompute_all_tab_progress();
        self.sync_all_session_watermarks(cx);
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_workspace_hub();
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.layout.focus_handle.focus(window, cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::TabOpened {
                tab_id: new_tab_id,
                session_id: extracted.session_id,
            },
            &mut follow,
            window,
            cx,
        );
        self.broadcast_host_event(
            &HostEvent::ActiveTabChanged(new_tab_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.schedule_workspace_state_save(window, cx);
        self.bump_shared_ui_revision(cx);
        cx.notify();
        Some(new_tab_id)
    }

    /// Docks an existing terminal/desktop tab (`source_tab_id`, single-pane or multi-pane) into a
    /// 50/50 split adjacent to `target_pane_id` along `side` without restarting any live sessions
    /// or pushing the docked tab into closed-tab history.
    pub(super) fn dock_tab_into_pane_split(
        &mut self,
        source_tab_id: TabId,
        target_pane_id: PaneId,
        side: SpatialDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.services.ui_extensions.has_workspace_layout() {
            return false;
        }
        let Some(target_tab_id) = self.state.tabs.iter().find_map(|t| {
            (!t.is_plugin_view() && t.layout.contains_pane(target_pane_id)).then_some(t.id)
        }) else {
            return false;
        };
        if source_tab_id == target_tab_id {
            return false;
        }
        let Some(source_idx) = self
            .state
            .tabs
            .iter()
            .position(|t| t.id == source_tab_id && !t.is_plugin_view())
        else {
            return false;
        };

        let mut source_tab = self.state.tabs.remove(source_idx);
        let docked_focus = source_tab.focused_pane;
        let moved_sessions: Vec<SessionId> = source_tab
            .terminal_leaves()
            .into_iter()
            .map(|(_, sid)| sid)
            .collect();
        let source_layout = source_tab.layout;

        let Some(target_tab) = self.state.tabs.iter_mut().find(|t| t.id == target_tab_id) else {
            return false;
        };
        if let Err(returned_layout) =
            target_tab
                .layout
                .split_pane_with_subtree(target_pane_id, side, source_layout)
        {
            // Target pane vanished unexpectedly; restore source tab untouched.
            source_tab.layout = returned_layout;
            self.state
                .tabs
                .insert(source_idx.min(self.state.tabs.len()), source_tab);
            return false;
        }
        target_tab.focused_pane = docked_focus;
        let prev_active = self.state.active_tab;
        self.state.set_active_tab(target_tab_id);
        if self.state.last_active_tab == Some(source_tab_id) {
            self.state.last_active_tab = None;
        }
        self.state.zoomed_pane = None;
        self.state.tab_progress.remove(&source_tab_id);

        // Migrate per-session metadata BEFORE emitting `TabClosed(source_tab_id)` so `pawsh.tabs`
        // preserves watermarks and OSC 9;4 progress for the still-live docked sessions.
        if let Some(provider) = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
        {
            provider.migrate_sessions_to_tab(source_tab_id, target_tab_id, &moved_sessions);
        }

        self.state.recompute_all_tab_progress();
        self.sync_all_session_watermarks(cx);
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.layout.focus_handle.focus(window, cx);

        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::TabClosed {
                tab_id: source_tab_id,
            },
            &mut follow,
            window,
            cx,
        );
        if prev_active != target_tab_id {
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(target_tab_id),
                &mut follow,
                window,
                cx,
            );
        }
        self.broadcast_host_event(
            &HostEvent::ActivePaneChanged(docked_focus),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.schedule_workspace_state_save(window, cx);
        self.bump_shared_ui_revision(cx);
        cx.notify();
        true
    }

    /// Moves an existing split pane (`source_pane_id`) to a 50/50 split adjacent to
    /// `target_pane_id` along `side` — supporting both in-tab re-docking and cross-tab moves
    /// without restarting any live sessions.
    pub(super) fn move_pane_into_split(
        &mut self,
        source_pane_id: PaneId,
        target_pane_id: PaneId,
        side: SpatialDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.services.ui_extensions.has_workspace_layout() || source_pane_id == target_pane_id {
            return false;
        }
        let Some(source_tab_id) = self.tab_id_for_pane(source_pane_id) else {
            return false;
        };
        let Some(target_tab_id) = self.tab_id_for_pane(target_pane_id) else {
            return false;
        };

        if source_tab_id == target_tab_id {
            let Some(tab) = self.state.tabs.iter_mut().find(|t| t.id == source_tab_id) else {
                return false;
            };
            if tab.layout.pane_count() <= 1 {
                return false;
            }
            let placeholder = LayoutNode::leaf(source_pane_id, SessionId::new());
            let old_layout = std::mem::replace(&mut tab.layout, placeholder);
            let (extracted, mut remaining) = match old_layout.extract_pane(source_pane_id) {
                Ok((extracted, Some(remaining))) => (extracted, remaining),
                Ok((extracted, None)) => {
                    tab.layout = LayoutNode::leaf(extracted.pane_id, extracted.session_id);
                    return false;
                }
                Err(restored) => {
                    tab.layout = restored;
                    return false;
                }
            };
            let leaf = LayoutNode::leaf(extracted.pane_id, extracted.session_id);
            if let Err(returned_leaf) =
                remaining.split_pane_with_subtree(target_pane_id, side, leaf)
            {
                tab.layout = LayoutNode::Split {
                    direction: SplitDirection::Horizontal,
                    ratio: 0.5,
                    first: Box::new(remaining),
                    second: Box::new(returned_leaf),
                };
                return false;
            }
            tab.layout = remaining;
            tab.focused_pane = source_pane_id;
            let prev_active = self.state.active_tab;
            self.state.set_active_tab(target_tab_id);
            self.state.zoomed_pane = None;

            self.sync_workspace_hub();
            self.sync_all_pane_focus_and_visibility(cx);
            self.sync_window_title(window);
            self.sync_taskbar_progress(window);
            self.layout.focus_handle.focus(window, cx);

            let mut follow = VecDeque::new();
            if prev_active != target_tab_id {
                self.broadcast_host_event(
                    &HostEvent::ActiveTabChanged(target_tab_id),
                    &mut follow,
                    window,
                    cx,
                );
            }
            self.broadcast_host_event(
                &HostEvent::ActivePaneChanged(source_pane_id),
                &mut follow,
                window,
                cx,
            );
            if !follow.is_empty() {
                self.dispatch_host_actions(follow.into(), window, cx);
            }
            self.schedule_workspace_state_save(window, cx);
            self.bump_shared_ui_revision(cx);
            cx.notify();
            return true;
        }

        // Cross-tab pane move: if source tab only holds this single pane, dock the whole tab.
        let source_pane_count = self
            .state
            .tabs
            .iter()
            .find(|t| t.id == source_tab_id)
            .map_or(0, |t| t.layout.pane_count());
        if source_pane_count <= 1 {
            return self.dock_tab_into_pane_split(source_tab_id, target_pane_id, side, window, cx);
        }

        // Source tab has >= 2 panes: extract just `source_pane_id` and splice it into `target_tab_id`.
        let Some(src_tab) = self.state.tabs.iter_mut().find(|t| t.id == source_tab_id) else {
            return false;
        };
        let placeholder = LayoutNode::leaf(source_pane_id, SessionId::new());
        let old_layout = std::mem::replace(&mut src_tab.layout, placeholder);
        let (extracted, remaining) = match old_layout.extract_pane(source_pane_id) {
            Ok((extracted, Some(remaining))) => (extracted, remaining),
            Ok((extracted, None)) => {
                src_tab.layout = LayoutNode::leaf(extracted.pane_id, extracted.session_id);
                return false;
            }
            Err(restored) => {
                src_tab.layout = restored;
                return false;
            }
        };
        src_tab.layout = remaining;
        if src_tab.focused_pane == source_pane_id
            && let Some((next_focus, _)) = layout_leaves(&src_tab.layout).first().copied()
        {
            src_tab.focused_pane = next_focus;
        }

        let leaf = LayoutNode::leaf(extracted.pane_id, extracted.session_id);
        let splice_res =
            if let Some(dst_tab) = self.state.tabs.iter_mut().find(|t| t.id == target_tab_id) {
                dst_tab
                    .layout
                    .split_pane_with_subtree(target_pane_id, side, leaf)
            } else {
                Err(leaf)
            };
        if let Err(returned_leaf) = splice_res {
            // Re-attach returned leaf back to source tab so no live pane is ever lost.
            if let Some(src_tab) = self.state.tabs.iter_mut().find(|t| t.id == source_tab_id) {
                let prev = std::mem::replace(
                    &mut src_tab.layout,
                    LayoutNode::leaf(source_pane_id, extracted.session_id),
                );
                src_tab.layout = LayoutNode::Split {
                    direction: SplitDirection::Horizontal,
                    ratio: 0.5,
                    first: Box::new(prev),
                    second: Box::new(returned_leaf),
                };
            }
            return false;
        }
        if let Some(dst_tab) = self.state.tabs.iter_mut().find(|t| t.id == target_tab_id) {
            dst_tab.focused_pane = source_pane_id;
        }
        let prev_active = self.state.active_tab;
        self.state.set_active_tab(target_tab_id);
        self.state.zoomed_pane = None;

        if let Some(provider) = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
        {
            provider.migrate_sessions_to_tab(source_tab_id, target_tab_id, &[extracted.session_id]);
        }

        self.state.recompute_all_tab_progress();
        self.sync_all_session_watermarks(cx);
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.layout.focus_handle.focus(window, cx);

        let mut follow = VecDeque::new();
        if prev_active != target_tab_id {
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(target_tab_id),
                &mut follow,
                window,
                cx,
            );
        }
        self.broadcast_host_event(
            &HostEvent::ActivePaneChanged(source_pane_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.schedule_workspace_state_save(window, cx);
        self.bump_shared_ui_revision(cx);
        cx.notify();
        true
    }

    pub(super) fn tab_id_for_pane(&self, pane_id: PaneId) -> Option<TabId> {
        self.state
            .tabs
            .iter()
            .find(|t| !t.is_plugin_view() && t.layout.session_for_pane(pane_id).is_some())
            .map(|t| t.id)
    }

    pub(super) fn tab_and_pane_for_session(
        &self,
        session_id: SessionId,
    ) -> Option<(TabId, PaneId)> {
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                if sid == session_id {
                    return Some((tab.id, pid));
                }
            }
        }
        None
    }

    /// Resolves the live `Entity<TerminalPaneView>` backing `session_id`, if open in this window.
    pub(super) fn find_pane_entity_by_session(
        &self,
        session_id: SessionId,
    ) -> Option<Entity<TerminalPaneView>> {
        let (_, pane_id) = self.tab_and_pane_for_session(session_id)?;
        self.sessions.pane_views.get(&pane_id).cloned()
    }

    /// Re-resolves per-session watermark overrides from active UI plugins (`pawsh.tabs`) and
    /// pushes them to every mounted `TerminalPaneView` (never called per frame).
    pub(super) fn sync_all_session_watermarks(&mut self, cx: &mut Context<Self>) {
        let pairs: Vec<(TabId, PaneId, SessionId)> = self
            .state
            .tabs
            .iter()
            .flat_map(|tab| {
                let tid = tab.id;
                tab.terminal_leaves()
                    .into_iter()
                    .map(move |(pid, sid)| (tid, pid, sid))
            })
            .collect();
        for (tab_id, pane_id, session_id) in pairs {
            if let Some(pane) = self.sessions.pane_views.get(&pane_id) {
                let wm = self
                    .services
                    .ui_extensions
                    .resolve_session_watermark(tab_id, session_id);
                pane.update(cx, |p, cx| {
                    p.set_session_watermark(wm, cx);
                });
            }
        }
    }

    /// Synchronizes custom scrollbar / minimap state, overlay-sync gating, search context-menu
    /// availability, and right-edge column inset to every pane.
    pub(super) fn sync_all_pane_scrollbars(&mut self, cx: &mut Context<Self>) {
        let active = self.services.ui_extensions.has_pane_scrollbar();
        let inset = self.services.ui_extensions.pane_scrollbar_inset_px();
        let visual_width = if active {
            self.services.ui_extensions.pane_scrollbar_visual_width_px()
        } else {
            0.0
        };
        let has_overlays = self.services.ui_extensions.has_pane_overlays();
        let search_available = self.is_search_plugin_active();
        for pane in self.sessions.pane_views.values() {
            pane.update(cx, |p, cx| {
                p.set_custom_scrollbar_metrics(active, inset, visual_width, cx);
                p.set_command_blocks_overlay_active(has_overlays);
                p.set_search_available(search_available, cx);
            });
        }
        cx.notify();
    }

    /// Reorders tabs in `CoreState` to match `order` (preserving pin-zone & group invariants).
    pub(super) fn apply_tab_reorder(&mut self, order: &[TabId], cx: &mut Context<Self>) {
        if self.state.reorder_tabs(order) {
            self.sync_workspace_hub();
            self.bump_shared_ui_revision(cx);
            cx.notify();
        }
    }

    /// Duplicates `tab_id` by opening a new tab targeting its focused pane's [`SessionTarget`].
    pub(super) fn duplicate_tab(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .state
            .tabs
            .iter()
            .find(|t| t.id == tab_id && !t.is_plugin_view())
            .and_then(|t| t.layout.session_for_pane(t.focused_pane))
            .and_then(|sid| self.state.sessions.get(&sid))
            .map(|m| m.target.clone());
        if let Some(target) = target {
            self.open_new_tab(&target, window, cx);
        }
    }

    /// Closes a batch of tabs cleanly (e.g. Close Others / Close Right / Close Group).
    pub(super) fn close_tabs_batch(
        &mut self,
        tab_ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for &id in tab_ids {
            if self.state.tabs.iter().any(|t| t.id == id) {
                self.close_tab_by_id(id, window, cx);
            }
        }
    }
}

/// Returns `true` only when a session is actively running a transport-managed, cancellable
/// in-place auto-reconnect loop (e.g. SSH) that supports accelerating retries via
/// [`CONTROL_SILENT_RECONNECT`] instead of requiring full transport replacement.
pub(crate) const fn should_accelerate_reconnect_in_place(
    state: &ConnectionState,
    reconnect_status: Option<&SessionReconnectUpdate>,
) -> bool {
    state.is_reconnecting()
        && matches!(
            reconnect_status,
            Some(SessionReconnectUpdate::Reconnecting {
                can_cancel: true,
                ..
            })
        )
}

#[cfg(test)]
mod reconnect_dispatch_tests {
    use super::*;

    #[test]
    fn reconnect_fast_path_accelerates_managed_ssh_but_replaces_mosh_and_inactive_sessions() {
        let ssh_reconnecting = SessionReconnectUpdate::Reconnecting {
            attempt: 2,
            max_attempts: Some(5),
            next_retry_ms: 4_000,
            reason: Some("connection reset".into()),
            can_cancel: true,
        };
        assert!(should_accelerate_reconnect_in_place(
            &ConnectionState::Reconnecting { attempt: 2 },
            Some(&ssh_reconnecting),
        ));

        // Mosh roaming emits `can_cancel: false` — clicking "Reconnect Now" must fall through
        // to `replace_transport` to spawn a fresh `mosh-client` rather than no-oping.
        let mosh_roaming = SessionReconnectUpdate::Reconnecting {
            attempt: 1,
            max_attempts: None,
            next_retry_ms: 0,
            reason: Some("Network offline — Mosh session roaming".into()),
            can_cancel: false,
        };
        assert!(!should_accelerate_reconnect_in_place(
            &ConnectionState::Reconnecting { attempt: 1 },
            Some(&mosh_roaming),
        ));

        // Without explicit managed reconnect metadata or when already inactive/connected,
        // fall through to full transport replacement.
        assert!(!should_accelerate_reconnect_in_place(
            &ConnectionState::Reconnecting { attempt: 1 },
            None,
        ));
        assert!(!should_accelerate_reconnect_in_place(
            &ConnectionState::Disconnected { reason: None },
            Some(&ssh_reconnecting),
        ));
        assert!(!should_accelerate_reconnect_in_place(
            &ConnectionState::Failed {
                error: "timeout".into(),
            },
            Some(&ssh_reconnecting),
        ));
        assert!(!should_accelerate_reconnect_in_place(
            &ConnectionState::Connected,
            None,
        ));
    }
}
