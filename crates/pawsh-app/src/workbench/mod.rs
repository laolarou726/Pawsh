//! Modular root GPUI view (`PawshWorkbench`) coordinating Core tabs, isolated
//! `Entity<TerminalPaneView>` panes, `SessionManager`, `PluginHost`, and `UiExtensionRegistry`.
//!
//! **Performance isolation invariant:** PTY output bursts, cursor blink ticks, mouse drags,
//! and scrollback events update ONLY the target `Entity<TerminalPaneView>` and NEVER call
//! `cx.notify()` on `PawshWorkbench`. Root workbench re-renders ONLY on low-frequency
//! structural/chrome transitions (tab switch, title change, state change, settings, plugins).

pub mod a11y;
pub mod actions;
pub mod backdrop_blur;
pub mod close_confirm;
pub mod command_guard;
pub mod config_recovery_banner;
pub mod external_plugins;
mod external_plugins_input;
pub mod external_ui;
pub mod history_overlay;
pub(crate) mod ime_switch;
pub mod input;
pub mod ipc_handler;
pub mod launch_configs;
pub mod launch_configs_modal;
pub mod launch_configs_service;
pub mod local_profiles_popover;
pub mod mcp_approval;
pub mod observer_bridge;
pub mod pane_appearance;
pub mod plugin_window;
pub mod quake_hotkey;
pub mod scrollback_persistence;
pub mod settings_bundle;
pub mod state;
pub mod substates;
pub mod titlebar;
pub mod transfer_modal;
pub mod unknown_keys_banner;
pub mod update_rollback_banner;
pub mod window_drag;
pub mod window_modes;
pub mod workspace_persistence;

mod appearance;
mod config_sync;
mod history_controller;
mod render;
mod services;
mod session_events;
mod sessions;
mod side_panel_frame;
mod startup;
mod tab_transfer;
mod window_ops;
mod workspace_folders;

pub use services::resolve_workbench_motion_policy;
pub use startup::WorkbenchStartupMode;
pub use substates::{ChromeState, LayoutState, OverlayState, ServicesState, SessionsState};

use services::{
    CursorCwdInputs, compute_active_session_fingerprint, compute_workspace_summaries_fingerprint,
    config_to_toml_table, default_local_home_cwd, is_wsl_shell_program, local_target_program,
    resolve_active_cursor_cwd, sync_relevant_config_hash,
};

use crate::core_settings::{
    CoreKeybindingsCallback, CorePluginsCallback, CoreSettingsSearchCallback, CoreTerminalCallback,
    CoreUpdateCallback, CoreWorkspaceCallback, TerminalAdvancedActionHandler,
    ordered_settings_tabs, resolve_active_settings_tab,
};
use crate::terminal_pane::{
    A11yEventCallback, FileHoverCallback, OverlaySyncCallback, PaneA11yEvent,
};
use actions::{core_default_keybinding_entries, sync_keybindings};
use command_guard::CommandGuardCallback;
use gpui_kit::{AnyElement, AnyWindowHandle, Context, Entity, Window};
use mcp_approval::McpApprovalCallback;

use pawsh_config::{KeybindingConflict, KeybindingPlatform};
use pawsh_core::{
    EnvironmentVisualStyle, I18nSnapshot, Locale, PaneId, PluginId, SessionId, SessionTarget,
    TerminalSize, global_i18n,
};
use pawsh_motion::TransitionDirection;
use pawsh_plugin_api::{CommandId, HookFlags, HostAction, HostEvent, ObserverInterest, OverlayId};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::a11y::{A11yBounds, A11yController, A11yNodeId};

use pawsh_ui::{
    ActiveCursorContext, ActiveSessionSummary, HostActionSink, TabSummary, UiExtensionRegistry,
    WorkspaceRenderView, host_action_sink,
};

use state::{CoreState, WorkspaceTab};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use workspace_persistence::unix_epoch_ms;

/// Root GPUI view assembling Core chrome and any active plugin contributions.
/// Resolves the [`PawshWorkbench`] entity mounted inside `handle`, whether hosted under
/// `gpui_kit::base::Root` (production windows) or mounted directly (headless tests).
pub fn workbench_from_window(
    handle: AnyWindowHandle,
    cx: &gpui_kit::App,
) -> Option<Entity<PawshWorkbench>> {
    if let Some(root_handle) = handle.downcast::<gpui_kit::base::Root>() {
        return root_handle
            .read_with(cx, |root, _| {
                root.view().clone().downcast::<PawshWorkbench>().ok()
            })
            .ok()
            .flatten();
    }
    handle
        .downcast::<PawshWorkbench>()
        .and_then(|wb_handle| wb_handle.entity(cx).ok())
}

/// Returns all live [`PawshWorkbench`] windows paired with their root workbench entity.
pub fn all_workbench_windows(cx: &gpui_kit::App) -> Vec<(AnyWindowHandle, Entity<PawshWorkbench>)> {
    cx.windows()
        .into_iter()
        .filter_map(|handle| workbench_from_window(handle, cx).map(|wb| (handle, wb)))
        .collect()
}

/// Returns all live [`PawshWorkbench`] windows except `excluded_window`, skipping
/// `excluded_window` before calling `workbench_from_window` so a window currently on the
/// GPUI stack is never re-leased.
pub fn other_workbench_windows(
    excluded_window: AnyWindowHandle,
    cx: &gpui_kit::App,
) -> Vec<(AnyWindowHandle, Entity<PawshWorkbench>)> {
    cx.windows()
        .into_iter()
        .filter(|&handle| handle != excluded_window)
        .filter_map(|handle| workbench_from_window(handle, cx).map(|wb| (handle, wb)))
        .collect()
}

/// Returns `true` when any live workbench window other than `excluded_window` already owns the
/// active Quake visor role.
pub fn any_other_workbench_visor_active(
    excluded_window: AnyWindowHandle,
    cx: &gpui_kit::App,
) -> bool {
    other_workbench_windows(excluded_window, cx)
        .into_iter()
        .any(|(_, wb)| wb.read(cx).chrome.quake_controller.visor_active)
}

/// Selects the preferred live workbench window for global Quake hotkey, Dock reopen, or IPC
/// `toggle-quake` dispatch: an existing active visor window first, otherwise the focused window,
/// otherwise the first open workbench window.
pub fn select_quake_target_window(
    cx: &gpui_kit::App,
) -> Option<(AnyWindowHandle, Entity<PawshWorkbench>)> {
    let windows = all_workbench_windows(cx);
    if let Some(visor) = windows
        .iter()
        .find(|(_, wb)| wb.read(cx).chrome.quake_controller.visor_active)
        .cloned()
    {
        return Some(visor);
    }
    cx.active_window()
        .and_then(|active| {
            windows
                .iter()
                .find(|(handle, _)| *handle == active)
                .cloned()
        })
        .or_else(|| windows.into_iter().next())
}

/// Root workbench view decomposed into cohesive domain sub-states:
/// core domain [`CoreState`], live [`SessionsState`], window [`LayoutState`],
/// visual [`ChromeState`], modal/a11y [`OverlayState`], and host [`ServicesState`].
pub struct PawshWorkbench {
    pub state: CoreState,
    pub sessions: SessionsState,
    pub layout: LayoutState,
    pub chrome: ChromeState,
    pub overlays: OverlayState,
    pub services: ServicesState,
}

impl Drop for PawshWorkbench {
    fn drop(&mut self) {
        self.chrome.window_alive.store(false, Ordering::Release);
        self.overlays.mcp_approval_timer_task = None;
        self.overlays.mcp_approval_pending = None;
        self.overlays.mcp_approval_queue.clear();
        if let Some(active) = self.sessions.active_transfer.take()
            && let Some(worker) = self.sessions.manager.get(active.session_id)
        {
            let _ = worker.cancel_active_transfer();
        }
        self.sessions.pending_drop_upload.clear();
        self.flush_remembered_window_size_sync(None);
        self.flush_recent_workspaces_sync();
        self.sessions.observer_bridge.detach_all();
        self.services
            .workspace_hub
            .unregister_window(self.state.window_id);
        self.sessions.workers_map.write().clear();
        self.overlays.search_overlay_store.clear();
    }
}

impl PawshWorkbench {
    pub(crate) fn ensure_terminal_advanced_action_handler(cx: &mut gpui_kit::App) {
        if !cx.has_global::<TerminalAdvancedActionHandler>() {
            cx.set_global(TerminalAdvancedActionHandler(Rc::new(
                |action, window, cx| {
                    let handle = window.window_handle();
                    // Use `cx.defer` instead of `window.defer`: `window.defer` already takes
                    // the window slot out of `cx.windows`, so `handle.update` inside it
                    // always fails with "window not found". Looking up the workbench entity
                    // inside `cx.defer` also avoids reading `handle` while `window` is still
                    // borrowed on the stack.
                    cx.defer(move |cx| {
                        let Some(wb_entity) = workbench_from_window(handle, cx) else {
                            return;
                        };
                        if let Err(err) = handle.update(cx, |_, window, cx| {
                            wb_entity.update(cx, |wb, cx| {
                                wb.handle_terminal_advanced_action(&action, window, cx);
                            });
                        }) {
                            tracing::warn!(
                                error = %err,
                                ?action,
                                "failed to dispatch terminal advanced action"
                            );
                        }
                    });
                },
            )));
        }
    }

    pub fn make_action_sink(cx: &Context<Self>) -> HostActionSink {
        let weak = cx.weak_entity();
        host_action_sink(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.dispatch_host_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_terminal_settings_callback(cx: &Context<Self>) -> CoreTerminalCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_terminal_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_update_settings_callback(cx: &Context<Self>) -> CoreUpdateCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_update_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_keybindings_settings_callback(
        cx: &Context<Self>,
    ) -> CoreKeybindingsCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_keybindings_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_settings_search_callback(cx: &Context<Self>) -> CoreSettingsSearchCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_settings_search_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_plugins_settings_callback(cx: &Context<Self>) -> CorePluginsCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_plugins_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_workspace_settings_callback(cx: &Context<Self>) -> CoreWorkspaceCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_core_workspace_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_command_guard_callback(cx: &Context<Self>) -> CommandGuardCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_command_guard_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_mcp_approval_callback(cx: &Context<Self>) -> McpApprovalCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_mcp_approval_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_external_panel_callback(
        cx: &Context<Self>,
    ) -> external_ui::ExternalPanelCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_external_panel_action(action, window, cx);
                });
            });
        })
    }

    /// Computes live inter-action keybinding conflicts for the active platform.
    pub(super) fn current_keybinding_conflicts(&self) -> Vec<KeybindingConflict> {
        let platform = KeybindingPlatform::current();
        let split_close = self
            .services
            .plugin_host
            .commands()
            .get(&CommandId::from("split.close_pane"))
            .is_some();
        let core_defaults = core_default_keybinding_entries(split_close, platform);
        self.services
            .plugin_host
            .commands()
            .detect_keybinding_conflicts(&self.state.config.keybindings, &core_defaults, platform)
    }

    /// Re-synchronizes GPUI keybindings from Core defaults + active plugins + `[keybindings]`
    /// overrides and updates the shared [`KeybindingsSnapshotProvider`] mirror (`P0.2`).
    pub(super) fn resync_keybindings(&mut self, cx: &mut Context<Self>) {
        let quake_hotkey = Some(self.state.config.window.quake.hotkey.as_str());
        sync_keybindings(
            self.services.plugin_host.commands(),
            &self.state.config.keybindings,
            quake_hotkey,
            cx,
        );
        let conflicts = self.current_keybinding_conflicts();
        self.services
            .cached_keybinding_conflicts
            .clone_from(&conflicts);
        let mut guard = self.services.keybindings_snapshot_mirror.write();
        guard.0 = self.state.config.keybindings.clone();
        guard.1 = conflicts;
    }

    pub(super) fn make_size_changed_callback(
        cx: &Context<Self>,
    ) -> crate::terminal_pane::ResizeNotifyCallback {
        let weak_wb = cx.weak_entity();
        Rc::new(
            move |sid: SessionId, new_size: TerminalSize, cx: &mut gpui_kit::App| {
                let weak_wb = weak_wb.clone();
                cx.defer(move |cx| {
                    let _ = weak_wb.update(cx, |wb, cx| {
                        if let Some(meta) = wb.state.sessions.get_mut(&sid)
                            && meta.size != new_size
                        {
                            meta.size = new_size;
                            wb.services
                                .plugin_host
                                .dispatch_output_observer_resize(sid, new_size);
                            if wb.services.ui_extensions.has_bottom_bar() {
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
    }

    pub(super) fn make_file_hover_callback(cx: &Context<Self>) -> FileHoverCallback {
        let hover_wb = cx.weak_entity();
        Rc::new(
            move |pid: PaneId,
                  sid: SessionId,
                  hovering: bool,
                  count: usize,
                  window: &mut Window,
                  cx: &mut gpui_kit::App| {
                let hover_wb = hover_wb.clone();
                window.defer(cx, move |window, cx| {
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
                });
            },
        )
    }

    pub(super) fn make_overlay_sync_callback(cx: &Context<Self>) -> OverlaySyncCallback {
        let overlay_wb = cx.weak_entity();
        Rc::new(move |cx: &mut gpui_kit::App| {
            let overlay_wb = overlay_wb.clone();
            cx.defer(move |cx| {
                let _ = overlay_wb.update(cx, |_wb, cx| {
                    cx.notify();
                });
            });
        })
    }

    pub(super) fn make_a11y_event_callback(cx: &Context<Self>) -> A11yEventCallback {
        let a11y_wb = cx.weak_entity();
        Rc::new(
            move |pane_id: PaneId, event: PaneA11yEvent, cx: &mut gpui_kit::App| {
                let a11y_wb = a11y_wb.clone();
                cx.defer(move |cx| {
                    let _ = a11y_wb.update(cx, |wb, cx| {
                        wb.handle_pane_a11y_event(pane_id, event, cx);
                    });
                });
            },
        )
    }

    /// Replaces the workbench's [`A11yController`] (e.g. injecting [`pawsh_ui::a11y::TestA11yBridge`]
    /// in automated verification tests) and re-synchronizes the root focus scope and active hint.
    pub fn set_a11y_controller(&mut self, ctrl: A11yController) {
        self.overlays.a11y = ctrl;
        self.overlays.a11y_window_attached = false;
        let _ = self.refresh_a11y_active_hint();
        self.sync_root_a11y_focus_scope();
    }

    /// Refreshes the shared atomic active-screen-reader hint used by `TerminalPaneView` to
    /// skip all accessibility work on hot output bursts when no screen reader is listening.
    #[inline]
    pub fn refresh_a11y_active_hint(&self) -> bool {
        let active = self.overlays.a11y.is_active();
        self.overlays
            .a11y_active_hint
            .store(active, Ordering::Relaxed);
        active
    }

    /// Synchronizes `FocusScopeId::ROOT` landmarks and active terminal focus in
    /// `self.overlays.a11y`.
    pub(crate) fn sync_root_a11y_focus_scope(&mut self) {
        let active_pane = self.state.active_pane_and_session().map(|(pid, _)| pid);
        let session_label = self.state.active_session_meta().map(|m| m.title.clone());
        a11y::sync_root_focus_scope(
            &mut self.overlays.a11y,
            active_pane,
            session_label.as_deref(),
            global_i18n().locale(),
        );
        self.sync_config_recovery_a11y();
        self.sync_unknown_keys_a11y();
    }

    /// Synchronizes the currently active terminal pane's snapshot, cursor, selection, interactive
    /// modes (Vi / Hints / hovered hyperlink), and bounds into `self.overlays.a11y` when active.
    ///
    /// Zero overhead when `!self.overlays.a11y.is_active()`. Never calls `cx.notify()`.
    pub fn sync_active_terminal_a11y(&mut self, cx: &gpui_kit::App) {
        if !self.refresh_a11y_active_hint() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(pane_entity) = self.sessions.pane_views.get(&pane_id) else {
            return;
        };
        let session_label = self
            .state
            .sessions
            .get(&session_id)
            .map(|m| m.title.clone())
            .or_else(|| self.state.active_tab_ref().map(|t| t.title.clone()));
        let pane = pane_entity.read(cx);
        let snapshot = Arc::clone(pane.snapshot());
        let mode_state = pane.a11y_mode_state(session_label);
        let bounds = A11yBounds::from_gpui(pane.bounds());
        let focused = !self.overlays.a11y.focus_manager().is_trapped();
        let node_id = a11y::pane_a11y_node_id(pane_id);
        let _ = self.overlays.a11y.sync_terminal(
            A11yNodeId::ROOT,
            node_id,
            &snapshot,
            &mode_state,
            bounds,
            focused,
            unix_epoch_ms(),
        );
    }

    fn handle_pane_a11y_event(
        &mut self,
        pane_id: PaneId,
        event: PaneA11yEvent,
        cx: &mut Context<Self>,
    ) {
        let active_pane = self.state.active_pane_and_session().map(|(pid, _)| pid);
        match event {
            PaneA11yEvent::SnapshotOrStateChanged | PaneA11yEvent::ModeTransition => {
                if active_pane == Some(pane_id) && self.refresh_a11y_active_hint() {
                    self.sync_active_terminal_a11y(cx);
                }
            }
            PaneA11yEvent::PasteConfirmOpened {
                line_count,
                char_count,
            } => {
                let initial_focus = a11y::push_paste_confirm_modal_scope(
                    &mut self.overlays.a11y,
                    global_i18n().locale(),
                );
                if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |p, cx| {
                        p.set_paste_focused_a11y_node(initial_focus, cx);
                    });
                }
                if self.refresh_a11y_active_hint() {
                    let _ = self
                        .overlays
                        .a11y
                        .terminal_mut()
                        .announce_paste_confirmation(line_count, char_count, unix_epoch_ms());
                    let _ = self.overlays.a11y.flush_announcements();
                }
            }
            PaneA11yEvent::PasteConfirmClosed => {
                if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |p, cx| {
                        p.set_paste_focused_a11y_node(None, cx);
                    });
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_PASTE_CONFIRM,
                    a11y::A11Y_NODE_PASTE_CONFIRM_DIALOG,
                );
            }
        }
    }

    pub(crate) fn sync_command_guard_a11y_scope_entries(&mut self) {
        if let Some(pending) = &self.overlays.command_guard_pending {
            let wants_typed = pending
                .require_typed_confirmation
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            a11y::update_command_guard_modal_entries(
                &mut self.overlays.a11y,
                wants_typed,
                pending.blocked,
                pending.can_execute(),
            );
        }
    }

    pub(crate) fn sync_mcp_approval_a11y_scope_entries(&mut self) {
        if let Some(pending) = &self.overlays.mcp_approval_pending {
            a11y::update_mcp_approval_modal_entries(
                &mut self.overlays.a11y,
                pending.requires_explicit_checkbox,
                pending.can_approve(),
            );
        }
    }

    /// Resolves the [`EnvironmentVisualStyle`] for the active session (if any).
    pub(super) fn resolve_active_env_style(&self) -> Option<EnvironmentVisualStyle> {
        let meta = self.state.active_session_meta()?;
        self.resolve_env_style_for_session(meta.id, &meta.target)
    }

    pub(super) fn resolve_env_style_for_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        self.services
            .ui_extensions
            .resolve_environment_style_for_session(session_id, target)
            .map(|s| s.clamped())
    }

    #[inline]
    pub(crate) const fn plugin_window_revision(&self) -> u64 {
        self.chrome.plugin_window_revision
    }

    #[inline]
    pub(crate) fn bump_plugin_window_revision(&mut self) {
        self.chrome.plugin_window_revision = self.chrome.plugin_window_revision.wrapping_add(1);
    }

    #[inline]
    pub(super) fn should_poll_foreground_process(&self) -> bool {
        self.state.config.terminal.show_running_command_in_title
            || self
                .services
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            || self.services.ui_extensions.has_env_isolation()
            || self.state.has_active_local_progress()
    }

    /// Builds [`ActiveCursorContext`] for the currently focused terminal pane (lock-free).
    fn build_active_cursor_context(&self, cx: &gpui_kit::App) -> Option<ActiveCursorContext> {
        let (pane_id, session_id) = self.state.active_pane_and_session()?;
        let pane_entity = self.sessions.pane_views.get(&pane_id)?;
        let pane = pane_entity.read(cx);
        let meta = self.state.sessions.get(&session_id);
        let in_alt_screen = pane.in_alt_screen();
        let pane_in_mode = pane.pane_in_mode();
        let transport_id: Arc<str> = meta.map_or_else(
            || Arc::from(pawsh_core::LOCAL_TRANSPORT_ID),
            |m| Arc::from(m.target.transport_id.as_str()),
        );
        let shell_program = pane
            .resolved_shell_program()
            .or_else(|| meta.and_then(|m| local_target_program(&m.target)));
        let foreground_process: Option<Arc<str>> = meta
            .and_then(|m| m.running_command.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Arc::from);
        let is_wsl_profile = pane.is_local()
            && is_wsl_shell_program(
                shell_program.as_deref(),
                meta.and_then(|m| m.target.subtitle.as_deref()),
            );
        let in_nested_remote_command = pane.is_local()
            && (pane.is_running_remote_command()
                || (!is_wsl_profile
                    && foreground_process
                        .as_deref()
                        .is_some_and(pawsh_term::is_interactive_remote_command)));
        let is_remote_or_wsl_subshell = is_wsl_profile || in_nested_remote_command;
        let is_local = pane.is_local() && !is_remote_or_wsl_subshell;
        let wants_line = !in_alt_screen
            && !pane_in_mode
            && self
                .services
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE);
        let (is_prompt_ready, line_before_cursor, line_after_cursor, prompt_cwd_hint) =
            if wants_line {
                match pane.active_prompt_snapshot() {
                    Some(snap) => (
                        true,
                        snap.input.to_string(),
                        snap.line_after_cursor.to_string(),
                        snap.cwd_hint,
                    ),
                    None => (false, String::new(), String::new(), None),
                }
            } else if !in_alt_screen
                && !pane_in_mode
                && pane.snapshot().cwd.is_none()
                && meta.is_none_or(|m| m.cwd.is_none())
            {
                let hint = pane.active_prompt_snapshot().and_then(|snap| snap.cwd_hint);
                (false, String::new(), String::new(), hint)
            } else {
                (false, String::new(), String::new(), None)
            };
        let cwd = resolve_active_cursor_cwd(CursorCwdInputs {
            is_local,
            is_wsl_profile,
            in_nested_remote_command,
            osc_cwd: pane.snapshot().cwd.as_ref(),
            os_cwd: if is_local {
                pane.cached_working_directory()
            } else {
                None
            },
            prompt_cwd_hint,
            meta_cwd: meta.and_then(|m| m.cwd.as_deref()),
            home_cwd: if is_local {
                default_local_home_cwd()
            } else {
                None
            },
        });
        Some(ActiveCursorContext {
            pane_id,
            session_id,
            pane_bounds: pane.bounds(),
            cursor_rect: pane.cursor_rect(),
            line_before_cursor,
            line_after_cursor,
            cwd,
            in_alt_screen,
            is_local,
            is_prompt_ready,
            transport_id,
            shell_program,
            is_remote_or_wsl_subshell,
            pane_in_mode,
            foreground_process,
        })
    }

    /// Refreshes `self.chrome.cached_i18n` only when `global_i18n().revision()` advances
    /// (1 `AtomicU64` compare per frame instead of repeated `ArcSwap::load_full()` calls).
    #[inline]
    pub(crate) fn refresh_i18n_snapshot(&mut self) {
        let rev = global_i18n().revision();
        if rev != self.chrome.cached_i18n_rev {
            self.chrome.cached_i18n = global_i18n().snapshot();
            self.chrome.cached_i18n_rev = rev;
        }
    }

    /// Returns a cloned handle to the up-to-date cached [`I18nSnapshot`].
    #[inline]
    pub(crate) fn i18n_snapshot(&mut self) -> Arc<I18nSnapshot> {
        self.refresh_i18n_snapshot();
        Arc::clone(&self.chrome.cached_i18n)
    }

    /// Ensures `self.chrome.cached_active_session` matches the current [`CoreState`] without
    /// allocating when unchanged.
    #[inline]
    fn ensure_active_session_cached(&mut self) {
        let key = compute_active_session_fingerprint(&self.state);
        if self.chrome.cached_active_session_key != Some(key) {
            self.chrome.cached_active_session = self.state.build_active_session_summary();
            self.chrome.cached_active_session_key = Some(key);
        }
    }

    /// Ensures `self.chrome.cached_tab_summaries` and `self.chrome.cached_all_sessions` match the
    /// current [`CoreState`] without allocating when unchanged.
    #[inline]
    fn ensure_workspace_summaries_cached(&mut self) {
        let key = compute_workspace_summaries_fingerprint(&self.state);
        if self.chrome.cached_workspace_summaries_key != Some(key) {
            self.chrome.cached_tab_summaries = self.state.build_tab_summaries();
            self.chrome.cached_all_sessions = self.state.build_all_session_summaries();
            self.chrome.cached_workspace_summaries_key = Some(key);
        }
    }

    /// Unified single-window locale synchronization used by Preferences, OOBE skip/finish,
    /// and external `config.toml` hot-reload.
    pub(crate) fn sync_active_locale(
        &mut self,
        resolved: Locale,
        broadcast_to_window: bool,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        pawsh_core::set_global_locale(resolved);
        self.refresh_i18n_snapshot();
        self.sync_launch_config_commands();
        self.overlays.a11y.set_locale(resolved);
        self.sync_root_a11y_focus_scope();
        self.sync_update_rollback_a11y();
        self.services.ui_extensions.refresh_settings_tabs();
        if broadcast_to_window {
            self.broadcast_host_event(&HostEvent::LocaleChanged(resolved), queue, window, cx);
        }
    }

    /// Computes the effective chrome layout overrides for this window (defaults for normal
    /// windows; active Quake overrides when `chrome.quake_controller.visor_active` is `true`).
    pub(crate) fn current_chrome_layout(&self) -> pawsh_ui::ChromeLayoutState {
        pawsh_ui::ChromeLayoutState::resolve_with_density(
            self.chrome.quake_controller.visor_active,
            self.state.tabs.len(),
            self.chrome.quake_controller.keep_open_pinned,
            &self.state.config.window.quake,
            self.state.config.ui.ui_density,
        )
    }

    /// Lightweight input-path variant of [`Self::with_render_view`] that skips allocating
    /// `plugin_descriptors`, `active_env_style`, and (whenever no overlay/popover/settings modal
    /// or plugin workspace tab is open) `tabs`, `all_sessions`, and `active_settings_tab`, while
    /// borrowing cached `i18n` and `active_session` summaries with zero per-keystroke clones.
    pub fn with_input_view<R>(
        &mut self,
        include_cursor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(
            &mut UiExtensionRegistry,
            &WorkspaceRenderView<'_>,
            &mut Window,
            &mut gpui_kit::App,
        ) -> R,
    ) -> R {
        self.refresh_i18n_snapshot();
        self.ensure_active_session_cached();
        let fast_terminal_path = !self.state.settings_open
            && self.state.active_overlay.is_none()
            && self.state.active_popover.is_none()
            && !self
                .state
                .active_tab_ref()
                .is_some_and(WorkspaceTab::is_plugin_view);
        if !fast_terminal_path {
            self.ensure_workspace_summaries_cached();
        }
        let active_cursor = include_cursor
            .then(|| self.build_active_cursor_context(cx))
            .flatten();
        let active_settings_tab = (!fast_terminal_path)
            .then(|| {
                resolve_active_settings_tab(
                    &self.state.active_settings_tab,
                    &self.services.ui_extensions,
                )
            })
            .map(str::to_string);
        let active_settings_sub_section = active_settings_tab.as_deref().and_then(|tab| {
            self.state
                .settings_search_ui
                .active_sub_section_for_tab(tab)
                .map(|sub| sub.slug().to_string())
        });
        let settings_highlight_anchor = active_settings_tab.as_deref().and_then(|tab| {
            self.state
                .settings_search_ui
                .highlighted_target
                .as_ref()
                .filter(|h| h.tab_id == tab)
                .map(|h| h.anchor_id.clone())
        });
        let tabs: &[TabSummary] = if fast_terminal_path {
            &[]
        } else {
            &self.chrome.cached_tab_summaries
        };
        let all_sessions: &[ActiveSessionSummary] = if fast_terminal_path {
            &[]
        } else {
            &self.chrome.cached_all_sessions
        };

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.chrome.theme,
            motion: &self.chrome.motion,
            i18n: &self.chrome.cached_i18n,
            system_tone: self.chrome.system_tone,
            system_accent: self.chrome.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: self.chrome.cached_active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: None,
            all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: active_settings_tab.as_deref(),
            active_settings_sub_section: active_settings_sub_section.as_deref(),
            settings_highlight_anchor: settings_highlight_anchor.as_deref(),
            mcp_server_enabled: self.state.workspace_ui.mcp_server_enabled,
            reduce_motion: cx.reduce_motion(),
            commands: self.services.plugin_host.commands(),
            quick_connect: self.services.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.chrome.cached_plugin_descriptors,
            services: self.services.plugin_host.services(),
        };

        f(&mut self.services.ui_extensions, &view, window, cx)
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
            &mut gpui_kit::App,
        ) -> R,
    ) -> R {
        self.refresh_i18n_snapshot();
        self.ensure_active_session_cached();
        self.ensure_workspace_summaries_cached();
        let active_cursor = self.build_active_cursor_context(cx);
        let active_env_style = self.resolve_active_env_style();
        let active_settings_tab = resolve_active_settings_tab(
            &self.state.active_settings_tab,
            &self.services.ui_extensions,
        )
        .to_string();
        let active_settings_sub_section = self
            .state
            .settings_search_ui
            .active_sub_section_for_tab(&active_settings_tab)
            .map(|sub| sub.slug().to_string());
        let settings_highlight_anchor = self
            .state
            .settings_search_ui
            .highlighted_target
            .as_ref()
            .filter(|h| h.tab_id == active_settings_tab)
            .map(|h| h.anchor_id.clone());

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.chrome.theme,
            motion: &self.chrome.motion,
            i18n: &self.chrome.cached_i18n,
            system_tone: self.chrome.system_tone,
            system_accent: self.chrome.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs: &self.chrome.cached_tab_summaries,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: self.chrome.cached_active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: active_env_style.as_ref(),
            all_sessions: &self.chrome.cached_all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: Some(active_settings_tab.as_str()),
            active_settings_sub_section: active_settings_sub_section.as_deref(),
            settings_highlight_anchor: settings_highlight_anchor.as_deref(),
            mcp_server_enabled: self.state.workspace_ui.mcp_server_enabled,
            reduce_motion: cx.reduce_motion(),
            commands: self.services.plugin_host.commands(),
            quick_connect: self.services.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.chrome.cached_plugin_descriptors,
            services: self.services.plugin_host.services(),
        };

        f(&mut self.services.ui_extensions, &view, window, cx)
    }

    /// Read-only workspace view rendering helper invoked by standalone `PluginWindowView` windows.
    pub fn render_plugin_workspace_view_readonly(
        &self,
        plugin_id: &PluginId,
        view_id: &str,
        bound_session: Option<SessionId>,
        window: &Window,
        cx: &gpui_kit::App,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let fresh_i18n = (global_i18n().revision() != self.chrome.cached_i18n_rev)
            .then(|| global_i18n().snapshot());
        let i18n_ref: &Arc<I18nSnapshot> = fresh_i18n.as_ref().unwrap_or(&self.chrome.cached_i18n);
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let active_env_style = self.resolve_active_env_style();
        let active_settings_tab = resolve_active_settings_tab(
            &self.state.active_settings_tab,
            &self.services.ui_extensions,
        )
        .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.chrome.theme,
            motion: &self.chrome.motion,
            i18n: i18n_ref,
            system_tone: self.chrome.system_tone,
            system_accent: self.chrome.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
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
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: self.state.workspace_ui.mcp_server_enabled,
            reduce_motion: cx.reduce_motion(),
            commands: self.services.plugin_host.commands(),
            quick_connect: self.services.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.chrome.cached_plugin_descriptors,
            services: self.services.plugin_host.services(),
        };

        self.services
            .ui_extensions
            .render_workspace_view_for_plugin(plugin_id, view_id, bound_session, &view, sink)
    }

    /// Broadcasts a low-frequency [`HostEvent`] to subscribed domain and active UI plugins.
    pub fn broadcast_host_event(
        &mut self,
        event: &HostEvent,
        queue: &mut VecDeque<HostAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        queue.extend(self.services.plugin_host.dispatch_host_event(event));
        queue.extend(self.services.ui_extensions.handle_event(event, window, cx));
    }

    /// Synchronizes `SessionObserverBridge` subscriptions across all open sessions after live
    /// plugin toggles or dynamic observer interest changes so enabling/disabling `pawsh.triggers`,
    /// `pawsh.recorder`, or `pawsh.ai` attaches/detaches `LINE` and `RAW_OUTPUT` independently
    /// with zero restart.
    pub(super) fn sync_all_session_observers(&mut self) {
        let hook_only = self.services.plugin_host.wants_line_output()
            && !self
                .services
                .plugin_host
                .output_observers()
                .has_interest(ObserverInterest::LINE);
        self.sessions
            .observer_bridge
            .set_hook_line_subscribers(hook_only);
        let pairs: Vec<(SessionId, Option<PaneId>, SessionWorkerHandle)> = self
            .state
            .tabs
            .iter()
            .flat_map(WorkspaceTab::terminal_leaves)
            .filter_map(|(pid, sid)| {
                self.sessions
                    .manager
                    .get(sid)
                    .cloned()
                    .map(|worker| (sid, Some(pid), worker))
            })
            .collect();
        self.sessions
            .observer_bridge
            .sync_sessions(pairs.iter().map(|(sid, pid, w)| (*sid, *pid, w)));
    }

    /// Drains pending completed output lines from `ObserverLineQueue` and dispatches them
    /// through `PluginHost::dispatch_line_output` (`pawsh.triggers`, `pawsh.recorder`, `pawsh.ai`).
    pub(super) fn drain_observer_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.sessions.observer_line_queue.drain_up_to(128);
        if batch.is_empty() {
            return;
        }
        let mut actions = Vec::new();
        for mut item in batch {
            item.event.in_alt_screen = item
                .pane_id
                .and_then(|pid| self.sessions.pane_views.get(&pid).cloned())
                .or_else(|| self.find_pane_entity_by_session(item.event.session_id))
                .is_some_and(|pane| pane.read(cx).in_alt_screen());
            actions.extend(self.services.plugin_host.dispatch_line_output(&item.event));
        }
        if !actions.is_empty() {
            self.dispatch_host_actions(actions, window, cx);
        }
    }

    /// Ensures `self.layout.focus_handle` owns GPUI window focus whenever no `gpui-component`
    /// dialog/sheet overlay is active, so root `on_key_down` and `EntityInputHandler` (text & IME
    /// commits) never drop input after clicking child controls (e.g. hot-enabling plugins in
    /// Preferences -> Plugins and immediately typing in settings).
    pub(crate) fn ensure_workbench_focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        if self.layout.focus_handle.is_focused(window) {
            return;
        }
        let has_kit_modal = window
            .window_handle()
            .downcast::<gpui_kit::base::Root>()
            .is_some()
            && cx.has_global::<gpui_kit::component::Theme>()
            && {
                use gpui_kit::component::WindowExt as _;
                window.has_active_dialog(cx) || window.has_active_sheet(cx)
            };
        if !has_kit_modal {
            self.layout.focus_handle.focus(window, cx);
        }
    }

    /// Updates the active Z4 popover and drives its `PresenceSlot` enter/exit animation.
    pub(crate) fn set_active_popover(&mut self, next: Option<OverlayId>, cx: &mut Context<Self>) {
        if next
            .as_ref()
            .is_none_or(|id| id.as_str() != titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.state.popover_working_dir = state::PopoverWorkingDirSelection::Default;
        }
        self.state.active_popover.clone_from(&next);
        let now = cx.background_executor().now();
        self.overlays
            .popover_slot
            .set_target(next, now, &self.chrome.motion);
        self.sync_pane_scroll_suppression(cx);
    }

    /// Updates the active Z5 modal overlay and drives its `PresenceSlot` enter/exit animation.
    pub(crate) fn set_active_overlay(&mut self, next: Option<OverlayId>, cx: &mut Context<Self>) {
        let prev = self.state.active_overlay.clone();
        self.state.active_overlay.clone_from(&next);
        let now = cx.background_executor().now();
        self.overlays
            .overlay_slot
            .set_target(next.clone(), now, &self.chrome.motion);
        match (prev, next) {
            (None, Some(id)) => {
                a11y::push_plugin_overlay_modal_scope(
                    &mut self.overlays.a11y,
                    id.as_str(),
                    global_i18n().locale(),
                );
            }
            (Some(_), None) => {
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_PLUGIN_OVERLAY,
                    a11y::A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                );
            }
            (Some(old), Some(new_id)) if old != new_id => {
                a11y::update_plugin_overlay_dialog_label(&mut self.overlays.a11y, new_id.as_str());
            }
            _ => {}
        }
        self.sync_pane_scroll_suppression(cx);
    }

    /// Opens or closes the Preferences modal cleanly via `PresenceController`.
    pub(crate) fn set_settings_open(&mut self, open: bool, cx: &mut Context<Self>) {
        let was_open = self.state.settings_open;
        self.state.settings_open = open;
        let now = cx.background_executor().now();
        self.overlays
            .settings_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.settings_motion.set_open_at(open, now);
        if open {
            self.set_active_popover(None, cx);
            self.set_active_overlay(None, cx);
            if !was_open {
                a11y::push_settings_modal_scope(&mut self.overlays.a11y, global_i18n().locale());
            }
            let effective = resolve_active_settings_tab(
                &self.state.active_settings_tab,
                &self.services.ui_extensions,
            )
            .to_string();
            self.overlays.settings_page_transition.snap_to(effective);
        } else {
            self.close_profile_appearance_editor(cx);
            self.state.settings_search_ui.reset_on_close();
            self.state.terminal_ui.clear_input_focus();
            self.state.plugins_ui.clear_input_focus();
            self.state.workspace_ui.clear_input_focus();
            self.services.ui_extensions.clear_all_settings_input_focus();
            if was_open {
                a11y::pop_modal_scope_with_nodes(
                    &mut self.overlays.a11y,
                    a11y::FOCUS_SCOPE_SETTINGS,
                    a11y::A11Y_NODE_SETTINGS_DIALOG,
                );
            }
            self.sync_pane_scroll_suppression(cx);
        }
    }

    /// Navigates Preferences to `slug`, opening the modal if closed or playing a directional
    /// vertical `PageTransitionController` transition when already open.
    pub(crate) fn open_settings_tab(&mut self, slug: String, cx: &mut Context<Self>) {
        if self.state.settings_open {
            self.state.settings_search_ui.clear_input_focus();
            self.state.settings_search_ui.showing_results = false;
            self.state.settings_search_ui.highlighted_target = None;
            self.state
                .settings_search_ui
                .pending_anchor_scroll
                .set(false);
            self.state.settings_search_ui.exit_sub_section();
        } else {
            self.close_profile_appearance_editor(cx);
            self.state.settings_search_ui.reset_on_close();
        }
        self.open_settings_tab_inner(slug, cx);
    }

    /// Navigates Preferences to `slug` while keeping the active global search query intact
    /// so users can jump back to search results or inspect other matches on the target tab.
    pub(crate) fn open_settings_tab_preserving_search(
        &mut self,
        slug: String,
        cx: &mut Context<Self>,
    ) {
        self.state.settings_search_ui.clear_input_focus();
        self.state.settings_search_ui.showing_results = false;
        self.open_settings_tab_inner(slug, cx);
    }

    fn open_settings_tab_inner(&mut self, slug: String, cx: &mut Context<Self>) {
        let was_open = self.state.settings_open;
        let resolved_next =
            resolve_active_settings_tab(&slug, &self.services.ui_extensions).to_string();
        self.state.active_settings_tab = slug;
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
        self.state.workspace_ui.clear_input_focus();
        self.services.ui_extensions.clear_all_settings_input_focus();
        self.set_active_popover(None, cx);
        self.set_active_overlay(None, cx);

        let now = cx.background_executor().now();
        if was_open {
            let order = ordered_settings_tabs(&self.services.ui_extensions);
            let from_idx = order
                .iter()
                .position(|&s| s == self.overlays.settings_page_transition.current().as_str())
                .unwrap_or(0);
            let to_idx = order
                .iter()
                .position(|&s| s == resolved_next.as_str())
                .unwrap_or(0);
            let dir = TransitionDirection::from_indices(from_idx, to_idx);
            self.overlays.settings_page_transition.transition_to(
                resolved_next,
                dir,
                &self.chrome.motion,
                now,
            );
        } else {
            self.state.settings_open = true;
            a11y::push_settings_modal_scope(&mut self.overlays.a11y, global_i18n().locale());
            self.overlays
                .settings_motion
                .sync_overlay_policy(&self.chrome.motion);
            self.overlays.settings_motion.set_open_at(true, now);
            self.overlays
                .settings_page_transition
                .snap_to(resolved_next);
        }
        self.sync_pane_scroll_suppression(cx);
    }

    /// Refreshes the zero-allocation per-frame snapshot of registered plugin descriptors
    /// whenever plugin activation/deactivation state changes.
    pub(crate) fn refresh_plugin_descriptors_cache(&mut self) {
        self.chrome.cached_plugin_descriptors = self
            .services
            .plugin_host
            .descriptors(&self.state.config.plugins);
    }

    /// Returns `true` when an overlay or popover ID belongs to `plugin_id` (exact match or
    /// `<plugin_id>.*` namespace prefix).
    #[inline]
    pub(crate) fn overlay_belongs_to_plugin(overlay_id: &OverlayId, plugin_id: &PluginId) -> bool {
        let ov = overlay_id.as_str();
        let pid = plugin_id.as_str();
        ov == pid
            || ov
                .strip_prefix(pid)
                .is_some_and(|rest| rest.starts_with('.'))
    }

    /// Returns `true` when the `pawsh.search` plugin is currently active.
    #[inline]
    pub(super) fn is_search_plugin_active(&self) -> bool {
        self.services
            .plugin_host
            .commands()
            .get(&CommandId::new("search.open"))
            .is_some()
    }

    pub fn schedule_debounced_save(&mut self, cx: &mut Context<Self>) {
        self.services.window_size_save_task = None;
        self.layout.window_size_dirty = false;
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();

        // Update thread-safe SettingsSnapshotProvider mirror for `pawsh.cloud_sync`.
        // Skip full AppConfig -> toml::Table serialization whenever cloud sync is not subscribed.
        let wants_config_saved = !self.services.suppress_config_saved_event
            && self
                .services
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_CONFIG_SAVED);
        if wants_config_saved {
            let baseline_hash = if let Some(h) = self.services.last_sync_config_hash {
                h
            } else {
                let h = self
                    .services
                    .last_sync_baseline_config
                    .take()
                    .map_or(0, |baseline| {
                        sync_relevant_config_hash(&config_to_toml_table(&baseline))
                    });
                self.services.last_sync_config_hash = Some(h);
                h
            };
            let next_table = config_to_toml_table(&config);
            let next_sync_hash = sync_relevant_config_hash(&next_table);
            let next_rev = self
                .services
                .settings_snapshot_mirror
                .write()
                .update_with_table(config.clone(), next_table);
            if next_sync_hash != baseline_hash {
                self.services.last_sync_config_hash = Some(next_sync_hash);
                let _ = self
                    .services
                    .plugin_host
                    .dispatch_host_event(&HostEvent::ConfigSaved { revision: next_rev });
            }
        } else {
            let _ = self
                .services
                .settings_snapshot_mirror
                .write()
                .update_lazy(config.clone());
        }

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
        self.services.save_debounce_task = Some(task);
    }
}

#[cfg(test)]
#[path = "tests_cursor.rs"]
mod cursor_context_helper_tests;

#[cfg(test)]
#[path = "tests.rs"]
mod motion_policy_tests;

#[cfg(test)]
mod a11y_p6_tests;
