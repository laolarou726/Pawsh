//! Workbench startup modes, initial plugin/session bootstrapping, and background profile discovery.

use super::actions::{
    core_default_keybinding_entries, register_core_commands, sync_keybindings,
    sync_local_profile_commands, sync_panel_dock_commands,
};
use super::close_confirm::CloseConfirmIntent;
use super::command_guard::SessionCommandLineTracker;
use super::launch_configs::WorkbenchLaunchConfigService;
use super::observer_bridge::SessionObserverBridge;
use super::services::{
    LazySettingsSnapshot, WorkbenchKeybindingsSnapshotProvider, WorkbenchSessionInspector,
    WorkbenchSettingsSnapshotProvider, resolve_effective_row_highlighter,
    resolve_visual_effects_from_host, resolve_workbench_motion_policy,
};
use super::state::{CoreSessionMeta, CoreState, WorkspaceTab};
use super::window_modes::{QuakeWindowController, SystemTrayController};
use super::workspace_persistence::{
    RestoredPaneSpec, capture_normal_window_size, persisted_bounds_from_window,
    resolve_cli_initial_cwd, restore_workspace_tab,
};
use super::{
    PawshWorkbench, a11y, any_other_workbench_visor_active, backdrop_blur, window_drag,
    window_modes, workspace_persistence,
};
use crate::cli::CliLaunchOptions;
use crate::core_settings::resolve_active_settings_tab;
use crate::i18n::init_app_i18n;
use crate::logging_init::LogRuntime;
use crate::power_monitor::subscribe_power_monitor;
use crate::session_manager::SessionManager;
use crate::updater::UpdateManager;
use crate::workspace_hub::{AppSharedContext, DetachedTabTransfer, WorkspaceHubState};
use gpui_kit::{BorrowAppContext, Context, Window};
use parking_lot::RwLock;
use pawsh_components::TextEditState;
use pawsh_config::{
    AppConfig, ConfigStore, KeybindingConflict, KeybindingPlatform, KeybindingsConfig,
    PersistedWindowState,
};
use pawsh_core::{
    BackdropMode, ConnectionState, PaneId, PluginId, RgbColor, RowHighlighter, SessionId,
    SessionNotice, SessionTarget, SystemHighContrast, TabId, TerminalSize, global_i18n,
};
use pawsh_motion::system::{detect_os_reduce_motion_cached, refresh_os_reduce_motion_cache};
use pawsh_motion::{PageTransitionController, PresenceController, PresenceSlot};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandId, HostAction, HostEvent, KeybindingsSnapshotProvider,
    LaunchConfigService, ObserverInterest, PanelDockRegistry, PluginHost, SearchOverlayStore,
    SettingsSnapshotProvider, TabOrganizationProvider, TerminalProgressState,
    TerminalProgressUpdate, TerminalSessionInspector, WorkspaceHub,
};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::a11y::A11yController;
use pawsh_ui::{
    ModifierCancelReason, UiExtensionRegistry, appearance_tone, detect_system_accent_cached,
    detect_system_high_contrast_cached, refresh_system_accent_cache,
    refresh_system_high_contrast_cache, spawn_system_accent_watcher,
    spawn_system_high_contrast_watcher,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

/// Computes the next delay for the adaptive Windows/POSIX foreground-process fallback poller.
///
/// - Returns `None` (pause completely until woken) when the window is unfocused/minimized, or when
///   no command is running and at least one idle verification poll observed zero PTY activity.
/// - Returns a snappy `250ms` delay immediately after PTY/input activity, then backs off
///   `1s -> 3s -> 5s` while waiting for a running command to exit.
#[inline]
#[must_use]
pub(super) fn next_fg_poll_delay(
    consecutive_idle_polls: u32,
    window_active: bool,
    has_running_cmd: bool,
    pty_activity_since_last: bool,
) -> Option<Duration> {
    if !window_active {
        return None;
    }
    if pty_activity_since_last {
        return Some(Duration::from_millis(250));
    }
    if !has_running_cmd && consecutive_idle_polls >= 1 {
        return None;
    }
    Some(match consecutive_idle_polls {
        0 => Duration::from_millis(250),
        1 => Duration::from_secs(1),
        2..=3 => Duration::from_secs(3),
        _ => Duration::from_secs(5),
    })
}

/// Startup content mode passed to [`PawshWorkbench::new_with_startup`].
pub enum WorkbenchStartupMode {
    /// Standard fresh window (honoring CLI `--cwd` / `--cmd`).
    Default,
    /// Fresh window directly initialized with a specific [`SessionTarget`] (e.g. OS quick-launch).
    InitialTarget(SessionTarget),
    /// Restores persisted tabs, split layouts, CWDs, SSH targets, and closed-tab history (`P0.6`).
    RestoreWindow(PersistedWindowState),
    /// Adopts a live detached tab torn off from another open window without terminating its PTY/SSH (`P0.6`).
    AdoptedTab(DetachedTabTransfer),
}

enum PreparedStartup {
    Fresh {
        pane_id: PaneId,
        session_id: SessionId,
    },
    Restored {
        panes: Vec<(TabId, RestoredPaneSpec)>,
        primary_session_id: Option<SessionId>,
    },
    Adopted(Box<DetachedTabTransfer>),
}

impl PawshWorkbench {
    /// Constructs the live workbench, activates enabled plugins, binds dynamic keymaps,
    /// spawns the startup local shell, and starts the unified control-event & power monitors.
    pub fn new(
        config_store: ConfigStore,
        config: AppConfig,
        plugin_host: PluginHost,
        ui_extensions: UiExtensionRegistry,
        cli_opts: CliLaunchOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_startup(
            config_store,
            config,
            plugin_host,
            ui_extensions,
            cli_opts,
            WorkbenchStartupMode::Default,
            window,
            cx,
        )
    }

    /// Constructs the live workbench supporting fresh startup (with CLI `--cwd`), restored
    /// workspace snapshots (`P0.6`), or cross-window live tab adoption (`P0.6`).
    #[allow(
        clippy::too_many_arguments,
        reason = "workbench constructor threads config, plugin host, UI extensions, CLI options, and startup mode"
    )]
    pub fn new_with_startup(
        config_store: ConfigStore,
        config: AppConfig,
        mut plugin_host: PluginHost,
        mut ui_extensions: UiExtensionRegistry,
        cli_opts: CliLaunchOptions,
        startup_mode: WorkbenchStartupMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_locale = init_app_i18n(config.ui.locale);
        a11y::ensure_a11y_i18n_registered();
        register_core_commands(plugin_host.commands_mut());

        // Install window-routing global handler for Wave 2 advanced terminal settings (`terminal_tab.rs`)
        // so toggles update in-memory workbench state and push appearance to all panes immediately.
        Self::ensure_terminal_advanced_action_handler(cx);

        // Reuse shared process-wide Tokio runtime, WorkspaceHub, LogRuntime, and UpdateManager when present.
        let (
            mut sessions,
            mut control_rx,
            workspace_hub,
            log_runtime,
            updater,
            history_service,
            initial_shared_rev,
            initial_locale_rev,
            initial_appearance_rev,
            initial_titlebar_buttons_rev,
            initial_panel_docks_rev,
            initial_plugin_config_rev,
            initial_config_watch_rev,
            initial_tab_transfer_rev,
            initial_recent_workspaces_rev,
        ) = if cx.has_global::<AppSharedContext>() {
            let shared = cx.global::<AppSharedContext>();
            let (mgr, rx) = SessionManager::with_runtime_and_hub(
                Arc::clone(&shared.runtime),
                Arc::clone(&shared.workspace_hub),
            );
            (
                mgr,
                rx,
                Arc::clone(&shared.workspace_hub),
                Arc::clone(&shared.log_runtime),
                Arc::clone(&shared.updater),
                Arc::clone(&shared.history_service),
                shared.revision,
                shared.locale_revision,
                shared.appearance_revision,
                shared.titlebar_buttons_revision,
                shared.panel_docks_revision,
                shared.plugin_config_revision,
                shared.config_watch_revision,
                shared.tab_transfer_revision,
                shared.recent_workspaces_revision,
            )
        } else {
            let (mgr, rx) =
                SessionManager::new().expect("failed to initialize Pawsh Tokio I/O runtime");
            let log_dir = config.logging.effective_log_dir(config_store.root_dir());
            let fallback_updater = UpdateManager::new(
                Arc::clone(mgr.runtime()),
                config_store.root_dir(),
                &config.update,
                true,
            );
            let fallback_history = if cx.is_test() {
                pawsh_core::HistoryService::in_memory_seeded(Vec::new())
            } else {
                let history_cfg = pawsh_core::HistoryServiceConfig::new(
                    pawsh_core::history::store::default_history_db_path(config_store.root_dir()),
                    config.history.max_entries,
                    config.history.to_privacy_policy(),
                );
                pawsh_core::HistoryService::start(history_cfg, mgr.runtime().handle())
            };
            (
                mgr,
                rx,
                Arc::new(WorkspaceHubState::new()),
                LogRuntime::noop(log_dir, config.logging.enabled),
                fallback_updater,
                fallback_history,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            )
        };
        sessions.set_auto_shell_integration(config.terminal.shell_integration.is_auto());
        sessions.set_terminal_term(config.terminal.effective_term());
        sessions.set_word_separators_all(config.terminal.word_separators.clone());
        sessions.set_ambiguous_width_all(config.terminal.ambiguous_width);
        match pawsh_term::ensure_pawsh_terminfo_installed(config_store.root_dir()) {
            Ok(dir) => sessions.set_terminfo_dir(Some(dir)),
            Err(err) => {
                tracing::warn!(%err, "failed to install embedded pawsh terminfo database");
            }
        }

        #[cfg(feature = "external-plugins")]
        let initial_external_plugins_rev = cx
            .try_global::<AppSharedContext>()
            .map_or(0, |shared| shared.external_plugins_revision);

        // Ensure core runtime services (`AsyncRuntimeService`, `Arc<dyn WorkspaceHub>`,
        // `SearchOverlayStore`, `Arc<dyn TerminalSessionInspector>`,
        // `Arc<dyn SettingsSnapshotProvider>`, `Arc<dyn KeybindingsSnapshotProvider>`)
        // are registered BEFORE activating plugins.
        let search_overlay_store = Arc::new(SearchOverlayStore::new());
        let panel_dock_registry = Arc::new(PanelDockRegistry::from_map(
            config.ui.plugin_panel_docks.clone(),
        ));
        let session_workers_map: Arc<RwLock<HashMap<SessionId, SessionWorkerHandle>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let highlighter_mirror: Arc<RwLock<Option<Arc<dyn RowHighlighter>>>> =
            Arc::new(RwLock::new(None));
        let last_sync_baseline_config = Some(config.clone());
        let settings_snapshot_mirror: Arc<RwLock<LazySettingsSnapshot>> =
            Arc::new(RwLock::new(LazySettingsSnapshot::new(config.clone())));
        let keybindings_snapshot_mirror: Arc<RwLock<(KeybindingsConfig, Vec<KeybindingConflict>)>> =
            Arc::new(RwLock::new((config.keybindings.clone(), Vec::new())));
        let root_dir_for_sync = config_store.root_dir().to_path_buf();
        let launch_configs_service = Arc::new(WorkbenchLaunchConfigService::new(
            config_store.load_launch_configs_or_default(),
            config_store.load_workspace_trust_or_default(),
        ));
        let launch_configs_state = Arc::clone(&launch_configs_service.state);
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
            if !services.contains::<Arc<dyn LaunchConfigService>>() {
                let trait_arc: Arc<dyn LaunchConfigService> = launch_configs_service;
                services.register_core(Arc::new(trait_arc));
            }
            services.register_core(Arc::clone(&search_overlay_store));
            services.register_core(Arc::clone(&panel_dock_registry));
            let inspector: Arc<dyn TerminalSessionInspector> =
                Arc::new(WorkbenchSessionInspector {
                    workers: Arc::clone(&session_workers_map),
                    active_highlighter: Arc::clone(&highlighter_mirror),
                });
            services.register_core(Arc::new(inspector));
            let snapshot_provider: Arc<dyn SettingsSnapshotProvider> =
                Arc::new(WorkbenchSettingsSnapshotProvider {
                    snapshot: Arc::clone(&settings_snapshot_mirror),
                    config_root: root_dir_for_sync,
                });
            services.register_core(Arc::new(snapshot_provider));
            let kb_provider: Arc<dyn KeybindingsSnapshotProvider> =
                Arc::new(WorkbenchKeybindingsSnapshotProvider {
                    snapshot: Arc::clone(&keybindings_snapshot_mirror),
                });
            services.register_core(Arc::new(kb_provider));
            services.register_core(Arc::clone(&history_service));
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

        let active_descriptors = plugin_host.descriptors(&effective_plugins_cfg);
        let ui_entries = active_descriptors
            .iter()
            .filter(|desc| plugin_host.is_active(&desc.manifest.id))
            .map(|desc| {
                (
                    &desc.manifest.id,
                    effective_plugins_cfg.raw_settings(desc.manifest.id.as_str()),
                )
            });
        let mut startup_actions: Vec<HostAction> =
            ui_extensions.activate_batch(ui_entries, &root_dir, window, cx);
        sync_panel_dock_commands(
            plugin_host.commands_mut(),
            ui_extensions.dockable_side_panels(),
            &global_i18n().snapshot(),
        );

        // Dispatch plugin CLI flags to active plugins before computing initial appearance.
        for (flag, value) in &cli_opts.plugin_flags {
            let ev = HostEvent::CliFlag {
                flag: flag.clone(),
                value: value.clone(),
            };
            startup_actions.extend(plugin_host.dispatch_host_event(&ev));
            startup_actions.extend(ui_extensions.handle_event(&ev, window, cx));
        }

        let initial_quake_hotkey = Some(config.window.quake.hotkey.as_str());
        sync_keybindings(
            plugin_host.commands(),
            &config.keybindings,
            initial_quake_hotkey,
            cx,
        );
        let cached_keybinding_conflicts = {
            let platform = KeybindingPlatform::current();
            let split_close = plugin_host
                .commands()
                .get(&CommandId::from("split.close_pane"))
                .is_some();
            let core_defaults = core_default_keybinding_entries(split_close, platform);
            let conflicts = plugin_host.commands().detect_keybinding_conflicts(
                &config.keybindings,
                &core_defaults,
                platform,
            );
            let mut guard = keybindings_snapshot_mirror.write();
            guard.0 = config.keybindings.clone();
            guard.1.clone_from(&conflicts);
            conflicts
        };

        let system_tone = appearance_tone(window.appearance());
        let system_accent = detect_system_accent_cached();
        let system_high_contrast = detect_system_high_contrast_cached();
        let initial_appearance_ev = HostEvent::SystemAppearanceChanged { tone: system_tone };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_appearance_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_appearance_ev, window, cx));
        let initial_accent_ev = HostEvent::SystemAccentChanged {
            accent: system_accent,
        };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_accent_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_accent_ev, window, cx));
        let initial_hc_ev = HostEvent::SystemHighContrastChanged {
            state: system_high_contrast,
        };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_hc_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_hc_ev, window, cx));

        let initial_ui_scale = pawsh_ui::UiScale::new(config.ui.resolved_ui_scale());
        initial_ui_scale.apply_to_window(window);
        let theme = Arc::new(
            ui_extensions
                .resolve_appearance_for_system(system_tone, system_accent, system_high_contrast)
                .with_ui_preferences(initial_ui_scale.factor(), config.ui.ui_density.is_compact()),
        );
        let os_reduce_motion = detect_os_reduce_motion_cached();
        let motion = resolve_workbench_motion_policy(
            &ui_extensions,
            os_reduce_motion,
            config.ui.reduce_motion,
        );
        cx.set_global(motion);
        cx.set_reduce_motion(motion.effective_reduced_motion);
        pawsh_ui::sync_gpui_kit_theme(&theme, Some(motion), cx);
        pawsh_ui::sync_root_backdrop_deferred(
            theme.palette.high_contrast
                || theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            theme.window_bg,
            window,
            cx,
        );
        let active_highlighter = resolve_effective_row_highlighter(&ui_extensions, &plugin_host);
        highlighter_mirror.write().clone_from(&active_highlighter);
        let backdrop_tier =
            pawsh_ui::BackdropQualityTier::from_policy(&motion, theme.palette.high_contrast);
        if theme.palette.high_contrast {
            pawsh_ui::apply_opaque_surface(window);
        } else {
            ui_extensions.apply_window_surface_with_tier(
                window,
                theme.palette.is_light,
                backdrop_tier,
            );
        }

        let resolved_cli_cwd = resolve_cli_initial_cwd(cli_opts.initial_cwd.as_ref());
        let cli_exec_target = cli_opts.exec_command.as_deref().and_then(|argv| {
            crate::cli::build_exec_session_target(
                argv,
                resolved_cli_cwd.as_deref(),
                cli_opts.initial_title.as_deref(),
            )
        });
        let ephemeral_exec_window = cli_exec_target.is_some();
        let mut initial_auto_close_sessions: HashSet<SessionId> = HashSet::new();

        let (mut state, prepared_startup) = match startup_mode {
            WorkbenchStartupMode::AdoptedTab(transfer) => {
                let active_tab_id = transfer.active_tab_id;
                let mut sessions_map = HashMap::new();
                for (sid, bundle) in &transfer.sessions {
                    sessions_map.insert(*sid, bundle.meta.clone());
                }
                let tabs_vec: Vec<WorkspaceTab> = transfer
                    .tabs
                    .iter()
                    .map(|entry| entry.tab.clone())
                    .collect();
                let state = CoreState::from_tabs(
                    config_store,
                    config,
                    tabs_vec,
                    active_tab_id,
                    sessions_map,
                    Vec::new(),
                    false,
                    None,
                );
                (state, PreparedStartup::Adopted(Box::new(transfer)))
            }
            WorkbenchStartupMode::RestoreWindow(persisted_win)
                if !persisted_win.tabs.is_empty() =>
            {
                let mut local_profiles = pawsh_term::cached_local_profiles()
                    .unwrap_or_else(pawsh_term::discover_local_profiles_fast);
                for profile in &mut local_profiles.profiles {
                    profile.appearance = config.profile_appearances.get(&profile.id).cloned();
                }
                let default_local = local_profiles.resolve_default(
                    config.terminal.default_profile.as_deref(),
                    config.terminal.default_shell.as_deref(),
                );
                let initial_size = TerminalSize::default();
                let mut tabs = Vec::with_capacity(persisted_win.tabs.len());
                let mut sessions_map = HashMap::new();
                let mut panes_to_spawn: Vec<(TabId, RestoredPaneSpec)> = Vec::new();
                let mut active_tab_id = None;

                for ptab in &persisted_win.tabs {
                    let (tab, panes) =
                        restore_workspace_tab(ptab, &default_local, initial_size, true);
                    if persisted_win.active_tab_id.as_deref() == Some(ptab.id.as_str()) {
                        active_tab_id = Some(tab.id);
                    }
                    for spec in panes {
                        sessions_map.insert(spec.session_id, spec.initial_meta.clone());
                        panes_to_spawn.push((tab.id, spec));
                    }
                    tabs.push(tab);
                }

                // If the user also passed an explicit CLI `--cwd`, open an additional active local tab there!
                if let Some(ref cli_dir) = resolved_cli_cwd {
                    let target = workspace_persistence::apply_cwd_to_local_target(
                        &default_local,
                        cli_dir,
                        true,
                    );
                    let sid = SessionId::new();
                    let pid = PaneId::new();
                    let meta = CoreSessionMeta::new(sid, target.clone(), initial_size);
                    let tab = WorkspaceTab::single_pane(meta.title.clone(), pid, sid);
                    active_tab_id = Some(tab.id);
                    sessions_map.insert(sid, meta.clone());
                    panes_to_spawn.push((
                        tab.id,
                        RestoredPaneSpec {
                            pane_key: format!("pane-{}", pid.as_u64()),
                            pane_id: pid,
                            session_id: sid,
                            target,
                            initial_cwd: meta.cwd.clone(),
                            initial_meta: meta,
                        },
                    ));
                    tabs.push(tab);
                }

                let resolved_active = active_tab_id.unwrap_or_else(|| tabs[0].id);
                let primary_session_id = tabs
                    .iter()
                    .find(|t| t.id == resolved_active)
                    .and_then(|t| t.layout.session_for_pane(t.focused_pane));
                let state = CoreState::from_tabs(
                    config_store,
                    config,
                    tabs,
                    resolved_active,
                    sessions_map,
                    persisted_win.closed_tabs,
                    cli_opts.open_settings,
                    cli_opts.settings_tab.clone(),
                );
                (
                    state,
                    PreparedStartup::Restored {
                        panes: panes_to_spawn,
                        primary_session_id,
                    },
                )
            }
            WorkbenchStartupMode::InitialTarget(initial_target) => {
                let (state, pane_id, session_id) = CoreState::new_with_target(
                    config_store,
                    config,
                    cli_opts.open_settings,
                    cli_opts.settings_tab.clone(),
                    initial_target,
                );
                (
                    state,
                    PreparedStartup::Fresh {
                        pane_id,
                        session_id,
                    },
                )
            }
            _ => {
                // Direct `-e` / `--execute` launch takes highest precedence over plugin CLI flags
                // and default shell tabs so `.desktop` `Terminal=true` launches run the requested
                // program directly.
                let startup_target = if let Some(exec_target) = cli_exec_target {
                    Some(exec_target)
                } else if resolved_cli_cwd.is_none() && cli_opts.initial_command.is_none() {
                    startup_actions
                        .iter()
                        .position(|act| {
                            matches!(
                                act,
                                HostAction::OpenTab(_) | HostAction::OpenNewWindowWithTarget(_)
                            )
                        })
                        .and_then(|idx| match startup_actions.remove(idx) {
                            HostAction::OpenTab(target)
                            | HostAction::OpenNewWindowWithTarget(target) => Some(target),
                            _ => None,
                        })
                } else {
                    None
                };

                let (state, pane_id, session_id) = if let Some(target) = startup_target {
                    CoreState::new_with_target(
                        config_store,
                        config,
                        cli_opts.open_settings,
                        cli_opts.settings_tab.clone(),
                        target,
                    )
                } else {
                    CoreState::new_with_cwd(
                        config_store,
                        config,
                        cli_opts.open_settings,
                        cli_opts.settings_tab.clone(),
                        resolved_cli_cwd.as_deref(),
                    )
                };
                if ephemeral_exec_window && !cli_opts.hold_on_exit {
                    initial_auto_close_sessions.insert(session_id);
                }
                (
                    state,
                    PreparedStartup::Fresh {
                        pane_id,
                        session_id,
                    },
                )
            }
        };
        sync_local_profile_commands(plugin_host.commands_mut(), &state.local_profiles.profiles);

        if let Some(shared_recent) = workspace_hub.recent_workspaces() {
            state.recent_workspaces = shared_recent;
        } else {
            workspace_hub.set_recent_workspaces(state.recent_workspaces.clone());
        }

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let settings_motion = PresenceController::for_overlay(state.settings_open, &motion);
        let close_confirm_motion = PresenceController::for_overlay(false, &motion);
        let command_guard_motion = PresenceController::for_overlay(false, &motion);
        let mcp_approval_motion = PresenceController::for_overlay(false, &motion);
        let plugin_permission_motion = PresenceController::for_overlay(false, &motion);
        let transfer_modal_motion = PresenceController::for_overlay(false, &motion);
        let history_overlay_motion = PresenceController::for_overlay(false, &motion);
        let clear_history_confirm_motion = PresenceController::for_overlay(false, &motion);
        let save_launch_config_motion = PresenceController::for_overlay(false, &motion);
        let workspace_trust_motion = PresenceController::for_overlay(false, &motion);
        let manage_launch_configs_motion = PresenceController::for_overlay(false, &motion);
        state.terminal_ui.history_settings_snapshot = state.config.history.clamped();
        state.terminal_ui.history_entry_count = history_service.cached_len();
        let should_own_quake_visor = state.config.window.quake.enabled
            && !any_other_workbench_visor_active(window.window_handle(), cx);
        let quake_controller = QuakeWindowController::new(should_own_quake_visor);
        let window_alive = Arc::new(AtomicBool::new(true));
        let system_tray = SystemTrayController::new();
        let initial_tab_slug =
            resolve_active_settings_tab(&state.active_settings_tab, &ui_extensions).to_string();
        let settings_page_transition = PageTransitionController::new(initial_tab_slug);
        let popover_slot = PresenceSlot::new(&motion);
        let overlay_slot = PresenceSlot::new(&motion);
        let notice_slot = PresenceSlot::new(&motion);
        let initial_reveal_duration = (motion.should_animate_overlay()
            && !motion.oobe_simplified
            && !motion.fast_duration.is_zero())
        .then_some(motion.fast_duration);

        // Protect OS-initiated window close (Alt+F4, red close button, taskbar close) with
        // Pawsh's configurable close-window confirmation modal when active sessions are open.
        let weak_close_guard = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak_close_guard
                .update(cx, |wb, cx| wb.handle_window_should_close(window, cx))
                .unwrap_or(true)
        });

        // Observe OS Light/Dark appearance & reduced-motion changes live (Feature 2), offloading
        // blocking OS accent & reduced-motion probes onto the background executor so UI frames
        // never stall on DWM/registry/subprocess queries.
        let appearance_win_handle = window.window_handle();
        let appearance_sub = cx.observe_window_appearance(window, move |this, window, cx| {
            let next_tone = appearance_tone(window.appearance());
            if this.chrome.system_tone != next_tone {
                let mut follow = VecDeque::new();
                this.chrome.system_tone = next_tone;
                this.broadcast_host_event(
                    &HostEvent::SystemAppearanceChanged { tone: next_tone },
                    &mut follow,
                    window,
                    cx,
                );
                this.refresh_appearance(window, cx);
                if !follow.is_empty() {
                    this.dispatch_host_actions(follow.into(), window, cx);
                }
                this.bump_shared_appearance_revision(cx);
            }
            let win_h = appearance_win_handle;
            this.services.appearance_probe_task = Some(cx.spawn(async move |weak, cx| {
                let (next_reduce, next_accent, next_hc) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            refresh_os_reduce_motion_cache(),
                            refresh_system_accent_cache(),
                            refresh_system_high_contrast_cache(),
                        )
                    })
                    .await;
                let _ = win_h.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        wb.apply_os_probe_updates(next_reduce, next_accent, next_hc, window, cx);
                    });
                });
            }));
        });

        // Re-check OS reduced-motion & accent preferences off the UI thread on focus, propagate
        // window-active state to terminal panes (pausing cursor blink while unfocused), hide Quake
        // visor on blur, restore tray state on activation, and cancel modifier hold gestures on blur.
        let activation_win_handle = window.window_handle();
        let activation_sub = cx.observe_window_activation(window, move |this, window, cx| {
            let active = window.is_window_active();
            if !active {
                // Hide Quake visor BEFORE notifying panes to repaint unfocused frames so
                // blur-hide runs in the same main-thread turn before `WM_PAINT` (zero flicker).
                let should_hide_quake = this.chrome.quake_controller.visor_active
                    && this.state.config.window.quake.enabled
                    && this.state.config.window.quake.hide_on_blur
                    && !this.chrome.quake_controller.keep_open_pinned
                    && this.chrome.quake_controller.visible
                    && !this.state.settings_open
                    && this.state.active_overlay.is_none()
                    && this.state.active_popover.is_none()
                    && !this.overlays.close_confirm_open
                    && this.overlays.command_guard_pending.is_none()
                    && this.overlays.mcp_approval_pending.is_none()
                    && this.sessions.active_transfer.is_none()
                    && !this.has_blocking_launch_modal()
                    && !this
                        .chrome
                        .quake_controller
                        .is_within_show_grace(Instant::now())
                    && window_modes::is_native_window_blurred_to_external_app(window);
                if should_hide_quake {
                    this.chrome.quake_controller.visible = false;
                    this.apply_quake_layout(window, false, cx);
                }
                this.chrome.window_active = false;
                for pane in this.sessions.pane_views.values() {
                    pane.update(cx, |p, cx| p.set_window_active(false, cx));
                }
                for pane in this.sessions.desktop_pane_views.values() {
                    pane.update(cx, |p, cx| p.set_window_active(false, cx));
                }
                if !cx.has_active_drag() && this.layout.active_tab_drag.is_some() {
                    this.cancel_active_tab_drag(cx);
                }
                if this.services.ui_extensions.has_modifier_observers() {
                    let actions = this
                        .services
                        .ui_extensions
                        .dispatch_modifier_gesture_cancel(
                            ModifierCancelReason::WindowBlur,
                            window,
                            cx,
                        );
                    if !actions.is_empty() {
                        this.dispatch_host_actions(actions, window, cx);
                    }
                }
                return;
            }
            this.chrome.window_active = true;
            if this.should_poll_foreground_process()
                && this.state.has_non_osc133_live_local_session()
            {
                this.services.fg_cmd_poll_notify.notify_one();
            }
            for pane in this.sessions.pane_views.values() {
                pane.update(cx, |p, cx| p.set_window_active(true, cx));
            }
            for pane in this.sessions.desktop_pane_views.values() {
                pane.update(cx, |p, cx| p.set_window_active(true, cx));
            }
            if this.chrome.quake_controller.visor_active && !this.chrome.quake_controller.visible {
                this.chrome.quake_controller.mark_shown(Instant::now());
            }
            if this.chrome.system_tray.in_tray {
                this.chrome.system_tray.restore_from_tray(window);
            }
            if this.refresh_a11y_active_hint() {
                this.sync_active_terminal_a11y(cx);
            }
            // Re-sync OS taskbar progress on focus so Explorer restarts or earlier window
            // state never leave a stale progress indicator on Windows.
            this.force_sync_taskbar_progress(window);
            let win_h = activation_win_handle;
            this.services.focus_probe_task = Some(cx.spawn(async move |weak, cx| {
                let (next_reduce, next_accent, next_hc) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            refresh_os_reduce_motion_cache(),
                            refresh_system_accent_cache(),
                            refresh_system_high_contrast_cache(),
                        )
                    })
                    .await;
                let _ = win_h.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        wb.apply_os_probe_updates(next_reduce, next_accent, next_hc, window, cx);
                    });
                });
            }));
        });

        let initial_window_bounds = window.bounds();
        let initial_viewport_size = window.viewport_size();
        let initial_startup_size = {
            let (w, h, _) = state.config.window.resolved_startup_size();
            capture_normal_window_size(window, (w, h)).map_or((w, h), |(cw, ch, _)| (cw, ch))
        };
        let initial_native_hwnd = window_drag::resolve_window_native_hwnd(window);
        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            this.layout.last_window_bounds = window.bounds();
            this.layout.last_viewport_size = window.viewport_size();
            this.chrome.native_hwnd = window_drag::resolve_window_native_hwnd(window);
            this.on_window_bounds_observed(window, cx);
        });

        // Observe cross-window global updates (live locale, appearance/motion sync,
        // external config hot-reload, and cross-window live tab transfers).
        let global_window_handle = window.window_handle();
        let global_sub = cx.has_global::<AppSharedContext>().then(|| {
            cx.observe_global::<AppSharedContext>(move |this, cx| {
                let (
                    shared_rev,
                    locale_rev,
                    appearance_rev,
                    plugin_config_rev,
                    config_watch_rev,
                    config_watch_event,
                    tab_transfer_rev,
                    recent_workspaces_rev,
                    shared_motion,
                    shared_ui_reduce,
                    shared_ui_scale,
                    shared_ui_density,
                    titlebar_buttons_rev,
                    shared_hidden_titlebar_buttons,
                    panel_docks_rev,
                    shared_plugin_panel_docks,
                    shared_system_accent,
                    shared_system_high_contrast,
                    shared_configs,
                ) = {
                    let shared = cx.global::<AppSharedContext>();
                    let appearance_changed =
                        shared.appearance_revision != this.services.last_seen_appearance_rev;
                    let tb_changed = shared.titlebar_buttons_revision
                        != this.services.last_seen_titlebar_buttons_rev;
                    let docks_changed =
                        shared.panel_docks_revision != this.services.last_seen_panel_docks_rev;
                    let plugin_cfg_changed =
                        shared.plugin_config_revision != this.services.last_seen_plugin_config_rev;
                    let configs = if appearance_changed || plugin_cfg_changed {
                        shared
                            .shared_plugin_configs
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect::<Vec<_>>()
                    } else {
                        Vec::new()
                    };
                    let watch_ev = (shared.config_watch_revision
                        != this.services.last_seen_config_watch_rev)
                        .then(|| shared.last_config_watch_event.clone())
                        .flatten();
                    let hidden_tb = if tb_changed {
                        shared.shared_hidden_titlebar_buttons.clone()
                    } else {
                        Vec::new()
                    };
                    let panel_docks = if docks_changed {
                        Some(shared.shared_plugin_panel_docks.clone())
                    } else {
                        None
                    };
                    (
                        shared.revision,
                        shared.locale_revision,
                        shared.appearance_revision,
                        shared.plugin_config_revision,
                        shared.config_watch_revision,
                        watch_ev,
                        shared.tab_transfer_revision,
                        shared.recent_workspaces_revision,
                        shared.shared_motion_policy,
                        shared.ui_reduce_motion,
                        shared.shared_ui_scale,
                        shared.shared_ui_density,
                        shared.titlebar_buttons_revision,
                        hidden_tb,
                        shared.panel_docks_revision,
                        panel_docks,
                        shared.shared_system_accent,
                        shared.shared_system_high_contrast,
                        configs,
                    )
                };
                let mut should_notify = false;
                if shared_rev != this.services.last_seen_shared_rev {
                    this.services.last_seen_shared_rev = shared_rev;
                    should_notify = true;
                }
                if locale_rev != this.services.last_seen_locale_rev {
                    this.services.last_seen_locale_rev = locale_rev;
                    this.refresh_i18n_snapshot();
                    this.services.ui_extensions.refresh_settings_tabs();
                    this.sync_panel_dock_commands();
                    let active_locale = this.chrome.cached_i18n.locale();
                    this.overlays.a11y.set_locale(active_locale);
                    this.sync_root_a11y_focus_scope();
                    let _ = this
                        .services
                        .plugin_host
                        .dispatch_host_event(&HostEvent::LocaleChanged(active_locale));
                    should_notify = true;
                }
                if appearance_rev != this.services.last_seen_appearance_rev {
                    this.services.last_seen_appearance_rev = appearance_rev;
                    this.services.last_seen_plugin_config_rev = plugin_config_rev;
                    this.apply_cross_window_appearance_sync(
                        shared_motion,
                        shared_ui_reduce,
                        shared_ui_scale,
                        shared_ui_density,
                        shared_system_accent,
                        shared_system_high_contrast,
                        shared_configs,
                        cx,
                    );
                    should_notify = true;
                } else if plugin_config_rev != this.services.last_seen_plugin_config_rev {
                    this.services.last_seen_plugin_config_rev = plugin_config_rev;
                    for (pid, cfg) in shared_configs {
                        this.state.config.plugins.set_raw(&pid, cfg.clone());
                        this.services
                            .plugin_host
                            .notify_config_changed(&PluginId::new(pid), &cfg);
                    }
                    should_notify = true;
                }
                if titlebar_buttons_rev != this.services.last_seen_titlebar_buttons_rev {
                    this.services.last_seen_titlebar_buttons_rev = titlebar_buttons_rev;
                    this.state.config.ui.hidden_titlebar_buttons = shared_hidden_titlebar_buttons;
                    should_notify = true;
                }
                if panel_docks_rev != this.services.last_seen_panel_docks_rev {
                    this.services.last_seen_panel_docks_rev = panel_docks_rev;
                    if let Some(docks) = shared_plugin_panel_docks {
                        this.state.config.ui.plugin_panel_docks = docks;
                        this.layout
                            .panel_dock_registry
                            .sync_from(&this.state.config.ui.plugin_panel_docks);
                    }
                    should_notify = true;
                }
                if config_watch_rev != this.services.last_seen_config_watch_rev {
                    this.services.last_seen_config_watch_rev = config_watch_rev;
                    if let Some(ev) = config_watch_event {
                        let win_h = global_window_handle;
                        let weak_wb = cx.weak_entity();
                        cx.defer(move |cx| {
                            let _ = win_h.update(cx, |_, window, cx| {
                                let _ = weak_wb.update(cx, |wb, cx| {
                                    wb.apply_external_config_watch_event(ev.as_ref(), window, cx);
                                });
                            });
                        });
                    }
                    should_notify = true;
                }
                if tab_transfer_rev != this.services.last_seen_tab_transfer_rev {
                    this.services.last_seen_tab_transfer_rev = tab_transfer_rev;
                    let win_h = global_window_handle;
                    let weak_wb = cx.weak_entity();
                    cx.defer(move |cx| {
                        let _ = win_h.update(cx, |_, window, cx| {
                            let _ = weak_wb.update(cx, |wb, cx| {
                                wb.process_pending_cross_window_tab_transfers(window, cx);
                            });
                        });
                    });
                    should_notify = true;
                }
                if recent_workspaces_rev != this.services.last_seen_recent_workspaces_rev {
                    this.services.last_seen_recent_workspaces_rev = recent_workspaces_rev;
                    if let Some(shared_recent) = this.services.workspace_hub.recent_workspaces() {
                        this.state.recent_workspaces = shared_recent;
                    }
                    should_notify = true;
                }
                #[cfg(feature = "external-plugins")]
                {
                    let (ext_rev, ext_host) = {
                        let shared = cx.global::<AppSharedContext>();
                        (
                            shared.external_plugins_revision,
                            shared.external_plugin_host.clone(),
                        )
                    };
                    if ext_rev != this.services.last_seen_external_plugins_rev {
                        this.services.last_seen_external_plugins_rev = ext_rev;
                        if let Some(host) = ext_host {
                            if this
                                .services
                                .plugin_host
                                .is_active(&PluginId::from("pawsh.external_runtime"))
                            {
                                host.sync_into_command_registry(
                                    this.services.plugin_host.commands_mut(),
                                );
                            } else {
                                host.unregister_all_from_command_registry(
                                    this.services.plugin_host.commands_mut(),
                                );
                                this.overlays.external_drawer = None;
                                if this.state.plugins_ui.browser.pending_approval.is_some() {
                                    this.close_plugin_permission_modal(true, cx);
                                }
                            }
                            this.resync_keybindings(cx);
                            this.refresh_highlighter(cx);
                            this.sync_external_plugins_ui();
                        }
                        should_notify = true;
                    }
                }
                if should_notify {
                    cx.notify();
                }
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

        // Shared process-wide background OS sleep/wake & network-route change monitor (Feature 13).
        let (mut power_rx, power_guard) = subscribe_power_monitor(sessions.runtime().handle());
        let power_window_handle = window.window_handle();
        let power_monitor_task = cx.spawn(async move |this, cx| {
            loop {
                let ev = match power_rx.recv().await {
                    Ok(ev) => ev,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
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

        // Event-driven OS High Contrast watcher (0% idle CPU on Windows via registry/SPI notify).
        let (hc_tx, mut hc_rx) = tokio::sync::mpsc::unbounded_channel::<SystemHighContrast>();
        let system_high_contrast_watcher =
            Some(spawn_system_high_contrast_watcher(move |next_hc| {
                let _ = hc_tx.send(next_hc);
            }));
        let hc_window_handle = window.window_handle();
        let system_high_contrast_task = cx.spawn(async move |this, cx| {
            loop {
                let next = std::future::poll_fn(|wcx| hc_rx.poll_recv(wcx)).await;
                let Some(mut latest_hc) = next else {
                    break;
                };
                while let Ok(newer) = hc_rx.try_recv() {
                    latest_hc = newer;
                }
                let still_alive = hc_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.handle_system_high_contrast_changed(latest_hc, window, cx);
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });

        let update_watch_task = (updater.is_enabled()
            || updater.snapshot().rollback_notice.is_some())
        .then(|| {
            let mut update_rev_rx = updater.subscribe();
            let (upd_tx, mut upd_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            sessions.runtime().handle().spawn(async move {
                while update_rev_rx.changed().await.is_ok() {
                    if upd_tx.send(()).is_err() {
                        break;
                    }
                }
            });
            let update_window_handle = window.window_handle();
            cx.spawn(async move |this, cx| {
                loop {
                    let next = std::future::poll_fn(|wcx| upd_rx.poll_recv(wcx)).await;
                    if next.is_none() {
                        break;
                    }
                    while upd_rx.try_recv().is_ok() {}
                    let still_alive = update_window_handle
                        .update(cx, |_, _window, cx| {
                            let _ = this.update(cx, |wb, cx| {
                                if let Some(ts) = wb.services.updater.take_pending_last_checked() {
                                    wb.state.config.update.last_checked_epoch_secs = Some(ts);
                                    wb.schedule_debounced_save(cx);
                                }
                                wb.sync_update_rollback_a11y();
                                cx.notify();
                            });
                        })
                        .is_ok();
                    if !still_alive {
                        break;
                    }
                }
            })
        });

        // Adaptive foreground-process fallback poller for local shells without OSC 133:
        // sleeps with zero wakeups on `fg_cmd_poll_notify` when unfocused/minimized, when no
        // eligible local session exists, or when shells sit idle at their prompt with zero PTY
        // output since the last check; backs off `250ms -> 1s -> 3s -> 5s` while a command runs.
        let fg_cmd_poll_notify = Arc::new(Notify::new());
        let fg_cmd_poll_notify_loop = Arc::clone(&fg_cmd_poll_notify);
        let fg_window_handle = window.window_handle();
        let fg_cmd_poll_task = cx.spawn(async move |this, cx| {
            let mut last_polled_gens: HashMap<SessionId, u64> = HashMap::new();
            let mut consecutive_idle_polls: u32 = 0;
            loop {
                let mut woken = std::pin::pin!(fg_cmd_poll_notify_loop.notified());
                woken.as_mut().enable();

                let poll_state: Option<(bool, bool, bool, bool)> = this
                    .update(cx, |wb, _| {
                        let eligible = wb.should_poll_foreground_process()
                            && wb.state.has_non_osc133_live_local_session();
                        if !eligible {
                            return (false, false, false, false);
                        }
                        let mut has_running_cmd = false;
                        let mut pty_activity = false;
                        for (&sid, meta) in &wb.state.sessions {
                            if meta.target.is_local()
                                && !meta.has_osc133
                                && matches!(meta.connection_state, ConnectionState::Connected)
                            {
                                if meta.running_command.is_some() {
                                    has_running_cmd = true;
                                }
                                if let Some(worker) = wb.sessions.manager.get(sid) {
                                    let snap_gen = worker.latest_snapshot().generation;
                                    if last_polled_gens.get(&sid).copied() != Some(snap_gen) {
                                        pty_activity = true;
                                    }
                                }
                            }
                        }
                        (true, wb.chrome.window_active, has_running_cmd, pty_activity)
                    })
                    .ok();
                let Some((eligible, window_active, has_running_cmd, pty_activity)) = poll_state
                else {
                    break;
                };
                if !eligible {
                    last_polled_gens.clear();
                    consecutive_idle_polls = 0;
                    woken.await;
                    continue;
                }
                let delay_opt = next_fg_poll_delay(
                    consecutive_idle_polls,
                    window_active,
                    has_running_cmd,
                    pty_activity,
                );
                let Some(delay) = delay_opt else {
                    woken.await;
                    consecutive_idle_polls = 0;
                    continue;
                };
                if pty_activity {
                    consecutive_idle_polls = 0;
                }

                let mut timer = std::pin::pin!(cx.background_executor().timer(delay));
                let woke_early = std::future::poll_fn(|task_cx| {
                    if Future::poll(woken.as_mut(), task_cx).is_ready() {
                        std::task::Poll::Ready(true)
                    } else if Future::poll(timer.as_mut(), task_cx).is_ready() {
                        std::task::Poll::Ready(false)
                    } else {
                        std::task::Poll::Pending
                    }
                })
                .await;
                if woke_early {
                    consecutive_idle_polls = 0;
                    continue;
                }

                let targets: Option<Vec<(SessionId, SessionWorkerHandle, u64)>> = this
                    .update(cx, |wb, _| {
                        if !wb.chrome.window_active
                            || !wb.should_poll_foreground_process()
                            || !wb.state.has_non_osc133_live_local_session()
                        {
                            return Vec::new();
                        }
                        wb.state
                            .sessions
                            .iter()
                            .filter(|(_, meta)| {
                                meta.target.is_local()
                                    && !meta.has_osc133
                                    && matches!(meta.connection_state, ConnectionState::Connected)
                            })
                            .filter_map(|(&sid, _)| {
                                wb.sessions
                                    .manager
                                    .get(sid)
                                    .cloned()
                                    .map(|w| (sid, w.clone(), w.latest_snapshot().generation))
                            })
                            .collect()
                    })
                    .ok();
                let Some(targets) = targets else {
                    break;
                };
                if targets.is_empty() {
                    continue;
                }
                last_polled_gens.clear();
                for (sid, _, snap_gen) in &targets {
                    last_polled_gens.insert(*sid, *snap_gen);
                }
                let sampled: Vec<(SessionId, Option<String>)> = cx
                    .background_executor()
                    .spawn(async move {
                        let refs: Vec<&SessionWorkerHandle> =
                            targets.iter().map(|(_, w, _)| w).collect();
                        let names = pawsh_term::poll_foreground_process_names(&refs);
                        targets
                            .into_iter()
                            .zip(names)
                            .map(|((sid, _, _), name)| (sid, name))
                            .collect()
                    })
                    .await;
                let mut any_changed = false;
                let still_alive = fg_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            let mut changed = false;
                            let mut cmd_events: Vec<(SessionId, Option<String>)> = Vec::new();
                            let mut cleared_progress_sessions: Vec<SessionId> = Vec::new();
                            for (sid, cmd) in sampled {
                                let exited_with_progress =
                                    wb.state.sessions.get(&sid).is_some_and(|m| {
                                        !m.has_osc133
                                            && m.running_command.is_some()
                                            && cmd.is_none()
                                            && m.progress.is_some()
                                    });
                                if wb
                                    .state
                                    .set_session_running_command(sid, cmd.as_deref(), false)
                                {
                                    changed = true;
                                }
                                if exited_with_progress {
                                    cleared_progress_sessions.push(sid);
                                }
                                if let Some(meta) = wb.state.sessions.get_mut(&sid)
                                    && !meta.has_osc133
                                {
                                    let effective = if let Some(proc_name) = cmd.as_deref()
                                        && let Some(submitted) =
                                            meta.last_submitted_remote_command.as_deref()
                                        && pawsh_core::parse_interactive_remote_command(submitted)
                                            .is_some_and(|ctx| {
                                                pawsh_core::foreground_process_matches_remote_tool(
                                                    proc_name, ctx.tool,
                                                )
                                            }) {
                                        Some(submitted.to_string())
                                    } else {
                                        meta.last_submitted_remote_command = None;
                                        cmd.clone()
                                    };
                                    if meta.last_broadcast_running_command != effective {
                                        meta.last_broadcast_running_command.clone_from(&effective);
                                        cmd_events.push((sid, effective));
                                    }
                                }
                            }
                            if !cmd_events.is_empty() || !cleared_progress_sessions.is_empty() {
                                let mut follow = VecDeque::new();
                                for (session_id, command) in cmd_events {
                                    wb.broadcast_host_event(
                                        &HostEvent::SessionRunningCommandChanged {
                                            session_id,
                                            command,
                                        },
                                        &mut follow,
                                        window,
                                        cx,
                                    );
                                }
                                for session_id in cleared_progress_sessions {
                                    if wb.clear_session_progress(
                                        session_id,
                                        &mut follow,
                                        window,
                                        cx,
                                    ) {
                                        changed = true;
                                    }
                                }
                                if !follow.is_empty() {
                                    wb.dispatch_host_actions(follow.into(), window, cx);
                                }
                            }
                            if changed {
                                any_changed = true;
                                wb.sync_window_title(window);
                                cx.notify();
                            }
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
                if any_changed {
                    consecutive_idle_polls = 0;
                } else {
                    consecutive_idle_polls = consecutive_idle_polls.saturating_add(1);
                }
            }
        });

        let initial_visual_effects = resolve_visual_effects_from_host(&plugin_host);
        let observer_registry_watch = Arc::clone(plugin_host.output_observers());
        let initial_interest_rev = observer_registry_watch.interest_revision();
        let (mut observer_bridge, observer_line_queue) = SessionObserverBridge::new(
            Arc::clone(sessions.runtime()),
            Arc::clone(plugin_host.output_observers()),
        );
        observer_bridge.set_hook_line_subscribers(
            plugin_host.wants_line_output()
                && !plugin_host
                    .output_observers()
                    .has_interest(ObserverInterest::LINE),
        );
        let observer_line_queue_pump = observer_line_queue.clone();
        let observer_window_handle = window.window_handle();
        let observer_line_pump_task = cx.spawn(async move |this, cx| {
            loop {
                observer_line_queue_pump.wait_for_items().await;
                let still_alive = observer_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.drain_observer_lines(window, cx);
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });
        let observer_interest_task = cx.spawn(async move |this, cx| {
            let mut last_rev = initial_interest_rev;
            loop {
                (last_rev, _) = observer_registry_watch.wait_interest_change(last_rev).await;
                let still_alive = this
                    .update(cx, |wb, _| {
                        wb.sync_all_session_observers();
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });

        let a11y = A11yController::new(state.active_window_title(), initial_locale);
        a11y.attach_gpui_window(window);
        let a11y_active_hint = Arc::new(AtomicBool::new(a11y.is_active()));
        let cached_i18n_rev = global_i18n().revision();
        let cached_i18n = global_i18n().snapshot();

        let initial_config_recovery = state.config_store.recovery_state();
        let initial_config_load_report = state.config_store.last_load_report();
        let mut wb = Self {
            state,
            sessions: super::SessionsState {
                manager: sessions,
                pane_views: HashMap::new(),
                desktop_pane_views: HashMap::new(),
                workers_map: session_workers_map,
                command_line_tracker: SessionCommandLineTracker::new(),
                active_transfer: None,
                pending_drop_upload: HashMap::new(),
                auto_close_sessions: initial_auto_close_sessions,
                active_highlighter,
                highlighter_mirror,
                observer_bridge,
                observer_line_queue,
                #[cfg(feature = "external-plugins")]
                external_terminal_snapshot: Arc::new(RwLock::new(
                    super::external_ui::ExternalTerminalSessionSnapshot::default(),
                )),
            },
            layout: super::LayoutState {
                focus_handle,
                ime_marked_text: String::new(),
                ime_marked_selected_utf16: 0..0,
                last_window_bounds: initial_window_bounds,
                last_viewport_size: initial_viewport_size,
                last_normal_window_size: initial_startup_size,
                window_size_dirty: false,
                core_tab_drag_indicator: None,
                active_tab_drag: None,
                split_drop_preview: None,
                split_drop_motion: window_drag::SplitPreviewMotion::new(),
                panel_dock_registry,
                last_drawer_animating: false,
                plugin_blocks_terminal_ime: false,
            },
            chrome: super::ChromeState {
                theme,
                motion,
                os_reduce_motion,
                system_tone,
                system_accent,
                system_high_contrast,
                visual_effects: initial_visual_effects,
                backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
                cached_i18n,
                cached_i18n_rev,
                quake_controller,
                system_tray,
                window_alive,
                native_hwnd: initial_native_hwnd,
                window_active: window.is_window_active(),
                force_closing: false,
                ephemeral_exec_window,
                initial_reveal_duration,
                notice_slot,
                notice_seq: 0,
                last_applied_taskbar_progress: None,
                plugin_window_revision: 0,
                config_recovery: initial_config_recovery,
                config_recovery_busy: false,
                config_load_report: initial_config_load_report,
                unknown_keys_dismissed_sig: None,
                cached_workspace_summaries_key: None,
                cached_tab_summaries: Vec::new(),
                cached_all_sessions: Vec::new(),
                cached_active_session_key: None,
                cached_active_session: None,
                cached_plugin_descriptors: active_descriptors,
            },
            overlays: super::OverlayState {
                settings_motion,
                settings_page_transition,
                close_confirm_open: false,
                close_confirm_intent: CloseConfirmIntent::CloseWindow,
                close_confirm_remember: false,
                close_confirm_motion,
                command_guard_pending: None,
                command_guard_motion,
                mcp_approval_pending: None,
                mcp_approval_queue: VecDeque::new(),
                mcp_approval_motion,
                mcp_approval_timer_task: None,
                mcp_approval_seq: 0,
                plugin_permission_motion,
                #[cfg(feature = "external-plugins")]
                pending_staged_plugin: None,
                external_drawer: None,
                transfer_modal_motion,
                profile_editor: None,
                history_overlay: None,
                history_overlay_motion,
                clear_history_confirm_open: false,
                clear_history_confirm_motion,
                save_launch_config_modal: None,
                save_launch_config_motion,
                workspace_trust_modal: None,
                workspace_trust_motion,
                manage_launch_configs_open: false,
                manage_launch_configs_motion,
                settings_bundle_ui: crate::core_settings::CoreSettingsBundleUiState::default(),
                popover_slot,
                overlay_slot,
                last_has_interactive_overlay: false,
                search_overlay_store,
                a11y,
                a11y_window_attached: false,
                a11y_active_hint,
            },
            services: super::ServicesState {
                plugin_host,
                ui_extensions,
                history_service,
                launch_configs_state,
                workspace_hub,
                log_runtime,
                updater,
                settings_snapshot_mirror,
                keybindings_snapshot_mirror,
                cached_keybinding_conflicts,
                last_sync_config_hash: None,
                last_sync_baseline_config,
                suppress_config_saved_event: false,
                fg_cmd_poll_notify,
                recent_workspaces_dirty: false,
                last_seen_shared_rev: initial_shared_rev,
                last_seen_locale_rev: initial_locale_rev,
                last_seen_appearance_rev: initial_appearance_rev,
                last_seen_titlebar_buttons_rev: initial_titlebar_buttons_rev,
                last_seen_panel_docks_rev: initial_panel_docks_rev,
                last_seen_plugin_config_rev: initial_plugin_config_rev,
                last_seen_config_watch_rev: initial_config_watch_rev,
                last_seen_tab_transfer_rev: initial_tab_transfer_rev,
                last_seen_recent_workspaces_rev: initial_recent_workspaces_rev,
                #[cfg(feature = "external-plugins")]
                last_seen_external_plugins_rev: initial_external_plugins_rev,
                launch_configs_save_task: None,
                workspace_trust_save_task: None,
                config_recovery_task: None,
                settings_bundle_task: None,
                save_debounce_task: None,
                window_size_save_task: None,
                workspace_save_task: None,
                recent_workspaces_save_task: None,
                notice_dismiss_task: None,
                profile_refresh_task: None,
                focus_probe_task: None,
                appearance_probe_task: None,
                _appearance_sub: appearance_sub,
                _activation_sub: activation_sub,
                _bounds_sub: bounds_sub,
                _global_sub: global_sub,
                _control_pump_task: control_pump_task,
                _observer_line_pump_task: observer_line_pump_task,
                _observer_interest_task: observer_interest_task,
                _fg_cmd_poll_task: fg_cmd_poll_task,
                _power_monitor_task: power_monitor_task,
                _power_monitor_guard: power_guard,
                _system_accent_task: system_accent_task,
                _system_accent_watcher: system_accent_watcher,
                _system_high_contrast_task: system_high_contrast_task,
                _system_high_contrast_watcher: system_high_contrast_watcher,
                _update_watch_task: update_watch_task,
            },
        };

        // Pre-populate Wave 2 terminal & logging text inputs from persisted configuration.
        if !wb.state.config.terminal.font_features.is_empty() {
            wb.state.terminal_ui.font_features_input =
                TextEditState::new(wb.state.config.terminal.font_features.join(", "));
        }
        if let pawsh_config::AudioBellMode::Custom(ref path) = wb.state.config.terminal.audio_bell {
            wb.state.terminal_ui.audio_bell_path_input =
                TextEditState::new(path.to_string_lossy().into_owned());
        }
        wb.state.terminal_ui.default_log_dir = Some(pawsh_config::LogConfig::default_log_dir(
            wb.state.config_store.root_dir(),
        ));
        wb.state
            .terminal_ui
            .sync_inputs_from_logging(&wb.state.config.logging);
        wb.state.terminal_ui.log_dir_error = wb.format_log_dir_fallback_warning();
        wb.init_external_plugins_bridge();

        if let Some(ref cli_dir) = resolved_cli_cwd {
            wb.record_recent_workspace_folder(cli_dir, cx);
        }
        wb.sync_launch_config_commands();

        // Mount startup panes according to launch mode (Fresh, Restored Workspace, or Adopted Live Tab).
        let primary_cmd_session: Option<SessionId> = match prepared_startup {
            PreparedStartup::Fresh {
                pane_id,
                session_id,
            } => {
                let initial_tab_id = wb.state.active_tab;
                let initial_target = wb
                    .state
                    .sessions
                    .get(&session_id)
                    .map_or_else(|| wb.state.default_local_target(), |m| m.target.clone());
                let initial_size = TerminalSize::default();
                wb.create_and_start_pane(
                    pane_id,
                    session_id,
                    &initial_target,
                    initial_size,
                    true,
                    true,
                    window,
                    cx,
                );
                let mut follow = VecDeque::new();
                wb.broadcast_host_event(
                    &HostEvent::TabOpened {
                        tab_id: initial_tab_id,
                        session_id,
                    },
                    &mut follow,
                    window,
                    cx,
                );
                startup_actions.extend(follow);
                Some(session_id)
            }
            PreparedStartup::Restored {
                panes,
                primary_session_id,
            } => {
                let active_tab_id = wb.state.active_tab;
                let mut announced_tabs = HashSet::new();
                let mut follow = VecDeque::new();
                let mut scrollback_restore_targets: Vec<(String, SessionId, SessionWorkerHandle)> =
                    Vec::new();
                let persist_sb = wb.state.config.workspace.persist_scrollback;
                for (tab_id, spec) in panes {
                    let is_active_tab = tab_id == active_tab_id;
                    let is_focused = is_active_tab
                        && wb
                            .state
                            .tabs
                            .iter()
                            .find(|t| t.id == tab_id)
                            .is_some_and(|t| t.focused_pane == spec.pane_id);
                    wb.create_and_start_pane(
                        spec.pane_id,
                        spec.session_id,
                        &spec.target,
                        TerminalSize::default(),
                        is_focused,
                        is_active_tab,
                        window,
                        cx,
                    );
                    if persist_sb
                        && let Some(worker) = wb.sessions.manager.get(spec.session_id).cloned()
                    {
                        scrollback_restore_targets.push((spec.pane_key, spec.session_id, worker));
                    }
                    if announced_tabs.insert(tab_id) {
                        wb.broadcast_host_event(
                            &HostEvent::TabOpened {
                                tab_id,
                                session_id: spec.session_id,
                            },
                            &mut follow,
                            window,
                            cx,
                        );
                    }
                }
                if !scrollback_restore_targets.is_empty() {
                    let sb_dir = super::scrollback_persistence::scrollback_dir(
                        wb.state.config_store.root_dir(),
                    );
                    let encrypt_sb = wb.state.config.workspace.encrypt_scrollback;
                    cx.spawn(async move |this, cx| {
                        let results = cx
                            .background_executor()
                            .spawn(async move {
                                use super::scrollback_persistence::ScrollbackKeyStore as _;
                                let system_store =
                                    super::scrollback_persistence::SystemScrollbackKeyStore;
                                let key_store =
                                    super::scrollback_persistence::BatchCachedKeyStore::with_process_cache(
                                        &system_store,
                                    );
                                let mut first_error: Option<String> = None;
                                for (pane_key, _sid, worker) in scrollback_restore_targets {
                                    match super::scrollback_persistence::load_pane_scrollback(
                                        &sb_dir, &pane_key, &key_store,
                                    ) {
                                        Ok(Some(bytes)) if !bytes.is_empty() => {
                                            worker.restore_scrollback_ansi(&bytes);
                                        }
                                        Ok(_) => {}
                                        Err(err) => {
                                            tracing::warn!(
                                                pane_key = %pane_key,
                                                %err,
                                                "failed to restore persisted scrollback"
                                            );
                                            if first_error.is_none() {
                                                first_error = Some(err.to_string());
                                            }
                                        }
                                    }
                                }
                                // Pre-warm the process keychain cache off-thread when encryption is
                                // enabled so synchronous window-close flushes never block on IPC.
                                if encrypt_sb
                                    && super::scrollback_persistence::cached_process_key().is_none()
                                    && let Err(err) = key_store.get_or_create_key()
                                {
                                    tracing::warn!(
                                        %err,
                                        "failed to pre-warm scrollback encryption key from OS keychain"
                                    );
                                    if first_error.is_none() {
                                        first_error = Some(err.to_string());
                                    }
                                }
                                first_error
                            })
                            .await;
                        if let Some(err_msg) = results {
                            let _ = this.update(cx, |wb, cx| {
                                if let Some(sid) =
                                    wb.state.active_session_meta().map(|meta| meta.id)
                                {
                                    let msg = if pawsh_core::current_locale()
                                        == pawsh_core::Locale::ZhCn
                                    {
                                        format!("无法恢复已保存的滚动历史：{err_msg}")
                                    } else {
                                        format!("Could not restore saved scrollback: {err_msg}")
                                    };
                                    wb.show_session_notice(
                                        sid,
                                        SessionNotice::warning(msg, 6_500),
                                        cx,
                                    );
                                }
                            });
                        }
                    })
                    .detach();
                }
                wb.broadcast_host_event(
                    &HostEvent::ActiveTabChanged(active_tab_id),
                    &mut follow,
                    window,
                    cx,
                );
                startup_actions.extend(follow);
                primary_session_id
            }
            PreparedStartup::Adopted(transfer) => {
                let adopted_active_id = transfer.active_tab_id;
                let mut sessions_bundle = transfer.sessions;
                let mut opened_events: Vec<(TabId, SessionId)> = Vec::new();
                for entry in transfer.tabs {
                    let tab_id = entry.tab.id;
                    let is_active_tab = tab_id == adopted_active_id;
                    let focused_pane = entry.tab.focused_pane;
                    let leaves = entry.tab.terminal_leaves();
                    if let Some(prog) = entry.progress {
                        wb.state.tab_progress.insert(tab_id, prog);
                    }
                    let mut first_sid = None;
                    for (pid, sid) in leaves {
                        if let Some(bundle) = sessions_bundle.remove(&sid) {
                            if first_sid.is_none() {
                                first_sid = Some(sid);
                            }
                            wb.mount_adopted_pane(
                                tab_id,
                                pid,
                                sid,
                                bundle,
                                is_active_tab && pid == focused_pane,
                                is_active_tab,
                                window,
                                cx,
                            );
                        }
                    }
                    if let Some(sid) = first_sid {
                        opened_events.push((tab_id, sid));
                    }
                }
                if let Some(tab_org_meta) = transfer.tab_org
                    && let Some(provider) = wb
                        .services
                        .plugin_host
                        .services()
                        .get::<Arc<dyn TabOrganizationProvider>>()
                {
                    provider.apply_adopted_tab_metadata(tab_org_meta);
                }
                wb.state.recompute_all_tab_progress();
                wb.sync_all_session_watermarks(cx);
                wb.sync_workspace_hub();
                wb.sync_all_pane_focus_and_visibility(cx);
                wb.sync_window_title(window);
                wb.layout.focus_handle.focus(window, cx);
                let mut follow = VecDeque::new();
                for (tab_id, sid) in opened_events {
                    wb.broadcast_host_event(
                        &HostEvent::TabOpened {
                            tab_id,
                            session_id: sid,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                let mut adopted_progress: Vec<(TabId, PaneId, SessionId, TerminalProgressUpdate)> =
                    Vec::new();
                for tab in &wb.state.tabs {
                    for (pid, sid) in tab.terminal_leaves() {
                        if let Some(prog) = wb.state.sessions.get(&sid).and_then(|m| m.progress)
                            && prog.state != TerminalProgressState::Hidden
                        {
                            adopted_progress.push((tab.id, pid, sid, prog));
                        }
                    }
                }
                for (tab_id, pane_id, session_id, progress) in adopted_progress {
                    wb.broadcast_host_event(
                        &HostEvent::TerminalProgressChanged {
                            session_id,
                            pane_id: Some(pane_id),
                            tab_id: Some(tab_id),
                            progress,
                        },
                        &mut follow,
                        window,
                        cx,
                    );
                }
                wb.broadcast_host_event(
                    &HostEvent::ActiveTabChanged(adopted_active_id),
                    &mut follow,
                    window,
                    cx,
                );
                startup_actions.extend(follow);
                None
            }
        };

        // Ensure OS taskbar progress starts synchronized with this window's live state.
        wb.force_sync_taskbar_progress(window);

        // Apply any actions emitted during plugin startup or CLI flag dispatch.
        if !startup_actions.is_empty() {
            wb.dispatch_host_actions(startup_actions, window, cx);
        }

        // Apply configured initial window modes (`always_on_top`, Quake visor).
        if wb.state.always_on_top {
            window_modes::apply_always_on_top(window, true, &wb.chrome.window_alive, cx);
        }
        if should_own_quake_visor {
            wb.chrome.quake_controller.saved_normal_bounds =
                Some(persisted_bounds_from_window(window));
            wb.sync_quake_global_hotkey(window, cx);
            wb.chrome.quake_controller.mark_shown(Instant::now());
            wb.apply_quake_layout(window, true, cx);
        }

        // Optional `--cmd` startup shell command (skip when `-e`/`--execute` ran directly).
        if !wb.chrome.ephemeral_exec_window
            && let Some(cmd) = cli_opts.initial_command
            && let Some(target_sid) = primary_cmd_session
        {
            let cmd_bytes = format!("{cmd}\r").into_bytes();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let _ = this.update(cx, |wb, _cx| {
                    wb.sessions.manager.write_bytes(target_sid, cmd_bytes);
                });
            })
            .detach();
        }

        // Kick off cached full local profile discovery (vswhere + wsl) off the UI thread.
        wb.discover_local_profiles_in_background(false, cx);
        if wb.should_poll_foreground_process() && wb.state.has_non_osc133_live_local_session() {
            wb.services.fg_cmd_poll_notify.notify_one();
        }
        tracing::info!(
            window_id = %wb.state.window_id,
            tabs = wb.state.tabs.len(),
            active_plugins = wb.services.plugin_host.active_count(),
            locale = ?initial_locale,
            theme = %wb.chrome.theme.palette.id,
            "workbench window initialized"
        );
        wb.sync_window_title(window);
        wb.sync_root_a11y_focus_scope();
        wb.services.updater.notify_workbench_ready();
        wb.sync_update_rollback_a11y();
        if wb.chrome.config_recovery.is_some() {
            wb.announce_config_recovery_alert();
        } else if wb.should_show_unknown_keys_banner() {
            wb.announce_unknown_keys_warning();
        }
        if wb.state.settings_open {
            a11y::push_settings_modal_scope(&mut wb.overlays.a11y, wb.chrome.cached_i18n.locale());
        }
        if wb.state.config.workspace.restore_workspace {
            wb.schedule_workspace_state_save(window, cx);
        }
        if let Some(ref cli_dir) = resolved_cli_cwd {
            Self::probe_repo_workspace_async(cli_dir.clone(), window, cx);
        }

        wb
    }

    fn discover_local_profiles_in_background(
        &mut self,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let rt_handle = self.sessions.manager.runtime().handle().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt_handle.spawn(async move {
            let catalog = if force_refresh {
                pawsh_term::refresh_local_profiles_async().await
            } else {
                pawsh_term::discover_local_profiles_async().await
            };
            let _ = tx.send(catalog);
        });
        let task = cx.spawn(async move |this, cx| {
            let Ok(catalog) = rx.await else {
                return;
            };
            let _ = this.update(cx, |wb, cx| {
                let mut catalog = catalog;
                for profile in &mut catalog.profiles {
                    profile.appearance = wb
                        .state
                        .config
                        .profile_appearances
                        .get(&profile.id)
                        .cloned();
                }
                if wb.state.local_profiles != catalog {
                    wb.state.local_profiles = catalog;
                    sync_local_profile_commands(
                        wb.services.plugin_host.commands_mut(),
                        &wb.state.local_profiles.profiles,
                    );
                    cx.notify();
                }
            });
        });
        self.services.profile_refresh_task = Some(task);
    }

    /// Re-scans local terminal profiles (including `vswhere.exe` and `wsl.exe` on Windows)
    /// on a background thread and updates Core state + dynamic Command Palette entries.
    pub fn refresh_local_profiles_async(&mut self, cx: &mut Context<Self>) {
        self.discover_local_profiles_in_background(true, cx);
    }
}
