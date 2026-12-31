//! Cohesive sub-state structs decomposing [`super::PawshWorkbench`]'s runtime state into five
//! focused domains:
//!
//! - [`SessionsState`]: live terminal/desktop pane views, [`SessionManager`], worker maps,
//!   prompt/command-line tracking, file transfers, row highlighters, and output observers.
//! - [`LayoutState`]: window focus/IME state, window geometry, tab/split drag state, and
//!   docked side-panel layout coordination.
//! - [`ChromeState`]: resolved theme, motion policy, OS appearance signals, cached i18n,
//!   Quake visor & tray controllers, banners, toasts, and cached render summaries.
//! - [`OverlayState`]: active modals, popovers, editors, motion presence controllers, search
//!   overlay store, and accessibility focus controller.
//! - [`ServicesState`]: plugin host, UI extensions, history/launch-config/update/logging
//!   services, cross-window sync cursors, and background tasks/watchers/subscriptions.

use super::backdrop_blur;
use super::close_confirm::CloseConfirmIntent;
use super::command_guard::{PendingCommandGuard, SessionCommandLineTracker};
use super::external_ui;
use super::history_overlay;
use super::launch_configs;
use super::launch_configs_modal;
use super::mcp_approval::PendingMcpApproval;
use super::observer_bridge::{ObserverLineQueue, SessionObserverBridge};
use super::services::{LazySettingsSnapshot, NoticeToastItem};
use super::transfer_modal;
use super::window_drag;
use super::window_modes::{QuakeWindowController, SystemTrayController};
use crate::desktop_pane::DesktopPaneView;
use crate::logging_init::LogRuntime;
use crate::power_monitor::PowerMonitorGuard;
use crate::session_manager::SessionManager;
use crate::terminal_pane::TerminalPaneView;
use crate::terminal_pane::effects::TerminalVisualEffects;
use crate::updater::UpdateManager;
use crate::workspace_hub::WorkspaceHubState;
use gpui_kit::{Bounds, Entity, FocusHandle, Pixels, Size, Subscription, Task};
use parking_lot::RwLock;
use pawsh_config::{AppConfig, KeybindingConflict, KeybindingsConfig};
use pawsh_core::{
    I18nSnapshot, PaneId, RgbColor, RowHighlighter, SessionId, SystemHighContrast, ThemeTone,
};
use pawsh_motion::{PageTransitionController, PresenceController, PresenceSlot};
use pawsh_plugin_api::{
    OverlayId, PanelDockRegistry, PluginDescriptor, PluginHost, SearchOverlayStore,
    TabDropIndicator, TerminalProgressUpdate,
};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::a11y::A11yController;
use pawsh_ui::{
    ActiveSessionSummary, MotionPolicy, ResolvedTheme, SessionSummary, SystemAccentWatcher,
    SystemHighContrastWatcher, TabSummary, UiExtensionRegistry,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Live terminal & desktop pane views, session workers, prompt tracking, file transfers,
/// row highlighters, and session output observer bridges.
pub struct SessionsState {
    pub manager: SessionManager,
    pub pane_views: HashMap<PaneId, Entity<TerminalPaneView>>,
    pub desktop_pane_views: HashMap<PaneId, Entity<DesktopPaneView>>,
    pub(super) workers_map: Arc<RwLock<HashMap<SessionId, SessionWorkerHandle>>>,
    pub(super) command_line_tracker: SessionCommandLineTracker,
    pub(super) active_transfer: Option<transfer_modal::ActiveTerminalTransferUi>,
    pub(super) pending_drop_upload: HashMap<SessionId, (Vec<PathBuf>, Instant)>,
    pub(super) auto_close_sessions: HashSet<SessionId>,
    pub(super) active_highlighter: Option<Arc<dyn RowHighlighter>>,
    pub(super) highlighter_mirror: Arc<RwLock<Option<Arc<dyn RowHighlighter>>>>,
    pub(super) observer_bridge: SessionObserverBridge,
    pub(super) observer_line_queue: ObserverLineQueue,
    #[cfg(feature = "external-plugins")]
    pub(super) external_terminal_snapshot:
        Arc<RwLock<external_ui::ExternalTerminalSessionSnapshot>>,
}

/// Window focus/IME composition state, window/viewport geometry tracking, tab drag sessions,
/// and docked side-panel layout coordination.
pub struct LayoutState {
    pub focus_handle: FocusHandle,
    pub ime_marked_text: String,
    pub ime_marked_selected_utf16: std::ops::Range<usize>,
    pub(crate) last_window_bounds: Bounds<Pixels>,
    pub(crate) last_viewport_size: Size<Pixels>,
    pub(crate) last_normal_window_size: (u16, u16),
    pub(super) window_size_dirty: bool,
    pub(super) core_tab_drag_indicator: Option<TabDropIndicator>,
    pub(super) active_tab_drag: Option<window_drag::ActiveTabDragSession>,
    pub(super) split_drop_preview: Option<window_drag::SplitDropPreview>,
    pub(super) split_drop_motion: window_drag::SplitPreviewMotion,
    pub panel_dock_registry: Arc<PanelDockRegistry>,
    pub(super) last_drawer_animating: bool,
    pub(crate) plugin_blocks_terminal_ime: bool,
    /// Last terminal pane observed with active terminal-area IME focus (used for edge-triggered
    /// auto-switch to English/ASCII IME without overriding manual CJK switches within the same pane).
    pub(crate) last_terminal_ime_focus: Option<PaneId>,
    #[cfg(test)]
    pub(crate) test_ime_switch_count: usize,
}

/// Visual chrome, theme & motion policy, OS appearance signals, cached i18n snapshot,
/// Quake visor / system tray / window lifecycle state, banners, notices, and render caches.
pub struct ChromeState {
    pub theme: Arc<ResolvedTheme>,
    pub motion: MotionPolicy,
    pub os_reduce_motion: bool,
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    pub system_high_contrast: SystemHighContrast,
    pub(super) visual_effects: TerminalVisualEffects,
    pub(super) backdrop_blur_cache: backdrop_blur::BackdropBlurCache,
    pub(super) cached_i18n: Arc<I18nSnapshot>,
    pub(super) cached_i18n_rev: u64,
    pub(super) quake_controller: QuakeWindowController,
    pub(super) system_tray: SystemTrayController,
    pub(super) window_alive: Arc<AtomicBool>,
    pub(crate) native_hwnd: Option<isize>,
    pub(super) window_active: bool,
    pub(super) force_closing: bool,
    pub(super) ephemeral_exec_window: bool,
    pub(super) initial_reveal_duration: Option<Duration>,
    pub(super) notice_slot: PresenceSlot<NoticeToastItem>,
    pub(super) notice_seq: u64,
    pub(super) last_applied_taskbar_progress: Option<TerminalProgressUpdate>,
    pub(super) plugin_window_revision: u64,
    pub(super) config_recovery: Option<pawsh_config::ConfigRecoveryState>,
    pub(super) config_recovery_busy: bool,
    pub(super) config_load_report: pawsh_config::ConfigLoadReport,
    pub(super) unknown_keys_dismissed_sig: Option<String>,
    pub(super) cached_workspace_summaries_key: Option<u64>,
    pub(super) cached_tab_summaries: Vec<TabSummary>,
    pub(super) cached_all_sessions: Vec<ActiveSessionSummary>,
    pub(super) cached_active_session_key: Option<u64>,
    pub(super) cached_active_session: Option<SessionSummary>,
    pub(super) cached_plugin_descriptors: Vec<PluginDescriptor>,
}

/// Active modals, popovers, confirmation dialogs, editors, external plugin drawers,
/// motion presence controllers, search overlay store, and accessibility focus controller.
pub struct OverlayState {
    pub settings_motion: PresenceController,
    pub settings_page_transition: PageTransitionController<String>,
    pub(super) close_confirm_open: bool,
    pub(super) close_confirm_intent: CloseConfirmIntent,
    pub(super) close_confirm_remember: bool,
    pub(super) close_confirm_motion: PresenceController,
    pub(super) command_guard_pending: Option<PendingCommandGuard>,
    pub(super) command_guard_motion: PresenceController,
    pub(super) mcp_approval_pending: Option<PendingMcpApproval>,
    pub(super) mcp_approval_queue: VecDeque<PendingMcpApproval>,
    pub(super) mcp_approval_motion: PresenceController,
    pub(super) mcp_approval_timer_task: Option<Task<()>>,
    pub(super) mcp_approval_seq: u64,
    pub(super) plugin_permission_motion: PresenceController,
    #[cfg(feature = "external-plugins")]
    pub(super) pending_staged_plugin: Option<pawsh_plugin_runtime::StagedPluginPackage>,
    pub(crate) external_drawer: Option<external_ui::ActiveExternalDrawerState>,
    pub(super) transfer_modal_motion: PresenceController,
    pub(crate) profile_editor: Option<crate::core_settings::CoreProfileEditorState>,
    pub(super) history_overlay: Option<history_overlay::HistorySearchOverlayState>,
    pub(super) history_overlay_motion: PresenceController,
    pub(super) clear_history_confirm_open: bool,
    pub(super) clear_history_confirm_motion: PresenceController,
    pub(crate) save_launch_config_modal: Option<launch_configs_modal::SaveLaunchConfigModalState>,
    pub(super) save_launch_config_motion: PresenceController,
    pub(crate) workspace_trust_modal: Option<launch_configs_modal::WorkspaceTrustModalState>,
    pub(super) workspace_trust_motion: PresenceController,
    pub(crate) manage_launch_configs_open: bool,
    pub(super) manage_launch_configs_motion: PresenceController,
    pub(super) settings_bundle_ui: crate::core_settings::CoreSettingsBundleUiState,
    pub(super) popover_slot: PresenceSlot<OverlayId>,
    pub(super) overlay_slot: PresenceSlot<OverlayId>,
    pub(super) last_has_interactive_overlay: bool,
    pub search_overlay_store: Arc<SearchOverlayStore>,
    pub a11y: A11yController,
    pub(super) a11y_window_attached: bool,
    pub(super) a11y_active_hint: Arc<AtomicBool>,
}

/// Plugin runtime & UI extension hosts, shared application services, config/keybinding
/// snapshot mirrors, cross-window sync revision cursors, and background tasks/watchers.
pub struct ServicesState {
    pub plugin_host: PluginHost,
    pub ui_extensions: UiExtensionRegistry,
    pub history_service: Arc<pawsh_core::HistoryService>,
    pub(crate) launch_configs_state: Arc<RwLock<launch_configs::LaunchConfigsSharedState>>,
    pub workspace_hub: Arc<WorkspaceHubState>,
    pub log_runtime: Arc<LogRuntime>,
    pub updater: Arc<UpdateManager>,
    pub(super) settings_snapshot_mirror: Arc<RwLock<LazySettingsSnapshot>>,
    pub(super) keybindings_snapshot_mirror:
        Arc<RwLock<(KeybindingsConfig, Vec<KeybindingConflict>)>>,
    pub(super) cached_keybinding_conflicts: Vec<KeybindingConflict>,
    pub(super) last_sync_config_hash: Option<u64>,
    pub(super) last_sync_baseline_config: Option<AppConfig>,
    pub(super) suppress_config_saved_event: bool,
    pub(super) fg_cmd_poll_notify: Arc<Notify>,
    pub(super) recent_workspaces_dirty: bool,
    // Cross-window `AppSharedContext` revision cursors
    pub(super) last_seen_shared_rev: u64,
    pub(super) last_seen_locale_rev: u64,
    pub(super) last_seen_appearance_rev: u64,
    pub(super) last_seen_titlebar_buttons_rev: u64,
    pub(super) last_seen_panel_docks_rev: u64,
    pub(super) last_seen_plugin_config_rev: u64,
    pub(super) last_seen_config_watch_rev: u64,
    pub(super) last_seen_tab_transfer_rev: u64,
    pub(super) last_seen_recent_workspaces_rev: u64,
    #[cfg(feature = "external-plugins")]
    pub(super) last_seen_external_plugins_rev: u64,
    // Debounced / in-flight background tasks
    pub(super) launch_configs_save_task: Option<Task<()>>,
    pub(super) workspace_trust_save_task: Option<Task<()>>,
    pub(super) config_recovery_task: Option<Task<()>>,
    pub(super) settings_bundle_task: Option<Task<()>>,
    pub(super) save_debounce_task: Option<Task<()>>,
    pub(super) window_size_save_task: Option<Task<()>>,
    pub(super) workspace_save_task: Option<Task<()>>,
    pub(super) recent_workspaces_save_task: Option<Task<()>>,
    pub(super) notice_dismiss_task: Option<Task<()>>,
    pub(super) profile_refresh_task: Option<Task<()>>,
    pub(super) focus_probe_task: Option<Task<()>>,
    pub(super) appearance_probe_task: Option<Task<()>>,
    pub(super) quake_blur_recheck_task: Option<Task<()>>,
    // Long-lived GPUI subscriptions, pumps, and OS watchers
    pub(super) _appearance_sub: Subscription,
    pub(super) _activation_sub: Subscription,
    pub(super) _bounds_sub: Subscription,
    pub(super) _global_sub: Option<Subscription>,
    pub(super) _control_pump_task: Task<()>,
    pub(super) _observer_line_pump_task: Task<()>,
    pub(super) _observer_interest_task: Task<()>,
    pub(super) _fg_cmd_poll_task: Task<()>,
    pub(super) _power_monitor_task: Task<()>,
    pub(super) _power_monitor_guard: PowerMonitorGuard,
    pub(super) _system_accent_task: Task<()>,
    pub(super) _system_accent_watcher: Option<SystemAccentWatcher>,
    pub(super) _system_high_contrast_task: Task<()>,
    pub(super) _system_high_contrast_watcher: Option<SystemHighContrastWatcher>,
    pub(super) _update_watch_task: Option<Task<()>>,
}
