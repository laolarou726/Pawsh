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
pub mod titlebar;
pub mod transfer_modal;
pub mod unknown_keys_banner;
pub mod update_rollback_banner;
pub mod window_drag;
pub mod window_modes;
pub mod workspace_persistence;

mod config_sync;
mod history_controller;
mod render;
mod services;
mod session_events;
mod sessions;
mod side_panel_frame;
mod startup;
mod tab_transfer;
mod workspace_folders;

pub use services::resolve_workbench_motion_policy;
pub use startup::WorkbenchStartupMode;

use services::{
    CursorCwdInputs, LazySettingsSnapshot, NoticeToastItem, compute_active_session_fingerprint,
    compute_workspace_summaries_fingerprint, config_to_toml_table, default_local_home_cwd,
    is_wsl_shell_program, local_target_program, resolve_active_cursor_cwd,
    resolve_effective_row_highlighter, resolve_visual_effects_from_host, sync_relevant_config_hash,
};

use crate::bootstrap::create_builtin_plugins;
use crate::cli::CliLaunchOptions;
use crate::core_settings::{
    CoreKeybindingsCallback, CorePluginsCallback, CoreSettingsSearchCallback, CoreTerminalCallback,
    CoreUpdateCallback, CoreWorkspaceCallback, TerminalAdvancedActionHandler,
    ordered_settings_tabs, resolve_active_settings_tab,
};
use crate::desktop_pane::DesktopPaneView;

use crate::logging_init::LogRuntime;
use crate::oobe::{
    OobeFinishCallback, OobeLaunchConfig, OobeResult, OobeThemeOption, open_oobe_window,
};
use crate::power_monitor::{PowerMonitorGuard, PowerNetEvent};
use crate::session_manager::SessionManager;
use crate::terminal_pane::effects::TerminalVisualEffects;
use crate::terminal_pane::{
    A11yEventCallback, FileHoverCallback, OverlaySyncCallback, PaneA11yEvent, TerminalPaneView,
};
use crate::updater::UpdateManager;
use crate::workspace_hub::{AppSharedContext, WindowSessionEntry, WorkspaceHubState};
use actions::{core_default_keybinding_entries, sync_keybindings};
use close_confirm::CloseConfirmIntent;
use command_guard::{CommandGuardCallback, PendingCommandGuard, SessionCommandLineTracker};
use gpui_kit::{
    AnyElement, AnyWindowHandle, AppContext, BorrowAppContext, Bounds, Context, Entity,
    FocusHandle, Pixels, Size, Subscription, Task, Window, px, size,
};
use mcp_approval::{McpApprovalCallback, PendingMcpApproval};
use observer_bridge::{ObserverLineQueue, SessionObserverBridge};
use parking_lot::RwLock;

use pawsh_config::{
    AppConfig, KeybindingConflict, KeybindingPlatform, KeybindingsConfig, NewSessionWorkingDirMode,
    SidePanelDock, UiDensity,
};
use pawsh_core::{
    BackdropMode, CONTROL_NETWORK_CHANGED, CONTROL_SYSTEM_WAKE, ConnectionState,
    EnvironmentVisualStyle, I18nSnapshot, Locale, NoticeLevel, PaneId, PluginId, RgbColor,
    RowHighlighter, SessionId, SessionNotice, SessionTarget, SystemHighContrast, TabId,
    TerminalSize, ThemeTone, TransportControl, global_i18n,
};
use pawsh_motion::system::detect_os_reduce_motion_cached;
use pawsh_motion::{
    PageTransitionController, PresenceController, PresenceSlot, TransitionDirection,
};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, ObserverInterest, OverlayId, PanelDockRegistry,
    PluginDescriptor, PluginHost, PluginState, SearchOverlayStore, TabDropIndicator,
    TerminalProgressUpdate,
};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::a11y::{A11yBounds, A11yController, A11yNodeId};

use pawsh_ui::window_chrome::{
    gpui_background_appearance, pawsh_window_options, pawsh_window_options_on_display,
};
use pawsh_ui::{
    ActiveCursorContext, ActiveSessionSummary, HostActionSink, MotionPolicy, ResolvedTheme,
    SessionSummary, SystemAccentWatcher, SystemHighContrastWatcher, TabSummary,
    UiExtensionRegistry, WorkspaceRenderView, host_action_sink,
};
use plugin_window::PluginWindowView;

use state::{ActiveSessionNotice, CoreState, WorkspaceTab};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

use window_modes::{QuakeWindowController, SystemTrayController};
use workspace_persistence::{resolve_startup_window_size, unix_epoch_ms};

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
        .any(|(_, wb)| wb.read(cx).quake_controller.visor_active)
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
        .find(|(_, wb)| wb.read(cx).quake_controller.visor_active)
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

pub struct PawshWorkbench {
    pub state: CoreState,
    pub sessions: SessionManager,
    pub plugin_host: PluginHost,
    pub ui_extensions: UiExtensionRegistry,
    pub pane_views: HashMap<PaneId, Entity<TerminalPaneView>>,
    pub desktop_pane_views: HashMap<PaneId, Entity<DesktopPaneView>>,
    pub theme: Arc<ResolvedTheme>,
    pub motion: MotionPolicy,
    pub os_reduce_motion: bool,
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    pub system_high_contrast: SystemHighContrast,
    pub settings_motion: PresenceController,
    pub settings_page_transition: PageTransitionController<String>,
    pub(super) close_confirm_open: bool,
    close_confirm_intent: CloseConfirmIntent,
    close_confirm_remember: bool,
    close_confirm_motion: PresenceController,
    pub(super) command_guard_pending: Option<PendingCommandGuard>,
    command_guard_motion: PresenceController,
    pub(super) mcp_approval_pending: Option<PendingMcpApproval>,
    pub(super) mcp_approval_queue: VecDeque<PendingMcpApproval>,
    mcp_approval_motion: PresenceController,
    mcp_approval_timer_task: Option<Task<()>>,
    mcp_approval_seq: u64,
    plugin_permission_motion: PresenceController,
    #[cfg(feature = "external-plugins")]
    pending_staged_plugin: Option<pawsh_plugin_runtime::StagedPluginPackage>,
    pub(crate) external_drawer: Option<external_ui::ActiveExternalDrawerState>,
    #[cfg(feature = "external-plugins")]
    external_terminal_snapshot: Arc<RwLock<external_ui::ExternalTerminalSessionSnapshot>>,
    pub(super) active_transfer: Option<transfer_modal::ActiveTerminalTransferUi>,
    transfer_modal_motion: PresenceController,
    pub(super) pending_drop_upload: HashMap<SessionId, (Vec<PathBuf>, Instant)>,
    pub(crate) profile_editor: Option<crate::core_settings::CoreProfileEditorState>,
    pub(super) command_line_tracker: SessionCommandLineTracker,
    pub history_service: Arc<pawsh_core::HistoryService>,
    pub(super) history_overlay: Option<history_overlay::HistorySearchOverlayState>,
    history_overlay_motion: PresenceController,
    pub(super) clear_history_confirm_open: bool,
    clear_history_confirm_motion: PresenceController,
    pub(crate) launch_configs_state: Arc<RwLock<launch_configs::LaunchConfigsSharedState>>,
    pub(crate) save_launch_config_modal: Option<launch_configs_modal::SaveLaunchConfigModalState>,
    pub(super) save_launch_config_motion: PresenceController,
    pub(crate) workspace_trust_modal: Option<launch_configs_modal::WorkspaceTrustModalState>,
    pub(super) workspace_trust_motion: PresenceController,
    pub(crate) manage_launch_configs_open: bool,
    pub(super) manage_launch_configs_motion: PresenceController,
    launch_configs_save_task: Option<Task<()>>,
    workspace_trust_save_task: Option<Task<()>>,
    pub(super) quake_controller: QuakeWindowController,
    pub(super) window_alive: Arc<AtomicBool>,
    pub(super) system_tray: SystemTrayController,
    pub(crate) last_window_bounds: Bounds<Pixels>,
    pub(crate) last_viewport_size: Size<Pixels>,
    pub(crate) last_normal_window_size: (u16, u16),
    pub(crate) native_hwnd: Option<isize>,
    pub(super) core_tab_drag_indicator: Option<TabDropIndicator>,
    pub(super) active_tab_drag: Option<window_drag::ActiveTabDragSession>,
    force_closing: bool,
    ephemeral_exec_window: bool,
    pub(super) auto_close_sessions: HashSet<SessionId>,
    popover_slot: PresenceSlot<OverlayId>,
    overlay_slot: PresenceSlot<OverlayId>,
    notice_slot: PresenceSlot<NoticeToastItem>,
    notice_seq: u64,
    initial_reveal_duration: Option<Duration>,
    pub focus_handle: FocusHandle,
    pub a11y: A11yController,
    a11y_window_attached: bool,
    a11y_active_hint: Arc<AtomicBool>,
    pub ime_marked_text: String,
    pub ime_marked_selected_utf16: std::ops::Range<usize>,
    pub workspace_hub: Arc<WorkspaceHubState>,
    pub log_runtime: Arc<LogRuntime>,
    pub updater: Arc<UpdateManager>,
    pub search_overlay_store: Arc<SearchOverlayStore>,
    pub panel_dock_registry: Arc<PanelDockRegistry>,
    session_workers_map: Arc<RwLock<HashMap<SessionId, SessionWorkerHandle>>>,
    settings_snapshot_mirror: Arc<RwLock<LazySettingsSnapshot>>,
    keybindings_snapshot_mirror: Arc<RwLock<(KeybindingsConfig, Vec<KeybindingConflict>)>>,
    cached_keybinding_conflicts: Vec<KeybindingConflict>,
    last_sync_config_hash: Option<u64>,
    last_sync_baseline_config: Option<AppConfig>,
    suppress_config_saved_event: bool,
    active_highlighter: Option<Arc<dyn RowHighlighter>>,
    highlighter_mirror: Arc<RwLock<Option<Arc<dyn RowHighlighter>>>>,
    pub(super) visual_effects: TerminalVisualEffects,
    pub(super) observer_bridge: SessionObserverBridge,
    observer_line_queue: ObserverLineQueue,
    backdrop_blur_cache: backdrop_blur::BackdropBlurCache,
    cached_i18n: Arc<I18nSnapshot>,
    cached_i18n_rev: u64,
    last_drawer_animating: bool,
    last_has_interactive_overlay: bool,
    cached_workspace_summaries_key: Option<u64>,
    cached_tab_summaries: Vec<TabSummary>,
    cached_all_sessions: Vec<ActiveSessionSummary>,
    cached_active_session_key: Option<u64>,
    cached_active_session: Option<SessionSummary>,
    cached_plugin_descriptors: Vec<PluginDescriptor>,
    pub(super) last_seen_shared_rev: u64,
    pub(super) last_seen_locale_rev: u64,
    last_seen_appearance_rev: u64,
    last_seen_titlebar_buttons_rev: u64,
    last_seen_panel_docks_rev: u64,
    last_seen_plugin_config_rev: u64,
    last_seen_config_watch_rev: u64,
    last_seen_tab_transfer_rev: u64,
    last_seen_recent_workspaces_rev: u64,
    #[cfg(feature = "external-plugins")]
    last_seen_external_plugins_rev: u64,
    last_applied_taskbar_progress: Option<TerminalProgressUpdate>,
    pub(super) window_active: bool,
    pub(super) plugin_window_revision: u64,
    pub(super) fg_cmd_poll_notify: Arc<Notify>,
    pub(super) config_recovery: Option<pawsh_config::ConfigRecoveryState>,
    pub(super) config_recovery_busy: bool,
    config_recovery_task: Option<Task<()>>,
    pub(super) config_load_report: pawsh_config::ConfigLoadReport,
    pub(super) unknown_keys_dismissed_sig: Option<String>,
    pub(super) settings_bundle_ui: crate::core_settings::CoreSettingsBundleUiState,
    settings_bundle_task: Option<Task<()>>,
    save_debounce_task: Option<Task<()>>,
    window_size_save_task: Option<Task<()>>,
    window_size_dirty: bool,
    workspace_save_task: Option<Task<()>>,
    recent_workspaces_save_task: Option<Task<()>>,
    recent_workspaces_dirty: bool,
    notice_dismiss_task: Option<Task<()>>,
    profile_refresh_task: Option<Task<()>>,
    focus_probe_task: Option<Task<()>>,
    appearance_probe_task: Option<Task<()>>,
    _appearance_sub: Subscription,
    _activation_sub: Subscription,
    _bounds_sub: Subscription,
    _global_sub: Option<Subscription>,
    _control_pump_task: Task<()>,
    _observer_line_pump_task: Task<()>,
    _observer_interest_task: Task<()>,
    _fg_cmd_poll_task: Task<()>,
    _power_monitor_task: Task<()>,
    _power_monitor_guard: PowerMonitorGuard,
    _system_accent_task: Task<()>,
    _system_accent_watcher: Option<SystemAccentWatcher>,
    _system_high_contrast_task: Task<()>,
    _system_high_contrast_watcher: Option<SystemHighContrastWatcher>,
    _update_watch_task: Option<Task<()>>,
}

impl Drop for PawshWorkbench {
    fn drop(&mut self) {
        self.window_alive.store(false, Ordering::Release);
        self.mcp_approval_timer_task = None;
        self.mcp_approval_pending = None;
        self.mcp_approval_queue.clear();
        if let Some(active) = self.active_transfer.take()
            && let Some(worker) = self.sessions.get(active.session_id)
        {
            let _ = worker.cancel_active_transfer();
        }
        self.pending_drop_upload.clear();
        self.flush_remembered_window_size_sync(None);
        self.flush_recent_workspaces_sync();
        self.observer_bridge.detach_all();
        self.workspace_hub.unregister_window(self.state.window_id);
        self.session_workers_map.write().clear();
        self.search_overlay_store.clear();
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

    fn make_terminal_settings_callback(cx: &Context<Self>) -> CoreTerminalCallback {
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

    fn make_update_settings_callback(cx: &Context<Self>) -> CoreUpdateCallback {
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

    fn make_keybindings_settings_callback(cx: &Context<Self>) -> CoreKeybindingsCallback {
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

    fn make_settings_search_callback(cx: &Context<Self>) -> CoreSettingsSearchCallback {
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

    fn make_plugins_settings_callback(cx: &Context<Self>) -> CorePluginsCallback {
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

    fn make_workspace_settings_callback(cx: &Context<Self>) -> CoreWorkspaceCallback {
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

    fn make_command_guard_callback(cx: &Context<Self>) -> CommandGuardCallback {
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

    fn make_mcp_approval_callback(cx: &Context<Self>) -> McpApprovalCallback {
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

    fn make_external_panel_callback(cx: &Context<Self>) -> external_ui::ExternalPanelCallback {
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
            .plugin_host
            .commands()
            .get(&CommandId::from("split.close_pane"))
            .is_some();
        let core_defaults = core_default_keybinding_entries(split_close, platform);
        self.plugin_host.commands().detect_keybinding_conflicts(
            &self.state.config.keybindings,
            &core_defaults,
            platform,
        )
    }

    /// Re-synchronizes GPUI keybindings from Core defaults + active plugins + `[keybindings]`
    /// overrides and updates the shared [`KeybindingsSnapshotProvider`] mirror (`P0.2`).
    pub(super) fn resync_keybindings(&mut self, cx: &mut Context<Self>) {
        let quake_hotkey = Some(self.state.config.window.quake.hotkey.as_str());
        sync_keybindings(
            self.plugin_host.commands(),
            &self.state.config.keybindings,
            quake_hotkey,
            cx,
        );
        let conflicts = self.current_keybinding_conflicts();
        self.cached_keybinding_conflicts.clone_from(&conflicts);
        let mut guard = self.keybindings_snapshot_mirror.write();
        guard.0 = self.state.config.keybindings.clone();
        guard.1 = conflicts;
    }

    fn make_size_changed_callback(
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
                            wb.plugin_host
                                .dispatch_output_observer_resize(sid, new_size);
                            if wb.ui_extensions.has_bottom_bar() {
                                cx.notify();
                            }
                        }
                    });
                });
            },
        )
    }

    fn make_file_hover_callback(cx: &Context<Self>) -> FileHoverCallback {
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

    fn make_overlay_sync_callback(cx: &Context<Self>) -> OverlaySyncCallback {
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

    fn make_a11y_event_callback(cx: &Context<Self>) -> A11yEventCallback {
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
        self.a11y = ctrl;
        self.a11y_window_attached = false;
        let _ = self.refresh_a11y_active_hint();
        self.sync_root_a11y_focus_scope();
    }

    /// Refreshes the shared atomic active-screen-reader hint used by [`TerminalPaneView`] to
    /// skip all accessibility work on hot output bursts when no screen reader is listening.
    #[inline]
    pub fn refresh_a11y_active_hint(&self) -> bool {
        let active = self.a11y.is_active();
        self.a11y_active_hint.store(active, Ordering::Relaxed);
        active
    }

    /// Synchronizes `FocusScopeId::ROOT` landmarks and active terminal focus in [`Self::a11y`].
    pub(crate) fn sync_root_a11y_focus_scope(&mut self) {
        let active_pane = self.state.active_pane_and_session().map(|(pid, _)| pid);
        let session_label = self.state.active_session_meta().map(|m| m.title.clone());
        a11y::sync_root_focus_scope(
            &mut self.a11y,
            active_pane,
            session_label.as_deref(),
            global_i18n().locale(),
        );
        self.sync_config_recovery_a11y();
        self.sync_unknown_keys_a11y();
    }

    /// Synchronizes the currently active terminal pane's snapshot, cursor, selection, interactive
    /// modes (Vi / Hints / hovered hyperlink), and bounds into [`Self::a11y`] when active.
    ///
    /// Zero overhead when `!self.a11y.is_active()`. Never calls `cx.notify()`.
    pub fn sync_active_terminal_a11y(&mut self, cx: &gpui_kit::App) {
        if !self.refresh_a11y_active_hint() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(pane_entity) = self.pane_views.get(&pane_id) else {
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
        let focused = !self.a11y.focus_manager().is_trapped();
        let node_id = a11y::pane_a11y_node_id(pane_id);
        let _ = self.a11y.sync_terminal(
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
                let initial_focus =
                    a11y::push_paste_confirm_modal_scope(&mut self.a11y, global_i18n().locale());
                if let Some(pane) = self.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |p, cx| {
                        p.set_paste_focused_a11y_node(initial_focus, cx);
                    });
                }
                if self.refresh_a11y_active_hint() {
                    let _ = self.a11y.terminal_mut().announce_paste_confirmation(
                        line_count,
                        char_count,
                        unix_epoch_ms(),
                    );
                    let _ = self.a11y.flush_announcements();
                }
            }
            PaneA11yEvent::PasteConfirmClosed => {
                if let Some(pane) = self.pane_views.get(&pane_id).cloned() {
                    pane.update(cx, |p, cx| {
                        p.set_paste_focused_a11y_node(None, cx);
                    });
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_PASTE_CONFIRM,
                    a11y::A11Y_NODE_PASTE_CONFIRM_DIALOG,
                );
            }
        }
    }

    pub(crate) fn sync_command_guard_a11y_scope_entries(&mut self) {
        if let Some(pending) = &self.command_guard_pending {
            let wants_typed = pending
                .require_typed_confirmation
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            a11y::update_command_guard_modal_entries(
                &mut self.a11y,
                wants_typed,
                pending.blocked,
                pending.can_execute(),
            );
        }
    }

    pub(crate) fn sync_mcp_approval_a11y_scope_entries(&mut self) {
        if let Some(pending) = &self.mcp_approval_pending {
            a11y::update_mcp_approval_modal_entries(
                &mut self.a11y,
                pending.requires_explicit_checkbox,
                pending.can_approve(),
            );
        }
    }

    /// Resolves the [`EnvironmentVisualStyle`] for the active session (if any).
    fn resolve_active_env_style(&self) -> Option<EnvironmentVisualStyle> {
        let meta = self.state.active_session_meta()?;
        self.resolve_env_style_for_session(meta.id, &meta.target)
    }

    fn resolve_env_style_for_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        self.ui_extensions
            .resolve_environment_style_for_session(session_id, target)
            .map(|s| s.clamped())
    }

    #[inline]
    pub(crate) const fn plugin_window_revision(&self) -> u64 {
        self.plugin_window_revision
    }

    #[inline]
    pub(crate) fn bump_plugin_window_revision(&mut self) {
        self.plugin_window_revision = self.plugin_window_revision.wrapping_add(1);
    }

    #[inline]
    pub(super) fn should_poll_foreground_process(&self) -> bool {
        self.state.config.terminal.show_running_command_in_title
            || self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            || self.ui_extensions.has_env_isolation()
            || self.state.has_active_local_progress()
    }

    /// Builds [`ActiveCursorContext`] for the currently focused terminal pane (lock-free).
    fn build_active_cursor_context(&self, cx: &gpui_kit::App) -> Option<ActiveCursorContext> {
        let (pane_id, session_id) = self.state.active_pane_and_session()?;
        let pane_entity = self.pane_views.get(&pane_id)?;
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

    /// Refreshes [`Self::cached_i18n`] only when `global_i18n().revision()` advances
    /// (1 `AtomicU64` compare per frame instead of repeated `ArcSwap::load_full()` calls).
    #[inline]
    pub(crate) fn refresh_i18n_snapshot(&mut self) {
        let rev = global_i18n().revision();
        if rev != self.cached_i18n_rev {
            self.cached_i18n = global_i18n().snapshot();
            self.cached_i18n_rev = rev;
        }
    }

    /// Returns a cloned handle to the up-to-date cached [`I18nSnapshot`].
    #[inline]
    pub(crate) fn i18n_snapshot(&mut self) -> Arc<I18nSnapshot> {
        self.refresh_i18n_snapshot();
        Arc::clone(&self.cached_i18n)
    }

    /// Ensures [`Self::cached_active_session`] matches the current [`CoreState`] without
    /// allocating when unchanged.
    #[inline]
    fn ensure_active_session_cached(&mut self) {
        let key = compute_active_session_fingerprint(&self.state);
        if self.cached_active_session_key != Some(key) {
            self.cached_active_session = self.state.build_active_session_summary();
            self.cached_active_session_key = Some(key);
        }
    }

    /// Ensures [`Self::cached_tab_summaries`] and [`Self::cached_all_sessions`] match the
    /// current [`CoreState`] without allocating when unchanged.
    #[inline]
    fn ensure_workspace_summaries_cached(&mut self) {
        let key = compute_workspace_summaries_fingerprint(&self.state);
        if self.cached_workspace_summaries_key != Some(key) {
            self.cached_tab_summaries = self.state.build_tab_summaries();
            self.cached_all_sessions = self.state.build_all_session_summaries();
            self.cached_workspace_summaries_key = Some(key);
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
        self.a11y.set_locale(resolved);
        self.sync_root_a11y_focus_scope();
        self.sync_update_rollback_a11y();
        self.ui_extensions.refresh_settings_tabs();
        if broadcast_to_window {
            self.broadcast_host_event(&HostEvent::LocaleChanged(resolved), queue, window, cx);
        }
    }

    /// Applies updated OS reduced-motion, system-accent, and high-contrast probe results gathered off the UI thread.
    fn apply_os_probe_updates(
        &mut self,
        next_reduce: bool,
        next_accent: Option<RgbColor>,
        next_high_contrast: SystemHighContrast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reduce_changed = self.os_reduce_motion != next_reduce;
        let accent_changed = self.system_accent != next_accent;
        let hc_changed = self.system_high_contrast != next_high_contrast;
        if !reduce_changed && !accent_changed && !hc_changed {
            return;
        }
        let mut follow = VecDeque::new();
        if reduce_changed {
            self.os_reduce_motion = next_reduce;
        }
        if accent_changed {
            self.system_accent = next_accent;
            self.broadcast_host_event(
                &HostEvent::SystemAccentChanged {
                    accent: next_accent,
                },
                &mut follow,
                window,
                cx,
            );
        }
        if hc_changed {
            self.system_high_contrast = next_high_contrast;
            self.broadcast_host_event(
                &HostEvent::SystemHighContrastChanged {
                    state: next_high_contrast,
                },
                &mut follow,
                window,
                cx,
            );
        }
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Computes the effective chrome layout overrides for this window (defaults for normal
    /// windows; active Quake overrides when `quake_controller.visor_active` is `true`).
    pub(crate) fn current_chrome_layout(&self) -> pawsh_ui::ChromeLayoutState {
        pawsh_ui::ChromeLayoutState::resolve_with_density(
            self.quake_controller.visor_active,
            self.state.tabs.len(),
            self.quake_controller.keep_open_pinned,
            &self.state.config.window.quake,
            self.state.config.ui.ui_density,
        )
    }

    /// Lightweight input-path variant of [`Self::with_render_view`] that skips allocating
    /// `plugin_descriptors`, `active_env_style`, and (whenever no overlay/popover/settings modal
    /// is open) `tabs`, `all_sessions`, and `active_settings_tab`, while borrowing cached
    /// `i18n` and `active_session` summaries with zero per-keystroke clones.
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
            && self.state.active_popover.is_none();
        if !fast_terminal_path {
            self.ensure_workspace_summaries_cached();
        }
        let active_cursor = include_cursor
            .then(|| self.build_active_cursor_context(cx))
            .flatten();
        let active_settings_tab = (!fast_terminal_path)
            .then(|| {
                resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
            })
            .map(str::to_string);
        let tabs: &[TabSummary] = if fast_terminal_path {
            &[]
        } else {
            &self.cached_tab_summaries
        };
        let all_sessions: &[ActiveSessionSummary] = if fast_terminal_path {
            &[]
        } else {
            &self.cached_all_sessions
        };

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: &self.cached_i18n,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: self.cached_active_session.as_ref(),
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
            reduce_motion: cx.reduce_motion(),
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.cached_plugin_descriptors,
            services: self.plugin_host.services(),
        };

        f(&mut self.ui_extensions, &view, window, cx)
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
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: &self.cached_i18n,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs: &self.cached_tab_summaries,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: self.cached_active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: active_env_style.as_ref(),
            all_sessions: &self.cached_all_sessions,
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
            plugin_descriptors: &self.cached_plugin_descriptors,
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
        cx: &gpui_kit::App,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let fresh_i18n =
            (global_i18n().revision() != self.cached_i18n_rev).then(|| global_i18n().snapshot());
        let i18n_ref: &Arc<I18nSnapshot> = fresh_i18n.as_ref().unwrap_or(&self.cached_i18n);
        let tabs = self.state.build_tab_summaries();
        let active_session = self.state.build_active_session_summary();
        let all_sessions = self.state.build_all_session_summaries();
        let active_env_style = self.resolve_active_env_style();
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n: i18n_ref,
            system_tone: self.system_tone,
            system_accent: self.system_accent,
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
            reduce_motion: cx.reduce_motion(),
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.cached_plugin_descriptors,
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
    /// `system_tone`, `system_accent`, and `os_reduce_motion`), syncs GPUI global motion state,
    /// updates the OS window backdrop, and pushes the new appearance to every isolated
    /// `TerminalPaneView`.
    pub fn refresh_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.os_reduce_motion = detect_os_reduce_motion_cached();
        let ui_scale = pawsh_ui::UiScale::new(self.state.config.ui.resolved_ui_scale());
        ui_scale.apply_to_window(window);
        self.theme = Arc::new(
            self.ui_extensions
                .resolve_appearance_for_system(
                    self.system_tone,
                    self.system_accent,
                    self.system_high_contrast,
                )
                .with_ui_preferences(
                    ui_scale.factor(),
                    self.state.config.ui.ui_density.is_compact(),
                ),
        );
        self.motion = resolve_workbench_motion_policy(
            &self.ui_extensions,
            self.os_reduce_motion,
            self.state.config.ui.reduce_motion,
        );
        cx.set_global(self.motion);
        cx.set_reduce_motion(self.motion.effective_reduced_motion);
        self.settings_motion.sync_overlay_policy(&self.motion);
        self.close_confirm_motion.sync_overlay_policy(&self.motion);
        let backdrop_tier = pawsh_ui::BackdropQualityTier::from_policy(
            &self.motion,
            self.theme.palette.high_contrast,
        );
        if self.theme.palette.high_contrast {
            pawsh_ui::apply_opaque_surface(window);
        } else {
            self.ui_extensions.apply_window_surface_with_tier(
                window,
                self.theme.palette.is_light,
                backdrop_tier,
            );
        }
        pawsh_ui::sync_gpui_kit_theme(&self.theme, Some(self.motion), cx);
        pawsh_ui::sync_root_backdrop_deferred(
            self.theme.palette.high_contrast
                || self.theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            self.theme.window_bg,
            window,
            cx,
        );
        self.visual_effects = resolve_visual_effects_from_host(&self.plugin_host);
        self.push_appearance_to_all_panes(cx);
        self.bump_plugin_window_revision();
        cx.notify();
    }

    /// Re-reads wallpaper & visual shader descriptors from `pawsh.window_effects` and pushes
    /// updates to every open terminal pane (no-op when unchanged).
    pub(super) fn refresh_visual_effects(&mut self, cx: &mut Context<Self>) {
        let next = resolve_visual_effects_from_host(&self.plugin_host);
        if self.visual_effects != next {
            self.visual_effects = next;
            self.push_appearance_to_all_panes(cx);
            cx.notify();
        }
    }

    /// Synchronizes [`SessionObserverBridge`] subscriptions across all open sessions after live
    /// plugin toggles or dynamic observer interest changes so enabling/disabling `pawsh.triggers`,
    /// `pawsh.recorder`, or `pawsh.ai` attaches/detaches `LINE` and `RAW_OUTPUT` independently
    /// with zero restart.
    pub(super) fn sync_all_session_observers(&mut self) {
        let hook_only = self.plugin_host.wants_line_output()
            && !self
                .plugin_host
                .output_observers()
                .has_interest(ObserverInterest::LINE);
        self.observer_bridge.set_hook_line_subscribers(hook_only);
        let pairs: Vec<(SessionId, Option<PaneId>, SessionWorkerHandle)> = self
            .state
            .tabs
            .iter()
            .flat_map(WorkspaceTab::terminal_leaves)
            .filter_map(|(pid, sid)| {
                self.sessions
                    .get(sid)
                    .cloned()
                    .map(|worker| (sid, Some(pid), worker))
            })
            .collect();
        self.observer_bridge
            .sync_sessions(pairs.iter().map(|(sid, pid, w)| (*sid, *pid, w)));
    }

    /// Drains pending completed output lines from [`ObserverLineQueue`] and dispatches them
    /// through `PluginHost::dispatch_line_output` (`pawsh.triggers`, `pawsh.recorder`, `pawsh.ai`).
    pub(super) fn drain_observer_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.observer_line_queue.drain_up_to(128);
        if batch.is_empty() {
            return;
        }
        let mut actions = Vec::new();
        for mut item in batch {
            item.event.in_alt_screen = item
                .pane_id
                .and_then(|pid| self.pane_views.get(&pid).cloned())
                .or_else(|| self.find_pane_entity_by_session(item.event.session_id))
                .is_some_and(|pane| pane.read(cx).in_alt_screen());
            actions.extend(self.plugin_host.dispatch_line_output(&item.event));
        }
        if !actions.is_empty() {
            self.dispatch_host_actions(actions, window, cx);
        }
    }

    /// Applies cross-window motion & appearance config changes published via [`AppSharedContext`]
    /// from a sibling window without triggering an echo loop.
    #[allow(
        clippy::too_many_arguments,
        reason = "cross-window appearance sync passes each independent shared context field"
    )]
    fn apply_cross_window_appearance_sync(
        &mut self,
        shared_motion: Option<MotionPolicy>,
        shared_ui_reduce: Option<bool>,
        shared_ui_scale: f32,
        shared_ui_density: UiDensity,
        shared_system_accent: Option<RgbColor>,
        shared_system_high_contrast: SystemHighContrast,
        shared_configs: Vec<(String, toml::Value)>,
        cx: &mut Context<Self>,
    ) {
        self.state.config.ui.reduce_motion = shared_ui_reduce;
        let ui_scale = pawsh_config::UiSettings::clamp_ui_scale(shared_ui_scale);
        self.state.config.ui.ui_scale = ui_scale;
        self.state.config.ui.ui_density = shared_ui_density;
        for (pid, cfg) in shared_configs {
            self.state.config.plugins.set_raw(&pid, cfg.clone());
            self.plugin_host
                .notify_config_changed(&PluginId::new(pid), &cfg);
        }
        if shared_system_accent.is_some() && self.system_accent != shared_system_accent {
            self.system_accent = shared_system_accent;
            let _ = self
                .plugin_host
                .dispatch_host_event(&HostEvent::SystemAccentChanged {
                    accent: self.system_accent,
                });
        }
        if self.system_high_contrast != shared_system_high_contrast {
            self.system_high_contrast = shared_system_high_contrast;
            let _ = self
                .plugin_host
                .dispatch_host_event(&HostEvent::SystemHighContrastChanged {
                    state: self.system_high_contrast,
                });
        }
        self.os_reduce_motion = detect_os_reduce_motion_cached();
        self.theme = Arc::new(
            self.ui_extensions
                .resolve_appearance_for_system(
                    self.system_tone,
                    self.system_accent,
                    self.system_high_contrast,
                )
                .with_ui_preferences(ui_scale, shared_ui_density.is_compact()),
        );
        let resolved_motion = resolve_workbench_motion_policy(
            &self.ui_extensions,
            self.os_reduce_motion,
            self.state.config.ui.reduce_motion,
        );
        self.motion = shared_motion.unwrap_or(resolved_motion);
        cx.set_global(self.motion);
        cx.set_reduce_motion(self.motion.effective_reduced_motion);
        pawsh_ui::sync_gpui_kit_theme(&self.theme, Some(self.motion), cx);
        self.settings_motion.sync_overlay_policy(&self.motion);
        self.close_confirm_motion.sync_overlay_policy(&self.motion);
        self.visual_effects = resolve_visual_effects_from_host(&self.plugin_host);
        self.push_appearance_to_all_panes(cx);
    }

    /// Ensures `PawshWorkbench::focus_handle` owns GPUI window focus whenever no
    /// `gpui-component` dialog/sheet overlay is active, so root `on_key_down` and
    /// `EntityInputHandler` (text & IME commits) never drop input after clicking child controls
    /// (e.g. hot-enabling plugins in Preferences -> Plugins and immediately typing in settings).
    pub(crate) fn ensure_workbench_focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        if self.focus_handle.is_focused(window) {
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
            self.focus_handle.focus(window, cx);
        }
    }

    /// Updates the active Z4 popover and drives its [`PresenceSlot`] enter/exit animation.
    pub(crate) fn set_active_popover(&mut self, next: Option<OverlayId>, cx: &mut Context<Self>) {
        if next
            .as_ref()
            .is_none_or(|id| id.as_str() != titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.state.popover_working_dir = state::PopoverWorkingDirSelection::Default;
        }
        self.state.active_popover.clone_from(&next);
        let now = cx.background_executor().now();
        self.popover_slot.set_target(next, now, &self.motion);
        self.sync_pane_scroll_suppression(cx);
    }

    /// Updates the active Z5 modal overlay and drives its [`PresenceSlot`] enter/exit animation.
    pub(crate) fn set_active_overlay(&mut self, next: Option<OverlayId>, cx: &mut Context<Self>) {
        let prev = self.state.active_overlay.clone();
        self.state.active_overlay.clone_from(&next);
        let now = cx.background_executor().now();
        self.overlay_slot
            .set_target(next.clone(), now, &self.motion);
        match (prev, next) {
            (None, Some(id)) => {
                a11y::push_plugin_overlay_modal_scope(
                    &mut self.a11y,
                    id.as_str(),
                    global_i18n().locale(),
                );
            }
            (Some(_), None) => {
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_PLUGIN_OVERLAY,
                    a11y::A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                );
            }
            (Some(old), Some(new_id)) if old != new_id => {
                a11y::update_plugin_overlay_dialog_label(&mut self.a11y, new_id.as_str());
            }
            _ => {}
        }
        self.sync_pane_scroll_suppression(cx);
    }

    /// Opens or closes the Preferences modal cleanly via [`PresenceController`].
    pub(crate) fn set_settings_open(&mut self, open: bool, cx: &mut Context<Self>) {
        let was_open = self.state.settings_open;
        self.state.settings_open = open;
        let now = cx.background_executor().now();
        self.settings_motion.sync_overlay_policy(&self.motion);
        self.settings_motion.set_open_at(open, now);
        if open {
            self.set_active_popover(None, cx);
            self.set_active_overlay(None, cx);
            if !was_open {
                a11y::push_settings_modal_scope(&mut self.a11y, global_i18n().locale());
            }
            let effective =
                resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                    .to_string();
            self.settings_page_transition.snap_to(effective);
        } else {
            self.close_profile_appearance_editor(cx);
            self.state.settings_search_ui.reset_on_close();
            self.state.terminal_ui.clear_input_focus();
            self.state.plugins_ui.clear_input_focus();
            self.state.workspace_ui.clear_input_focus();
            if was_open {
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_SETTINGS,
                    a11y::A11Y_NODE_SETTINGS_DIALOG,
                );
            }
            self.sync_pane_scroll_suppression(cx);
        }
    }

    /// Navigates Preferences to `slug`, opening the modal if closed or playing a directional
    /// vertical [`PageTransitionController`] transition when already open.
    pub(crate) fn open_settings_tab(&mut self, slug: String, cx: &mut Context<Self>) {
        if self.state.settings_open {
            self.state.settings_search_ui.clear_input_focus();
            self.state.settings_search_ui.showing_results = false;
            self.state.settings_search_ui.highlighted_target = None;
            self.state
                .settings_search_ui
                .pending_anchor_scroll
                .set(false);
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
        let resolved_next = resolve_active_settings_tab(&slug, &self.ui_extensions).to_string();
        self.state.active_settings_tab = slug;
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
        self.state.workspace_ui.clear_input_focus();
        self.set_active_popover(None, cx);
        self.set_active_overlay(None, cx);

        let now = cx.background_executor().now();
        if was_open {
            let order = ordered_settings_tabs(&self.ui_extensions);
            let from_idx = order
                .iter()
                .position(|&s| s == self.settings_page_transition.current().as_str())
                .unwrap_or(0);
            let to_idx = order
                .iter()
                .position(|&s| s == resolved_next.as_str())
                .unwrap_or(0);
            let dir = TransitionDirection::from_indices(from_idx, to_idx);
            self.settings_page_transition
                .transition_to(resolved_next, dir, &self.motion, now);
        } else {
            self.state.settings_open = true;
            a11y::push_settings_modal_scope(&mut self.a11y, global_i18n().locale());
            self.settings_motion.sync_overlay_policy(&self.motion);
            self.settings_motion.set_open_at(true, now);
            self.settings_page_transition.snap_to(resolved_next);
        }
        self.sync_pane_scroll_suppression(cx);
    }

    /// Dismisses the active session notice toast smoothly via [`PresenceSlot`].
    pub(crate) fn dismiss_active_notice(&mut self, cx: &mut Context<Self>) {
        self.state.active_notice = None;
        self.notice_dismiss_task = None;
        let now = cx.background_executor().now();
        self.notice_slot.set_target(None, now, &self.motion);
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
        self.bump_shared_appearance_revision(cx);
    }

    /// Applies a live OS High Contrast state update across domain/UI plugins, theme tokens,
    /// terminal panes, window surfaces, and sibling windows.
    fn handle_system_high_contrast_changed(
        &mut self,
        next_hc: SystemHighContrast,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.system_high_contrast == next_hc {
            return;
        }
        self.system_high_contrast = next_hc;
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::SystemHighContrastChanged { state: next_hc },
            &mut follow,
            window,
            cx,
        );
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Refreshes the active custom [`RowHighlighter`] and pushes it to all open terminal panes.
    pub fn refresh_highlighter(&mut self, cx: &mut Context<Self>) {
        self.active_highlighter =
            resolve_effective_row_highlighter(&self.ui_extensions, &self.plugin_host);
        self.highlighter_mirror
            .write()
            .clone_from(&self.active_highlighter);
        let hl = self.active_highlighter.clone();
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_highlighter(hl.clone(), cx);
            });
        }
        cx.notify();
    }

    /// Re-evaluates [`EnvironmentVisualStyle`] and per-pane appearance across all open panes
    /// and titlebar chrome (ensuring env-isolation auto-theme / background tint toggles and
    /// plugin hot-disable immediately apply or revert cleanly).
    pub fn refresh_environment_styles(&mut self, cx: &mut Context<Self>) {
        let motion = self.motion;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                let target = self.state.sessions.get(&sid).map(|m| m.target.clone());
                if let Some(target) = target {
                    let resolved = self.resolve_pane_appearance(sid, &target);
                    if let Some(pane) = self.pane_views.get(&pid) {
                        pane.update(cx, |pane, cx| {
                            pane.set_env_style(resolved.env_style, cx);
                            pane.update_appearance(
                                resolved.theme,
                                motion,
                                resolved.terminal_settings,
                                bold_as_bright,
                                cx,
                            );
                            pane.set_visual_effects(resolved.visual_effects, cx);
                        });
                    }
                }
            }
        }
        self.sync_workspace_hub();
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
        self.workspace_hub.sync_window(window_id, entries);
        self.workspace_hub.sync_window_metadata(
            window_id,
            self.state.active_window_title(),
            self.state.tabs.len(),
        );
        self.sync_external_terminal_bridge_snapshot();
    }

    /// Refreshes the zero-allocation per-frame snapshot of registered plugin descriptors
    /// whenever plugin activation/deactivation state changes.
    pub(crate) fn refresh_plugin_descriptors_cache(&mut self) {
        self.cached_plugin_descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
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
        self.plugin_host
            .commands()
            .get(&CommandId::new("search.open"))
            .is_some()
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
        if !self.ui_extensions.is_active(&plugin_id) {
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
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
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
        if !self.ui_extensions.is_active(&plugin_id) {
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
        let bg_appearance = gpui_background_appearance(self.theme.surface_style.backdrop_mode);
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

        let mut launch = OobeLaunchConfig::from_app_config(&self.state.config, self.system_tone);
        if launch.system_accent.is_none() {
            launch.system_accent = self.system_accent;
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
                    self.plugin_host.notify_config_changed(&plugin_id, &raw);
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
        if self.system_tray.in_tray {
            self.system_tray.restore_from_tray(window);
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
        let bg_appearance = gpui_background_appearance(self.theme.surface_style.backdrop_mode);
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
        self.notice_seq = self.notice_seq.saturating_add(1);
        let toast_item = NoticeToastItem {
            seq: self.notice_seq,
            message: notice.message.clone(),
            level: notice.level,
        };
        self.state.active_notice = Some(ActiveSessionNotice {
            session_id,
            notice,
            expires_at,
        });
        let now = cx.background_executor().now();
        self.notice_slot
            .set_target(Some(toast_item), now, &self.motion);
        self.notice_dismiss_task = Some(cx.spawn(async move |this, cx| {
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

    /// Synchronizes persisted `[profile_appearances]` from `config` onto discovered
    /// `LocalTerminalProfile` entries so both Preferences badges and newly launched local tabs
    /// reflect live overrides.
    pub(crate) fn sync_local_profile_appearances(&mut self) {
        for profile in &mut self.state.local_profiles.profiles {
            profile.appearance = self
                .state
                .config
                .profile_appearances
                .get(&profile.id)
                .cloned();
        }
    }

    /// Resolves the effective per-pane theme, terminal typography/cursor settings, visual
    /// effects, and environment style for `(session_id, target)`.
    pub(crate) fn resolve_pane_appearance(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> pane_appearance::ResolvedPaneAppearance {
        let env_style = self.resolve_env_style_for_session(session_id, target);
        pane_appearance::resolve_pane_appearance_bundle(
            &self.theme,
            &self.state.config.terminal,
            &self.visual_effects,
            &self.state.config.profile_appearances,
            self.plugin_host.services(),
            target,
            env_style,
        )
    }

    /// Opens the centered Z5 Local Terminal Profile Appearance editor dialog for `profile_id`.
    pub fn open_profile_appearance_editor(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let Some(profile) = self
            .state
            .local_profiles
            .profiles
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(profile_id))
            .cloned()
        else {
            return;
        };
        let overrides = self
            .state
            .config
            .profile_appearances
            .get(&profile.id)
            .cloned();
        let editor = crate::core_settings::CoreProfileEditorState::from_profile(
            &profile,
            overrides.as_ref(),
        );
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        let i18n = self.i18n_snapshot();
        let title = i18n.fmt(crate::i18n::AppSettingsKey::profile_appearance_title(
            editor.profile_name.as_str(),
        ));
        let cancel_label = i18n.msg(crate::i18n::AppSettingsKey::ProfileAppearanceCancel);
        let save_label = i18n.msg(crate::i18n::AppSettingsKey::ProfileAppearanceSave);
        a11y::push_profile_editor_modal_scope(
            &mut self.a11y,
            title.as_str(),
            cancel_label.as_str(),
            save_label.as_str(),
            i18n.locale(),
        );
        self.profile_editor = Some(editor);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Closes the Local Terminal Profile Appearance editor dialog without saving.
    pub fn close_profile_appearance_editor(&mut self, cx: &mut Context<Self>) {
        if self.profile_editor.take().is_some() {
            a11y::pop_modal_scope_with_nodes(
                &mut self.a11y,
                a11y::FOCUS_SCOPE_PROFILE_EDITOR,
                a11y::A11Y_NODE_PROFILE_EDITOR_DIALOG,
            );
            self.sync_pane_scroll_suppression(cx);
            cx.notify();
        }
    }

    /// Handles actions emitted by the Local Terminal Profile Appearance editor dialog.
    pub fn handle_profile_editor_action(
        &mut self,
        action: crate::core_settings::CoreProfileEditorAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::core_settings::CoreProfileEditorAction;
        match action {
            CoreProfileEditorAction::Cancel => {
                self.close_profile_appearance_editor(cx);
            }
            CoreProfileEditorAction::Save => {
                if let Some(editor) = self.profile_editor.take() {
                    let overrides = editor.appearance.to_overrides();
                    self.state
                        .config
                        .profile_appearances
                        .set(editor.profile_id, overrides);
                    self.sync_local_profile_appearances();
                    a11y::pop_modal_scope_with_nodes(
                        &mut self.a11y,
                        a11y::FOCUS_SCOPE_PROFILE_EDITOR,
                        a11y::A11Y_NODE_PROFILE_EDITOR_DIALOG,
                    );
                    self.sync_pane_scroll_suppression(cx);
                    self.push_appearance_to_all_panes(cx);
                    self.schedule_debounced_save(cx);
                    cx.notify();
                }
            }
            CoreProfileEditorAction::SetBackgroundImagePath(path) => {
                if let Some(editor) = self.profile_editor.as_mut() {
                    editor.appearance.background_image.set_text(path);
                    cx.notify();
                }
            }
            CoreProfileEditorAction::Appearance(app_action) => {
                let mut open_picker = false;
                if let Some(editor) = self.profile_editor.as_mut() {
                    match &app_action {
                        pawsh_ui::AppearanceEditorAction::FocusField(field) => {
                            editor.focused_field = Some(*field);
                        }
                        pawsh_ui::AppearanceEditorAction::SetFieldSelection {
                            field,
                            anchor,
                            cursor,
                        } => {
                            editor.focused_field = Some(*field);
                            let _ = editor
                                .appearance
                                .apply_action(&app_action, &self.state.config.terminal);
                            let _ = (anchor, cursor);
                        }
                        _ => {
                            open_picker = editor
                                .appearance
                                .apply_action(&app_action, &self.state.config.terminal);
                        }
                    }
                }
                if open_picker {
                    let prompt = pawsh_ui::I18nUiExt::msg_shared(
                        self.i18n_snapshot().as_ref(),
                        crate::i18n::AppSettingsKey::ProfileAppearanceBgPickerPrompt,
                    );
                    let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some(prompt),
                    });
                    let win_handle = window.window_handle();
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await
                            && let Some(path) = paths.into_iter().next()
                        {
                            let chosen = path.to_string_lossy().into_owned();
                            let _ = win_handle.update(cx, |_, window, cx| {
                                let _ = this.update(cx, |wb, cx| {
                                    wb.handle_profile_editor_action(
                                        CoreProfileEditorAction::SetBackgroundImagePath(chosen),
                                        window,
                                        cx,
                                    );
                                    window.activate_window();
                                });
                            });
                        }
                    })
                    .detach();
                }
                cx.notify();
            }
        }
    }

    pub fn push_appearance_to_all_panes(&mut self, cx: &mut Context<Self>) {
        let global_theme = Arc::clone(&self.theme);
        let motion = self.motion;
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let mut pane_sessions: HashMap<PaneId, SessionId> = HashMap::new();
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                pane_sessions.insert(pid, sid);
            }
        }
        for (&pid, pane) in &self.pane_views {
            let sid = pane_sessions
                .get(&pid)
                .copied()
                .unwrap_or_else(|| pane.read(cx).session_id());
            if let Some(target) = self.state.sessions.get(&sid).map(|m| m.target.clone()) {
                let resolved = self.resolve_pane_appearance(sid, &target);
                pane.update(cx, |pane, cx| {
                    pane.set_env_style(resolved.env_style, cx);
                    pane.update_appearance(
                        resolved.theme,
                        motion,
                        resolved.terminal_settings,
                        bold_as_bright,
                        cx,
                    );
                    pane.set_visual_effects(resolved.visual_effects, cx);
                });
            } else {
                let term = self.state.config.terminal.clone();
                let visual_effects = self.visual_effects.clone();
                pane.update(cx, |pane, cx| {
                    pane.update_appearance(
                        Arc::clone(&global_theme),
                        motion,
                        term,
                        bold_as_bright,
                        cx,
                    );
                    pane.set_visual_effects(visual_effects, cx);
                });
            }
        }
        for pane in self.desktop_pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_appearance(Arc::clone(&global_theme), motion, cx);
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

    pub fn set_ui_scale(&mut self, scale: f32, window: &mut Window, cx: &mut Context<Self>) {
        let next = pawsh_config::UiSettings::clamp_ui_scale(scale);
        if (self.state.config.ui.resolved_ui_scale() - next).abs() > 0.001 {
            self.state.config.ui.ui_scale = next;
            self.refresh_appearance(window, cx);
            self.bump_shared_appearance_revision(cx);
            self.schedule_debounced_save(cx);
        }
    }

    pub fn adjust_ui_scale(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.state.config.ui.resolved_ui_scale() + delta;
        self.set_ui_scale(next, window, cx);
    }

    pub fn set_ui_density(
        &mut self,
        density: UiDensity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.config.ui.ui_density != density {
            self.state.config.ui.ui_density = density;
            self.refresh_appearance(window, cx);
            self.bump_shared_appearance_revision(cx);
            self.schedule_debounced_save(cx);
        }
    }

    pub fn toggle_ui_density(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = if self.state.config.ui.ui_density.is_compact() {
            UiDensity::Comfortable
        } else {
            UiDensity::Compact
        };
        self.set_ui_density(next, window, cx);
    }

    /// Synchronizes dynamic Command Palette panel-dock actions with currently active dockable
    /// side-panel plugins and the active UI locale.
    pub(crate) fn sync_panel_dock_commands(&mut self) {
        let i18n = self.i18n_snapshot();
        actions::sync_panel_dock_commands(
            self.plugin_host.commands_mut(),
            self.ui_extensions.dockable_side_panels(),
            &i18n,
        );
    }

    /// Updates a plugin's side-panel dock side (`Left` or `Right`), syncs the lock-free
    /// [`PanelDockRegistry`] + sibling windows, persists atomically off the UI thread, and
    /// immediately refreshes layout.
    pub(crate) fn set_plugin_panel_dock(
        &mut self,
        plugin_id: &str,
        dock: SidePanelDock,
        cx: &mut Context<Self>,
    ) {
        if !self.state.config.ui.set_plugin_panel_dock(plugin_id, dock) {
            return;
        }
        self.panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.publish_panel_docks_to_siblings(cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    /// Toggles `plugin_id`'s side panel between `Left` and `Right` based on its effective dock.
    pub(crate) fn toggle_plugin_panel_dock(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        let default_dock = self
            .ui_extensions
            .dockable_side_panels()
            .iter()
            .find(|d| d.plugin_id.as_str() == plugin_id)
            .map_or(SidePanelDock::Left, |d| d.default_dock);
        let current = self
            .state
            .config
            .ui
            .effective_panel_dock(plugin_id, default_dock);
        self.set_plugin_panel_dock(plugin_id, current.toggled(), cx);
    }

    /// Clears all custom per-plugin side-panel dock overrides back to plugin defaults.
    pub(crate) fn reset_plugin_panel_docks(&mut self, cx: &mut Context<Self>) {
        if !self.state.config.ui.reset_plugin_panel_docks() {
            return;
        }
        self.panel_dock_registry
            .sync_from(&self.state.config.ui.plugin_panel_docks);
        self.publish_panel_docks_to_siblings(cx);
        self.schedule_debounced_save(cx);
        cx.notify();
    }

    pub(crate) fn publish_panel_docks_to_siblings(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.last_seen_panel_docks_rev;
            let mut next_shared_rev = self.last_seen_shared_rev;
            let docks = self.state.config.ui.plugin_panel_docks.clone();
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.publish_plugin_panel_docks(&docks);
                next_rev = shared.panel_docks_revision;
                next_shared_rev = shared.revision;
            });
            self.last_seen_panel_docks_rev = next_rev;
            self.last_seen_shared_rev = next_shared_rev;
        }
    }

    pub fn schedule_debounced_save(&mut self, cx: &mut Context<Self>) {
        self.window_size_save_task = None;
        self.window_size_dirty = false;
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();

        // Update thread-safe SettingsSnapshotProvider mirror for `pawsh.cloud_sync`.
        // Skip full AppConfig -> toml::Table serialization whenever cloud sync is not subscribed.
        let wants_config_saved = !self.suppress_config_saved_event
            && self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_CONFIG_SAVED);
        if wants_config_saved {
            let baseline_hash = if let Some(h) = self.last_sync_config_hash {
                h
            } else {
                let h = self.last_sync_baseline_config.take().map_or(0, |baseline| {
                    sync_relevant_config_hash(&config_to_toml_table(&baseline))
                });
                self.last_sync_config_hash = Some(h);
                h
            };
            let next_table = config_to_toml_table(&config);
            let next_sync_hash = sync_relevant_config_hash(&next_table);
            let next_rev = self
                .settings_snapshot_mirror
                .write()
                .update_with_table(config.clone(), next_table);
            if next_sync_hash != baseline_hash {
                self.last_sync_config_hash = Some(next_sync_hash);
                let _ = self
                    .plugin_host
                    .dispatch_host_event(&HostEvent::ConfigSaved { revision: next_rev });
            }
        } else {
            let _ = self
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
        self.save_debounce_task = Some(task);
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
