//! Unit and headless GPUI integration tests for [PawshWorkbench].

use super::close_confirm::CloseConfirmIntent;
use super::command_guard::SessionCommandLineTracker;
use super::observer_bridge::SessionObserverBridge;
use super::services::{LazySettingsSnapshot, NoticeToastItem};
use super::state::CoreSessionMeta;
use super::window_modes::{QuakeWindowController, SystemTrayController};
use super::*;
use crate::cli::CliLaunchOptions;
use crate::core_settings::{
    SettingsModalMotion, render_core_settings_modal, resolve_active_settings_tab,
};
use crate::logging_init::LogRuntime;
use crate::power_monitor::subscribe_power_monitor;
use crate::session_manager::SessionManager;
use crate::terminal_pane::TerminalPaneView;
use crate::terminal_pane::effects::TerminalVisualEffects;
use crate::updater::{UpdateManager, UpdateStatus};
use crate::workspace_hub::{AppSharedContext, WorkspaceHubState};
use gpui_kit::{
    AppContext, BorrowAppContext, Bounds, ClipboardItem, ElementId, IntoElement, ParentElement,
    Pixels, Point, Render, Styled, canvas, div, point, px, size,
};
use parking_lot::RwLock;
use pawsh_components::{Toast, Tone};
use pawsh_config::{
    AppConfig, ConfigStore, KeybindingsConfig, NewSessionWorkingDirMode, TerminalSettings,
    UiDensity, WindowCloseBehavior, normalize_workspace_folder_path,
};
use pawsh_core::{
    ConnectionState, NoticeLevel, SessionNotice, SplitDirection, SystemHighContrast, TabId,
    ThemeTone, WindowId,
};
use pawsh_motion::{PageTransitionController, PresenceController, PresenceSlot};
use pawsh_plugin_api::{
    PanelDockRegistry, PluginCapabilities, PluginHost, SearchOverlayStore, TabDragPayload,
    WorkspaceHub,
};
use pawsh_ui::{MotionPolicy, ResolvedTheme, UiPlugin};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Instant;
use tokio::sync::Notify;

struct StubMotionPlugin;

impl UiPlugin for StubMotionPlugin {
    fn id(&self) -> PluginId {
        PluginId::new("pawsh.motion.stub")
    }

    fn capabilities(&self) -> PluginCapabilities {
        PluginCapabilities::MOTION_EFFECTS
    }

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        Some(MotionPolicy::balanced())
    }

    fn provide_motion_policy_for(&self, os_reduce_motion: bool) -> Option<MotionPolicy> {
        if os_reduce_motion {
            Some(MotionPolicy::instant())
        } else {
            Some(MotionPolicy::balanced())
        }
    }
}

#[test]
fn resolve_workbench_motion_policy_honors_core_override_and_no_plugin_fallback() {
    // Without any motion plugin (pure Core / --no-default-features), always resolves instant.
    let empty = UiExtensionRegistry::new();
    assert_eq!(
        resolve_workbench_motion_policy(&empty, false, None),
        MotionPolicy::instant()
    );
    assert_eq!(
        resolve_workbench_motion_policy(&empty, false, Some(false)),
        MotionPolicy::instant()
    );
    assert_eq!(
        resolve_workbench_motion_policy(&empty, true, Some(true)),
        MotionPolicy::instant()
    );

    // Verify StubMotionPlugin honors os_reduce_motion directly.
    let stub = StubMotionPlugin;
    assert!(stub.provide_motion_policy_for(false).unwrap().enabled);
    assert!(!stub.provide_motion_policy_for(true).unwrap().enabled);
}

struct AppChromeHarnessView {
    policy: MotionPolicy,
    theme: Arc<ResolvedTheme>,
    ui_ext: UiExtensionRegistry,
    settings_motion: PresenceController,
    settings_pages: PageTransitionController<String>,
    popover_slot: PresenceSlot<OverlayId>,
    notice_slot: PresenceSlot<NoticeToastItem>,
    active_tab: String,
}

impl Render for AppChromeHarnessView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings_progress = self
            .settings_motion
            .tick_with_cx(window, cx, &self.policy, true);
        let settings_phase = self.settings_motion.phase();
        if settings_phase.is_mounted() {
            self.settings_pages.tick_with_cx(window, cx, &self.policy);
        }
        let popover_progress = self.popover_slot.tick_with_cx(window, cx, &self.policy);
        let notice_progress = self.notice_slot.tick_with_cx(window, cx, &self.policy);

        let i18n = global_i18n().snapshot();
        let term_settings = TerminalSettings::default();
        let ui_settings = pawsh_config::UiSettings::default();
        let log_config = pawsh_config::LogConfig::default();
        let update_settings = pawsh_config::UpdateSettings::default();
        let update_snap = crate::updater::UpdateSnapshot {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            platform: crate::updater::RuntimePlatform::current(),
            install_kind: crate::updater::InstallKind::Development,
            repo: String::new(),
            releases_url: String::new(),
            status: UpdateStatus::Idle,
            banner_dismissed_version: None,
            rollback_notice: None,
        };
        let term_ui = crate::core_settings::CoreTerminalUiState::default();
        let catalog = pawsh_term::LocalProfileCatalog::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let tab_id = TabId::new();
        let tabs = vec![TabSummary {
            id: tab_id,
            title: "Shell".to_string(),
            transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: None,
            has_custom_title: false,
            is_plugin_view: false,
            running_command: None,
        }];
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &self.theme,
            motion: &self.policy,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: ui_settings.active_sessions_display,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &tabs,
            active_tab: tab_id,
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: window.viewport_size(),
            active_overlay: None,
            active_popover: self.popover_slot.target(),
            settings_open: self.settings_motion.target_open(),
            active_settings_tab: Some(self.active_tab.as_str()),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: cx.reduce_motion(),
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let sink = host_action_sink(|_, _, _| {});
        let search_cb: CoreSettingsSearchCallback = Rc::new(|_, _, _| {});
        let term_cb: CoreTerminalCallback = Rc::new(|_, _, _| {});
        let kb_cb: CoreKeybindingsCallback = Rc::new(|_, _, _| {});
        let plugins_cb: CorePluginsCallback = Rc::new(|_, _, _| {});
        let ws_cb: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
        let upd_cb: CoreUpdateCallback = Rc::new(|_, _, _| {});
        let search_ui = crate::core_settings::CoreSettingsSearchUiState::default();
        let kb_ui = crate::core_settings::CoreKeybindingsUiState::default();
        let plugins_ui = crate::core_settings::CorePluginsUiState::default();
        let ws_ui = crate::core_settings::CoreWorkspaceUiState::default();
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = pawsh_config::WorkspaceSettings::default();
        let win_cfg = pawsh_config::WindowSettings::default();
        let empty_progress = HashMap::new();

        let mut root = div().size_full().relative().flex().flex_col().child(
            titlebar::render_core_titlebar_with_drag(
                &view,
                &mut self.ui_ext,
                window,
                self.popover_slot.target().is_some(),
                false,
                false,
                false,
                &empty_progress,
                None,
                None,
                &[],
                &sink,
            ),
        );

        if settings_phase.is_mounted() {
            let bundle_ui = crate::core_settings::CoreSettingsBundleUiState::default();
            let bundle_cb: crate::core_settings::CoreSettingsBundleCallback = Rc::new(|_, _, _| {});
            let modal_motion = SettingsModalMotion {
                presence_phase: settings_phase,
                presence_progress: settings_progress,
                page_transition: &self.settings_pages,
            };
            root = root.child(render_core_settings_modal(
                &self.active_tab,
                &modal_motion,
                &search_ui,
                &term_ui,
                &kb_ui,
                &plugins_ui,
                &ws_ui,
                &bundle_ui,
                (1240, 780),
                &kb_cfg,
                &[],
                &ws_cfg,
                &win_cfg,
                &ui_settings,
                &log_config,
                Path::new("."),
                &catalog,
                &update_snap,
                &update_settings,
                &view,
                &self.ui_ext,
                &sink,
                &search_cb,
                &term_cb,
                &kb_cb,
                &plugins_cb,
                &ws_cb,
                &upd_cb,
                &bundle_cb,
            ));
        }

        if self.popover_slot.rendered().is_some() {
            let recent_ws = pawsh_config::RecentWorkspacesState::default();
            let popover_cwd = state::PopoverWorkingDirSelection::Default;
            root = root.child(titlebar::render_local_profiles_popover(
                &catalog,
                None,
                &recent_ws,
                &popover_cwd,
                None,
                (self.popover_slot.phase(), popover_progress),
                &view,
                &sink,
            ));
        }

        if let Some(item) = self.notice_slot.rendered().cloned() {
            root = root.child(
                Toast::new(
                    ElementId::from(("test-notice", item.seq)),
                    item.message,
                    &self.theme.components,
                )
                .tone(Tone::Success)
                .presence(self.notice_slot.phase(), notice_progress)
                .motion(self.policy),
            );
        }

        root
    }
}

#[gpui_kit::test]
fn app_chrome_settings_popover_and_toast_animate_and_snap_cleanly_across_policies(
    cx: &mut gpui_kit::TestAppContext,
) {
    // 1. Ultra policy: modal enter/exit, vertical page transition, popover & toast slots work.
    let ultra = MotionPolicy::ultra();
    cx.update(|cx| {
        cx.set_global(ultra);
        cx.set_reduce_motion(false);
    });
    let win = cx.open_window(size(px(960.0), px(640.0)), move |_, _| {
        AppChromeHarnessView {
            policy: ultra,
            theme: ResolvedTheme::core_default(),
            ui_ext: UiExtensionRegistry::new(),
            settings_motion: PresenceController::for_overlay(false, &ultra),
            settings_pages: PageTransitionController::new(
                crate::core_settings::TAB_TERMINAL.to_string(),
            ),
            popover_slot: PresenceSlot::new(&ultra),
            notice_slot: PresenceSlot::new(&ultra),
            active_tab: crate::core_settings::TAB_TERMINAL.to_string(),
        }
    });
    cx.run_until_parked();

    // Open Settings modal, switch tab Terminal -> Plugins, open Local Profiles popover, show Toast.
    win.update(cx, |v, _, cx| {
        let now = cx.background_executor().now();
        v.settings_motion.set_open_at(true, now);
        v.active_tab = crate::core_settings::TAB_PLUGINS.to_string();
        v.settings_pages.transition_to(
            v.active_tab.clone(),
            TransitionDirection::Forward,
            &v.policy,
            now,
        );
        v.popover_slot.set_target(
            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
            now,
            &v.policy,
        );
        v.notice_slot.set_target(
            Some(NoticeToastItem {
                seq: 1,
                message: "Reconnected".to_string(),
                level: NoticeLevel::Success,
            }),
            now,
            &v.policy,
        );
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();

    // Advance time until settled.
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    win.update(cx, |v, _, _| {
        assert_eq!(
            v.settings_motion.phase(),
            pawsh_motion::PresencePhase::Entered
        );
        assert!(!v.settings_pages.is_transitioning());
        assert!(v.popover_slot.rendered().is_some());
        assert!(v.notice_slot.rendered().is_some());
    })
    .unwrap();

    // Close Settings, Popover, and Toast -> remain mounted while exiting, then unmount cleanly!
    win.update(cx, |v, _, cx| {
        let now = cx.background_executor().now();
        v.settings_motion.set_open_at(false, now);
        v.popover_slot.set_target(None, now, &v.policy);
        v.notice_slot.set_target(None, now, &v.policy);
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |v, _, _| {
        assert!(v.settings_motion.phase().is_exiting());
        assert!(v.popover_slot.is_exiting());
        assert!(v.notice_slot.is_exiting());
    })
    .unwrap();

    for _ in 0..45 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }
    win.update(cx, |v, _, _| {
        assert!(!v.settings_motion.phase().is_mounted());
        assert!(v.popover_slot.rendered().is_none());
        assert!(v.notice_slot.rendered().is_none());
    })
    .unwrap();

    // 2. Off / Instant policy: immediate snaps with zero animation frames!
    let off = MotionPolicy::instant();
    cx.update(|cx| {
        cx.set_global(off);
        cx.set_reduce_motion(true);
    });
    let off_win = cx.open_window(size(px(960.0), px(640.0)), move |_, _| {
        AppChromeHarnessView {
            policy: off,
            theme: ResolvedTheme::core_default(),
            ui_ext: UiExtensionRegistry::new(),
            settings_motion: PresenceController::for_overlay(false, &off),
            settings_pages: PageTransitionController::new(
                crate::core_settings::TAB_TERMINAL.to_string(),
            ),
            popover_slot: PresenceSlot::new(&off),
            notice_slot: PresenceSlot::new(&off),
            active_tab: crate::core_settings::TAB_TERMINAL.to_string(),
        }
    });
    cx.run_until_parked();

    off_win
        .update(cx, |v, _, cx| {
            let now = cx.background_executor().now();
            v.settings_motion.set_open_at(true, now);
            v.popover_slot.set_target(
                Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
                now,
                &v.policy,
            );
            v.notice_slot.set_target(
                Some(NoticeToastItem {
                    seq: 2,
                    message: "Instant".to_string(),
                    level: NoticeLevel::Info,
                }),
                now,
                &v.policy,
            );
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    let off_frames = off_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(off_frames, 0, "Off policy must schedule 0 animation frames");
}

impl PawshWorkbench {
    pub(super) fn new_split_for_test(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Self, PaneId, SessionId, PaneId, SessionId) {
        let config_store =
            ConfigStore::at_dir(std::env::temp_dir().join("pawsh-workbench-reentrancy-test"));
        let mut config = AppConfig::default();
        config.logging.enabled = false;
        config.update.auto_check = false;

        let (sessions, _control_rx) =
            SessionManager::new().expect("failed to initialize test Tokio runtime");
        let log_dir = config.logging.effective_log_dir(config_store.root_dir());
        let log_runtime = LogRuntime::noop(log_dir, false);
        let updater = UpdateManager::new(
            Arc::clone(sessions.runtime()),
            config_store.root_dir(),
            &config.update,
            true,
        );
        let (_power_rx, power_guard) = subscribe_power_monitor(sessions.runtime().handle());
        let workspace_hub = Arc::new(WorkspaceHubState::new());
        let plugin_host = PluginHost::with_global_i18n();
        let ui_extensions = UiExtensionRegistry::new();

        let motion = MotionPolicy::instant();
        cx.set_global(motion);
        cx.set_reduce_motion(true);
        Self::ensure_terminal_advanced_action_handler(cx);
        let theme = ResolvedTheme::core_default();
        let focus_handle = cx.focus_handle();
        let (mut state, pane_1, session_1) =
            CoreState::new(config_store, config.clone(), false, None);

        let pane_2 = PaneId::new();
        let session_2 = SessionId::new();
        let initial_size = TerminalSize::default();
        let target = state.default_local_target();
        let meta_2 = CoreSessionMeta::new(session_2, target, initial_size);
        state.sessions.insert(session_2, meta_2);
        let split_ok =
            state.tabs[0]
                .layout
                .split_pane(pane_1, SplitDirection::Horizontal, pane_2, session_2);
        assert!(split_ok, "expected initial layout split to succeed");
        state.tabs[0].focused_pane = pane_2;

        let settings_motion = PresenceController::for_overlay(false, &motion);
        let close_confirm_motion = PresenceController::for_overlay(false, &motion);
        let initial_tab_slug =
            resolve_active_settings_tab(&state.active_settings_tab, &ui_extensions).to_string();
        let settings_page_transition = PageTransitionController::new(initial_tab_slug);
        let popover_slot = PresenceSlot::new(&motion);
        let overlay_slot = PresenceSlot::new(&motion);
        let notice_slot = PresenceSlot::new(&motion);

        let appearance_sub = cx.observe_window_appearance(window, |_, _, _| {});
        let activation_sub = cx.observe_window_activation(window, |_, _, _| {});
        let bounds_sub = cx.observe_window_bounds(window, |_, _, _| {});
        let control_pump_task = cx.spawn(async move |_, _| {});
        let observer_line_pump_task = cx.spawn(async move |_, _| {});
        let observer_interest_task = cx.spawn(async move |_, _| {});
        let fg_cmd_poll_task = cx.spawn(async move |_, _| {});
        let power_monitor_task = cx.spawn(async move |_, _| {});
        let system_accent_task = cx.spawn(async move |_, _| {});
        let system_high_contrast_task = cx.spawn(async move |_, _| {});
        let (observer_bridge, observer_line_queue) = SessionObserverBridge::new(
            Arc::clone(sessions.runtime()),
            Arc::clone(plugin_host.output_observers()),
        );

        a11y::ensure_a11y_i18n_registered();
        let a11y = A11yController::new(state.active_window_title(), global_i18n().locale());
        a11y.attach_gpui_window(window);
        let a11y_active_hint = Arc::new(AtomicBool::new(a11y.is_active()));
        let cached_i18n_rev = global_i18n().revision();
        let cached_i18n = global_i18n().snapshot();
        let initial_config_recovery = state.config_store.recovery_state();

        let mut wb = Self {
            state,
            sessions: SessionsState {
                manager: sessions,
                pane_views: HashMap::new(),
                desktop_pane_views: HashMap::new(),
                workers_map: Arc::new(RwLock::new(HashMap::new())),
                command_line_tracker: SessionCommandLineTracker::new(),
                active_transfer: None,
                pending_drop_upload: HashMap::new(),
                auto_close_sessions: HashSet::new(),
                active_highlighter: None,
                highlighter_mirror: Arc::new(RwLock::new(None)),
                observer_bridge,
                observer_line_queue,
                #[cfg(feature = "external-plugins")]
                external_terminal_snapshot: Arc::new(RwLock::new(
                    external_ui::ExternalTerminalSessionSnapshot::default(),
                )),
            },
            layout: LayoutState {
                focus_handle,
                ime_marked_text: String::new(),
                ime_marked_selected_utf16: 0..0,
                last_window_bounds: window.bounds(),
                last_viewport_size: window.viewport_size(),
                last_normal_window_size: (
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_WIDTH,
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_HEIGHT,
                ),
                window_size_dirty: false,
                core_tab_drag_indicator: None,
                active_tab_drag: None,
                split_drop_preview: None,
                split_drop_motion: window_drag::SplitPreviewMotion::new(),
                panel_dock_registry: Arc::new(PanelDockRegistry::new()),
                last_drawer_animating: false,
                plugin_blocks_terminal_ime: false,
                last_terminal_ime_focus: None,
                test_ime_switch_count: 0,
            },
            chrome: ChromeState {
                theme: Arc::clone(&theme),
                motion,
                os_reduce_motion: true,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                system_high_contrast: SystemHighContrast::inactive(),
                visual_effects: TerminalVisualEffects::default(),
                backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
                cached_i18n,
                cached_i18n_rev,
                quake_controller: QuakeWindowController::new(false),
                system_tray: SystemTrayController::new(),
                window_alive: Arc::new(AtomicBool::new(true)),
                native_hwnd: window_drag::resolve_window_native_hwnd(window),
                window_active: true,
                force_closing: false,
                ephemeral_exec_window: false,
                initial_reveal_duration: None,
                notice_slot,
                notice_seq: 0,
                last_applied_taskbar_progress: None,
                plugin_window_revision: 0,
                config_recovery: initial_config_recovery,
                config_recovery_busy: false,
                config_load_report: pawsh_config::ConfigLoadReport::default(),
                unknown_keys_dismissed_sig: None,
                cached_workspace_summaries_key: None,
                cached_tab_summaries: Vec::new(),
                cached_all_sessions: Vec::new(),
                cached_active_session_key: None,
                cached_active_session: None,
                cached_plugin_descriptors: Vec::new(),
            },
            overlays: OverlayState {
                settings_motion,
                settings_page_transition,
                close_confirm_open: false,
                close_confirm_intent: CloseConfirmIntent::CloseWindow,
                close_confirm_remember: false,
                close_confirm_motion,
                command_guard_pending: None,
                command_guard_motion: PresenceController::for_overlay(false, &motion),
                mcp_approval_pending: None,
                mcp_approval_queue: VecDeque::new(),
                mcp_approval_motion: PresenceController::for_overlay(false, &motion),
                mcp_approval_timer_task: None,
                mcp_approval_seq: 0,
                plugin_permission_motion: PresenceController::for_overlay(false, &motion),
                #[cfg(feature = "external-plugins")]
                pending_staged_plugin: None,
                external_drawer: None,
                transfer_modal_motion: PresenceController::for_overlay(false, &motion),
                profile_editor: None,
                history_overlay: None,
                history_overlay_motion: PresenceController::for_overlay(false, &motion),
                clear_history_confirm_open: false,
                clear_history_confirm_motion: PresenceController::for_overlay(false, &motion),
                save_launch_config_modal: None,
                save_launch_config_motion: PresenceController::for_overlay(false, &motion),
                workspace_trust_modal: None,
                workspace_trust_motion: PresenceController::for_overlay(false, &motion),
                manage_launch_configs_open: false,
                manage_launch_configs_motion: PresenceController::for_overlay(false, &motion),
                settings_bundle_ui: crate::core_settings::CoreSettingsBundleUiState::default(),
                popover_slot,
                overlay_slot,
                last_has_interactive_overlay: false,
                search_overlay_store: Arc::new(SearchOverlayStore::new()),
                a11y,
                a11y_window_attached: false,
                a11y_active_hint,
            },
            services: ServicesState {
                plugin_host,
                ui_extensions,
                history_service: pawsh_core::HistoryService::in_memory_seeded(Vec::new()),
                launch_configs_state: Arc::new(RwLock::new(
                    launch_configs::LaunchConfigsSharedState::default(),
                )),
                workspace_hub,
                log_runtime,
                updater,
                settings_snapshot_mirror: Arc::new(RwLock::new(LazySettingsSnapshot::new(
                    config.clone(),
                ))),
                keybindings_snapshot_mirror: Arc::new(RwLock::new((
                    KeybindingsConfig::default(),
                    Vec::new(),
                ))),
                cached_keybinding_conflicts: Vec::new(),
                last_sync_config_hash: None,
                last_sync_baseline_config: Some(config.clone()),
                suppress_config_saved_event: false,
                fg_cmd_poll_notify: Arc::new(Notify::new()),
                recent_workspaces_dirty: false,
                last_seen_shared_rev: 0,
                last_seen_locale_rev: 0,
                last_seen_appearance_rev: 0,
                last_seen_titlebar_buttons_rev: 0,
                last_seen_panel_docks_rev: 0,
                last_seen_plugin_config_rev: 0,
                last_seen_config_watch_rev: 0,
                last_seen_tab_transfer_rev: 0,
                last_seen_recent_workspaces_rev: 0,
                #[cfg(feature = "external-plugins")]
                last_seen_external_plugins_rev: 0,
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
                quake_blur_recheck_task: None,
                _appearance_sub: appearance_sub,
                _activation_sub: activation_sub,
                _bounds_sub: bounds_sub,
                _global_sub: None,
                _control_pump_task: control_pump_task,
                _observer_line_pump_task: observer_line_pump_task,
                _observer_interest_task: observer_interest_task,
                _fg_cmd_poll_task: fg_cmd_poll_task,
                _power_monitor_task: power_monitor_task,
                _power_monitor_guard: power_guard,
                _system_accent_task: system_accent_task,
                _system_accent_watcher: None,
                _system_high_contrast_task: system_high_contrast_task,
                _system_high_contrast_watcher: None,
                _update_watch_task: None,
            },
        };

        for (pid, sid, focused) in [(pane_1, session_1, false), (pane_2, session_2, true)] {
            let sink = Self::make_action_sink(cx);
            let on_size_changed = Some(Self::make_size_changed_callback(cx));
            let on_file_hover = Some(Self::make_file_hover_callback(cx));
            let on_overlay_sync = Some(Self::make_overlay_sync_callback(cx));
            let on_a11y_event = Some(Self::make_a11y_event_callback(cx));
            let a11y_active_hint = Arc::clone(&wb.overlays.a11y_active_hint);
            let pane_theme = Arc::clone(&theme);
            let term_settings = config.terminal.clone();
            let pane_entity = cx.new(|cx| {
                let mut pane = TerminalPaneView::new(
                    pid,
                    sid,
                    initial_size,
                    pane_theme,
                    term_settings,
                    false,
                    motion,
                    focused,
                    true,
                    sink,
                    on_size_changed,
                    cx,
                );
                pane.set_is_local(false);
                pane.set_on_file_hover(on_file_hover);
                pane.set_on_overlay_sync(on_overlay_sync);
                pane.set_on_a11y_event(a11y_active_hint, on_a11y_event);
                pane
            });
            wb.sessions.pane_views.insert(pid, pane_entity);
        }
        wb.sync_root_a11y_focus_scope();

        (wb, pane_1, session_1, pane_2, session_2)
    }
}

#[gpui_kit::test]
fn clicking_split_pane_from_leased_terminal_pane_does_not_double_lease(
    cx: &mut gpui_kit::TestAppContext,
) {
    let mut ids = None;
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (pane_1_id, _session_1, pane_2_id, _session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    let (pane_1, pane_2) = win
        .update(cx, |wb, _window, cx| {
            wb.set_active_popover(Some(OverlayId::new("test.popover")), cx);
            (
                wb.sessions.pane_views[&pane_1_id].clone(),
                wb.sessions.pane_views[&pane_2_id].clone(),
            )
        })
        .unwrap();
    cx.run_until_parked();

    win.update(cx, |_, _, cx| {
        assert!(!pane_1.read(cx).is_focused_for_test());
        assert!(pane_2.read(cx).is_focused_for_test());
        assert!(pane_1.read(cx).is_scroll_suppressed_for_test());
        assert!(pane_2.read(cx).is_scroll_suppressed_for_test());
    })
    .unwrap();

    // Click pane_1 while pane_1 is mutably leased (mirrors TerminalPaneView::on_mouse_down).
    win.update(cx, |_, window, cx| {
        pane_1.update(cx, |pane, cx| pane.simulate_left_click_for_test(window, cx));
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, _window, cx| {
        assert_eq!(
            wb.state.active_pane_and_session().map(|(pid, _)| pid),
            Some(pane_1_id)
        );
        assert!(wb.state.active_popover.is_none());
        assert!(pane_1.read(cx).is_focused_for_test());
        assert!(!pane_2.read(cx).is_focused_for_test());
        assert!(!pane_1.read(cx).is_scroll_suppressed_for_test());
        assert!(!pane_2.read(cx).is_scroll_suppressed_for_test());
    })
    .unwrap();

    // Click pane_2 while pane_2 is mutably leased and verify focus switches cleanly back.
    win.update(cx, |_, window, cx| {
        pane_2.update(cx, |pane, cx| pane.simulate_left_click_for_test(window, cx));
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, _window, cx| {
        assert_eq!(
            wb.state.active_pane_and_session().map(|(pid, _)| pid),
            Some(pane_2_id)
        );
        assert!(!pane_1.read(cx).is_focused_for_test());
        assert!(pane_2.read(cx).is_focused_for_test());
    })
    .unwrap();
}

#[gpui_kit::test]
fn pane_callbacks_defer_without_double_leasing_workbench(cx: &mut gpui_kit::TestAppContext) {
    let mut ids = None;
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (pane_1_id, session_1, _pane_2_id, _session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    let resized = TerminalSize {
        cols: 120,
        rows: 40,
        ..TerminalSize::default()
    };
    // Invoke on_size_changed, on_file_hover, and on_overlay_sync while PawshWorkbench is leased.
    win.update(cx, |wb, window, cx| {
        let pane_1 = wb.sessions.pane_views[&pane_1_id].clone();
        pane_1.update(cx, |pane, cx| {
            pane.fire_callbacks_for_test(resized, window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, _window, _cx| {
        assert_eq!(wb.state.sessions[&session_1].size, resized);
    })
    .unwrap();
}

#[gpui_kit::test]
fn terminal_advanced_actions_dispatch_from_active_window_and_sync_panes(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::terminal_tab::{TerminalAdvancedAction, dispatch_advanced_action};
    use crate::workbench::actions::{CopySelection, PasteClipboard};
    use pawsh_config::{AudioBellMode, ClipboardReadPolicy};
    use std::path::PathBuf;

    let mut ids = None;
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (pane_1_id, _session_1, pane_2_id, _session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    // Dispatch Wave 2 advanced actions while `window` is actively borrowed (mirrors real UI clicks).
    let custom_bell_path = PathBuf::from("custom-bell.wav");
    let custom_bell_for_dispatch = custom_bell_path.clone();
    win.update(cx, |_wb, window, cx| {
        dispatch_advanced_action(TerminalAdvancedAction::SetFontLigatures(true), window, cx);
        dispatch_advanced_action(
            TerminalAdvancedAction::SetFontFeatures(vec!["calt".into(), "ss01".into()]),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetClipboardReadPolicy(ClipboardReadPolicy::Prompt),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetPasteConfirmMultiline(false),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetPasteMultilineThreshold(7),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(true),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(false),
            window,
            cx,
        );
        dispatch_advanced_action(
            TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::System),
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, _window, cx| {
        let term = &wb.state.config.terminal;
        assert!(term.font_ligatures);
        assert_eq!(term.font_features, vec!["calt", "ss01"]);
        assert_eq!(term.clipboard_read_policy, ClipboardReadPolicy::Prompt);
        assert!(!term.paste_safety.confirm_multiline);
        assert_eq!(term.paste_safety.multiline_threshold, 7);
        assert!(term.paste_safety.skip_when_bracketed_paste);
        assert!(!term.paste_safety.always_confirm_in_protected_env);
        assert_eq!(term.audio_bell, AudioBellMode::System);

        for pid in [pane_1_id, pane_2_id] {
            let pane_term = wb.sessions.pane_views[&pid]
                .read(cx)
                .terminal_settings_for_test();
            assert!(pane_term.font_ligatures);
            assert_eq!(pane_term.font_features, vec!["calt", "ss01"]);
            assert_eq!(pane_term.clipboard_read_policy, ClipboardReadPolicy::Prompt);
            assert!(!pane_term.paste_safety.confirm_multiline);
            assert_eq!(pane_term.paste_safety.multiline_threshold, 7);
            assert!(pane_term.paste_safety.skip_when_bracketed_paste);
            assert!(!pane_term.paste_safety.always_confirm_in_protected_env);
        }
    })
    .unwrap();

    // Verify custom audio bell dispatch and input focus / blur / seeding behavior.
    win.update(cx, |_wb, window, cx| {
        dispatch_advanced_action(
            TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(
                custom_bell_for_dispatch,
            )),
            window,
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        assert_eq!(
            wb.state.config.terminal.audio_bell,
            AudioBellMode::Custom(custom_bell_path.clone())
        );
        assert_eq!(
            wb.state.terminal_ui.audio_bell_path_input.text(),
            "custom-bell.wav"
        );

        // Clearing backing input while unfocused and then focusing must re-seed from config.
        wb.state.terminal_ui.font_features_input.clear();
        wb.state.terminal_ui.audio_bell_path_input.clear();
        wb.state.settings_open = true;
        wb.state.active_settings_tab = crate::core_settings::TAB_TERMINAL.to_string();

        wb.handle_terminal_advanced_action(
            &TerminalAdvancedAction::SetFontFeaturesInputFocus(true),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.font_features_focused);
        assert_eq!(
            wb.state.terminal_ui.font_features_input.text(),
            "calt, ss01"
        );

        // Copy & Paste inside font_features_input.
        wb.state
            .terminal_ui
            .font_features_input
            .set_selection(Some(0), 4);
        wb.act_copy(&CopySelection, window, cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("calt")
        );
        cx.write_to_clipboard(ClipboardItem::new_string("liga".to_string()));
        wb.act_paste(&PasteClipboard, window, cx);
        assert_eq!(
            wb.state.terminal_ui.font_features_input.text(),
            "liga, ss01"
        );

        // Switching focus to font_input clears font_features_focused.
        wb.handle_core_terminal_action(
            crate::core_settings::CoreTerminalAction::SetFontInputFocus(true),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.font_input_focused);
        assert!(!wb.state.terminal_ui.font_features_focused);

        // Focus audio bell path re-seeds from config and supports Copy & Paste.
        wb.handle_terminal_advanced_action(
            &TerminalAdvancedAction::SetAudioBellPathInputFocus(true),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.audio_bell_path_focused);
        assert!(!wb.state.terminal_ui.font_input_focused);
        assert_eq!(
            wb.state.terminal_ui.audio_bell_path_input.text(),
            "custom-bell.wav"
        );
        wb.state
            .terminal_ui
            .audio_bell_path_input
            .set_selection(Some(0), 6);
        wb.act_copy(&CopySelection, window, cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("custom")
        );
        cx.write_to_clipboard(ClipboardItem::new_string("ding".to_string()));
        wb.act_paste(&PasteClipboard, window, cx);
        assert_eq!(
            wb.state.terminal_ui.audio_bell_path_input.text(),
            "ding-bell.wav"
        );

        // Switching audio bell to Off clears focus on the hidden custom path input.
        wb.handle_terminal_advanced_action(
            &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Off),
            window,
            cx,
        );
        assert!(!wb.state.terminal_ui.audio_bell_path_focused);

        // Toggling font ligatures off clears focus on the disabled font features input.
        wb.handle_terminal_advanced_action(
            &TerminalAdvancedAction::SetFontFeaturesInputFocus(true),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.font_features_focused);
        wb.handle_terminal_advanced_action(
            &TerminalAdvancedAction::SetFontLigatures(false),
            window,
            cx,
        );
        assert!(!wb.state.config.terminal.font_ligatures);
        assert!(!wb.state.terminal_ui.font_features_focused);
    })
    .unwrap();
}

#[gpui_kit::test]
fn custom_log_dir_settings_live_switch_validation_and_reset(cx: &mut gpui_kit::TestAppContext) {
    use crate::core_settings::CoreTerminalAction;
    use crate::workbench::actions::{CopySelection, PasteClipboard};

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        let root_dir = wb.state.config_store.root_dir().to_path_buf();
        let default_dir = pawsh_config::LogConfig::default_log_dir(&root_dir);
        assert_eq!(wb.state.config.logging.log_dir, None);
        assert_eq!(wb.services.log_runtime.log_dir(), default_dir);

        wb.state.settings_open = true;
        wb.state.active_settings_tab = crate::core_settings::TAB_TERMINAL.to_string();

        // 1. Live-switch to a nested custom directory (created on demand).
        let custom_dir = root_dir.join("custom-logs").join("nested");
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetLogDir(Some(custom_dir.clone())),
            window,
            cx,
        );
        assert_eq!(wb.state.config.logging.log_dir, Some(custom_dir.clone()));
        assert_eq!(wb.services.log_runtime.log_dir(), custom_dir);
        assert!(custom_dir.is_dir());
        assert_eq!(
            wb.state.terminal_ui.log_dir_input.text(),
            custom_dir.to_string_lossy()
        );
        assert!(!wb.state.terminal_ui.log_dir_dirty);
        assert!(wb.state.terminal_ui.log_dir_error.is_none());
        assert!(wb.state.terminal_ui.log_dir_status.is_some());

        // 2. Invalid path (existing regular file) fails cleanly without clobbering active dir.
        let blocking_file = root_dir.join("log-dir-blocker.txt");
        std::fs::write(&blocking_file, b"not a directory").unwrap();
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetLogDir(Some(blocking_file.clone())),
            window,
            cx,
        );
        assert_eq!(wb.state.config.logging.log_dir, Some(custom_dir.clone()));
        assert_eq!(wb.services.log_runtime.log_dir(), custom_dir);
        assert!(wb.state.terminal_ui.log_dir_dirty);
        assert!(wb.state.terminal_ui.log_dir_error.is_some());
        assert!(wb.state.terminal_ui.log_dir_status.is_none());
        assert_eq!(
            wb.state.terminal_ui.log_dir_input.text(),
            blocking_file.to_string_lossy()
        );

        // 3. Focus, Copy/Paste, Clear, and mutual exclusion with font_input.
        wb.handle_core_terminal_action(CoreTerminalAction::SetLogDirInputFocus(true), window, cx);
        assert!(wb.state.terminal_ui.log_dir_focused);
        wb.handle_core_terminal_action(CoreTerminalAction::ClearLogDirInput, window, cx);
        assert!(wb.state.terminal_ui.log_dir_input.is_empty());
        assert!(wb.state.terminal_ui.log_dir_error.is_none());

        cx.write_to_clipboard(ClipboardItem::new_string("alt-logs".to_string()));
        wb.act_paste(&PasteClipboard, window, cx);
        assert_eq!(wb.state.terminal_ui.log_dir_input.text(), "alt-logs");
        wb.state.terminal_ui.log_dir_input.set_selection(Some(0), 3);
        wb.act_copy(&CopySelection, window, cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("alt")
        );

        wb.handle_core_terminal_action(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        assert!(wb.state.terminal_ui.font_input_focused);
        assert!(!wb.state.terminal_ui.log_dir_focused);

        // 4. Reset to default switches live back to `<config_root>/logs`.
        wb.handle_core_terminal_action(CoreTerminalAction::ResetLogDir, window, cx);
        assert_eq!(wb.state.config.logging.log_dir, None);
        assert_eq!(wb.services.log_runtime.log_dir(), default_dir);
        assert!(wb.state.terminal_ui.log_dir_input.is_empty());
        assert!(!wb.state.terminal_ui.log_dir_dirty);
        assert!(wb.state.terminal_ui.log_dir_error.is_none());
        assert!(wb.state.terminal_ui.log_dir_status.is_some());
    })
    .unwrap();
}

struct NoopTestTransport {
    session_id: SessionId,
    target: SessionTarget,
    closed: Arc<AtomicBool>,
}

impl pawsh_core::SessionTransport for NoopTestTransport {
    fn session_id(&self) -> SessionId {
        self.session_id
    }

    fn target(&self) -> &SessionTarget {
        &self.target
    }

    fn start<'life0, 'async_trait>(
        &'life0 mut self,
        _initial_size: TerminalSize,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = Result<pawsh_core::TransportStreams, pawsh_core::TransportError>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let (out_tx, output_rx) = tokio::sync::mpsc::channel(4);
            let (ctrl_tx, control_rx) = tokio::sync::mpsc::unbounded_channel();
            tokio::spawn(async move {
                let _keep = (out_tx, ctrl_tx);
                tokio::time::sleep(Duration::from_secs(30)).await;
            });
            Ok(pawsh_core::TransportStreams {
                output_rx,
                control_rx,
            })
        })
    }

    fn write<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _data: &'life1 [u8],
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn resize<'life0, 'async_trait>(
        &'life0 self,
        _size: TerminalSize,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { Ok(()) })
    }

    fn close<'life0, 'async_trait>(
        &'life0 self,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<(), pawsh_core::TransportError>> + Send + 'async_trait>,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        self.closed.store(true, Ordering::SeqCst);
        Box::pin(async move { Ok(()) })
    }
}

impl PawshWorkbench {
    pub(super) fn new_multiwindow_for_test(
        hub: &Arc<WorkspaceHubState>,
        runtime: &Arc<tokio::runtime::Runtime>,
        config_dir: PathBuf,
        num_tabs: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (
        Self,
        Vec<(TabId, PaneId, SessionId)>,
        HashMap<SessionId, Arc<AtomicBool>>,
    ) {
        let config_store = ConfigStore::at_dir(config_dir);
        let mut config = AppConfig::default();
        config.logging.enabled = false;
        config.update.auto_check = false;
        config.workspace.restore_workspace = true;
        config.ui.window_close_behavior = WindowCloseBehavior::ExitImmediately;

        let (sessions, _control_rx) =
            SessionManager::with_runtime_and_hub(Arc::clone(runtime), Arc::clone(hub));
        let log_dir = config.logging.effective_log_dir(config_store.root_dir());
        let log_runtime = LogRuntime::noop(log_dir, false);
        let updater = UpdateManager::new(
            Arc::clone(runtime),
            config_store.root_dir(),
            &config.update,
            true,
        );
        let hub_tx = hub.ensure_control_router(runtime);
        let (_power_rx, power_guard) = subscribe_power_monitor(runtime.handle());
        let plugin_host = PluginHost::with_global_i18n();
        let trait_arc: Arc<dyn WorkspaceHub> = hub.clone();
        plugin_host.services().register_core(Arc::new(trait_arc));
        let ui_extensions = UiExtensionRegistry::new();

        if !cx.has_global::<AppSharedContext>() {
            cx.set_global(AppSharedContext {
                revision: 0,
                locale_revision: 0,
                appearance_revision: 0,
                plugin_config_revision: 0,
                config_watch_revision: 0,
                last_config_watch_event: None,
                tab_transfer_revision: 0,
                recent_workspaces_revision: 0,
                #[cfg(feature = "external-plugins")]
                external_plugins_revision: 0,
                shared_motion_policy: None,
                ui_reduce_motion: Some(true),
                shared_ui_scale: 1.0,
                shared_ui_density: UiDensity::Comfortable,
                titlebar_buttons_revision: 0,
                shared_hidden_titlebar_buttons: Vec::new(),
                panel_docks_revision: 0,
                shared_plugin_panel_docks: std::collections::BTreeMap::new(),
                shared_system_accent: None,
                shared_system_high_contrast: SystemHighContrast::inactive(),
                shared_plugin_configs: HashMap::new(),
                runtime: Arc::clone(runtime),
                workspace_hub: Arc::clone(hub),
                log_runtime: Arc::clone(&log_runtime),
                updater: Arc::clone(&updater),
                history_service: pawsh_core::HistoryService::in_memory_seeded(Vec::new()),
                config_store: config_store.clone(),
                cli_opts: CliLaunchOptions::default(),
                config_watcher: None,
                ipc_server: None,
                quake_hotkey_manager: None,
                #[cfg(feature = "external-plugins")]
                external_plugin_host: None,
                #[cfg(feature = "external-plugins")]
                external_plugin_watcher: None,
            });
        }

        let motion = MotionPolicy::instant();
        cx.set_global(motion);
        cx.set_reduce_motion(true);
        Self::ensure_terminal_advanced_action_handler(cx);
        let theme = ResolvedTheme::core_default();
        let focus_handle = cx.focus_handle();
        let (mut state, pane_0, session_0) =
            CoreState::new(config_store, config.clone(), false, None);
        let initial_size = TerminalSize::default();
        let default_target = state.default_local_target();

        let mut tab_specs = vec![(state.tabs[0].id, pane_0, session_0)];
        for idx in 1..num_tabs.max(1) {
            let pid = PaneId::new();
            let sid = SessionId::new();
            let meta = CoreSessionMeta::new(sid, default_target.clone(), initial_size);
            state.sessions.insert(sid, meta);
            let tab = WorkspaceTab::single_pane(format!("Tab {}", idx + 1), pid, sid);
            tab_specs.push((tab.id, pid, sid));
            state.tabs.push(tab);
        }

        let settings_motion = PresenceController::for_overlay(false, &motion);
        let close_confirm_motion = PresenceController::for_overlay(false, &motion);
        let initial_tab_slug =
            resolve_active_settings_tab(&state.active_settings_tab, &ui_extensions).to_string();
        let settings_page_transition = PageTransitionController::new(initial_tab_slug);
        let popover_slot = PresenceSlot::new(&motion);
        let overlay_slot = PresenceSlot::new(&motion);
        let notice_slot = PresenceSlot::new(&motion);

        let appearance_sub = cx.observe_window_appearance(window, |_, _, _| {});
        let activation_sub = cx.observe_window_activation(window, |_, _, _| {});
        let bounds_sub = cx.observe_window_bounds(window, |_, _, _| {});
        let control_pump_task = cx.spawn(async move |_, _| {});
        let observer_line_pump_task = cx.spawn(async move |_, _| {});
        let observer_interest_task = cx.spawn(async move |_, _| {});
        let fg_cmd_poll_task = cx.spawn(async move |_, _| {});
        let power_monitor_task = cx.spawn(async move |_, _| {});
        let system_accent_task = cx.spawn(async move |_, _| {});
        let system_high_contrast_task = cx.spawn(async move |_, _| {});
        let (observer_bridge, observer_line_queue) = SessionObserverBridge::new(
            Arc::clone(runtime),
            Arc::clone(plugin_host.output_observers()),
        );

        a11y::ensure_a11y_i18n_registered();
        let a11y = A11yController::new(state.active_window_title(), global_i18n().locale());
        a11y.attach_gpui_window(window);
        let a11y_active_hint = Arc::new(AtomicBool::new(a11y.is_active()));
        let cached_i18n_rev = global_i18n().revision();
        let cached_i18n = global_i18n().snapshot();
        let initial_config_recovery = state.config_store.recovery_state();

        let mut wb = Self {
            state,
            sessions: SessionsState {
                manager: sessions,
                pane_views: HashMap::new(),
                desktop_pane_views: HashMap::new(),
                workers_map: Arc::new(RwLock::new(HashMap::new())),
                command_line_tracker: SessionCommandLineTracker::new(),
                active_transfer: None,
                pending_drop_upload: HashMap::new(),
                auto_close_sessions: HashSet::new(),
                active_highlighter: None,
                highlighter_mirror: Arc::new(RwLock::new(None)),
                observer_bridge,
                observer_line_queue,
                #[cfg(feature = "external-plugins")]
                external_terminal_snapshot: Arc::new(RwLock::new(
                    external_ui::ExternalTerminalSessionSnapshot::default(),
                )),
            },
            layout: LayoutState {
                focus_handle,
                ime_marked_text: String::new(),
                ime_marked_selected_utf16: 0..0,
                last_window_bounds: window.bounds(),
                last_viewport_size: window.viewport_size(),
                last_normal_window_size: (
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_WIDTH,
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_HEIGHT,
                ),
                window_size_dirty: false,
                core_tab_drag_indicator: None,
                active_tab_drag: None,
                split_drop_preview: None,
                split_drop_motion: window_drag::SplitPreviewMotion::new(),
                panel_dock_registry: Arc::new(PanelDockRegistry::new()),
                last_drawer_animating: false,
                plugin_blocks_terminal_ime: false,
                last_terminal_ime_focus: None,
                test_ime_switch_count: 0,
            },
            chrome: ChromeState {
                theme: Arc::clone(&theme),
                motion,
                os_reduce_motion: true,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                system_high_contrast: SystemHighContrast::inactive(),
                visual_effects: TerminalVisualEffects::default(),
                backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
                cached_i18n,
                cached_i18n_rev,
                quake_controller: QuakeWindowController::new(false),
                system_tray: SystemTrayController::new(),
                window_alive: Arc::new(AtomicBool::new(true)),
                native_hwnd: window_drag::resolve_window_native_hwnd(window),
                window_active: true,
                force_closing: false,
                ephemeral_exec_window: false,
                initial_reveal_duration: None,
                notice_slot,
                notice_seq: 0,
                last_applied_taskbar_progress: None,
                plugin_window_revision: 0,
                config_recovery: initial_config_recovery,
                config_recovery_busy: false,
                config_load_report: pawsh_config::ConfigLoadReport::default(),
                unknown_keys_dismissed_sig: None,
                cached_workspace_summaries_key: None,
                cached_tab_summaries: Vec::new(),
                cached_all_sessions: Vec::new(),
                cached_active_session_key: None,
                cached_active_session: None,
                cached_plugin_descriptors: Vec::new(),
            },
            overlays: OverlayState {
                settings_motion,
                settings_page_transition,
                close_confirm_open: false,
                close_confirm_intent: CloseConfirmIntent::CloseWindow,
                close_confirm_remember: false,
                close_confirm_motion,
                command_guard_pending: None,
                command_guard_motion: PresenceController::for_overlay(false, &motion),
                mcp_approval_pending: None,
                mcp_approval_queue: VecDeque::new(),
                mcp_approval_motion: PresenceController::for_overlay(false, &motion),
                mcp_approval_timer_task: None,
                mcp_approval_seq: 0,
                plugin_permission_motion: PresenceController::for_overlay(false, &motion),
                #[cfg(feature = "external-plugins")]
                pending_staged_plugin: None,
                external_drawer: None,
                transfer_modal_motion: PresenceController::for_overlay(false, &motion),
                profile_editor: None,
                history_overlay: None,
                history_overlay_motion: PresenceController::for_overlay(false, &motion),
                clear_history_confirm_open: false,
                clear_history_confirm_motion: PresenceController::for_overlay(false, &motion),
                save_launch_config_modal: None,
                save_launch_config_motion: PresenceController::for_overlay(false, &motion),
                workspace_trust_modal: None,
                workspace_trust_motion: PresenceController::for_overlay(false, &motion),
                manage_launch_configs_open: false,
                manage_launch_configs_motion: PresenceController::for_overlay(false, &motion),
                settings_bundle_ui: crate::core_settings::CoreSettingsBundleUiState::default(),
                popover_slot,
                overlay_slot,
                last_has_interactive_overlay: false,
                search_overlay_store: Arc::new(SearchOverlayStore::new()),
                a11y,
                a11y_window_attached: false,
                a11y_active_hint,
            },
            services: ServicesState {
                plugin_host,
                ui_extensions,
                history_service: pawsh_core::HistoryService::in_memory_seeded(Vec::new()),
                launch_configs_state: Arc::new(RwLock::new(
                    launch_configs::LaunchConfigsSharedState::default(),
                )),
                workspace_hub: Arc::clone(hub),
                log_runtime,
                updater,
                settings_snapshot_mirror: Arc::new(RwLock::new(LazySettingsSnapshot::new(
                    config.clone(),
                ))),
                keybindings_snapshot_mirror: Arc::new(RwLock::new((
                    KeybindingsConfig::default(),
                    Vec::new(),
                ))),
                cached_keybinding_conflicts: Vec::new(),
                last_sync_config_hash: None,
                last_sync_baseline_config: Some(config.clone()),
                suppress_config_saved_event: false,
                fg_cmd_poll_notify: Arc::new(Notify::new()),
                recent_workspaces_dirty: false,
                last_seen_shared_rev: 0,
                last_seen_locale_rev: 0,
                last_seen_appearance_rev: 0,
                last_seen_titlebar_buttons_rev: 0,
                last_seen_panel_docks_rev: 0,
                last_seen_plugin_config_rev: 0,
                last_seen_config_watch_rev: 0,
                last_seen_tab_transfer_rev: 0,
                last_seen_recent_workspaces_rev: 0,
                #[cfg(feature = "external-plugins")]
                last_seen_external_plugins_rev: 0,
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
                quake_blur_recheck_task: None,
                _appearance_sub: appearance_sub,
                _activation_sub: activation_sub,
                _bounds_sub: bounds_sub,
                _global_sub: None,
                _control_pump_task: control_pump_task,
                _observer_line_pump_task: observer_line_pump_task,
                _observer_interest_task: observer_interest_task,
                _fg_cmd_poll_task: fg_cmd_poll_task,
                _power_monitor_task: power_monitor_task,
                _power_monitor_guard: power_guard,
                _system_accent_task: system_accent_task,
                _system_accent_watcher: None,
                _system_high_contrast_task: system_high_contrast_task,
                _system_high_contrast_watcher: None,
                _update_watch_task: None,
            },
        };

        let mut closed_flags = HashMap::new();
        for (idx, &(_tid, pid, sid)) in tab_specs.iter().enumerate() {
            let closed = Arc::new(AtomicBool::new(false));
            closed_flags.insert(sid, Arc::clone(&closed));
            let dirty_notify = Arc::new(Notify::new());
            let dirty_slot = Arc::new(RwLock::new(Arc::clone(&dirty_notify)));
            let dirty_slot_cb = Arc::clone(&dirty_slot);
            let on_dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                dirty_slot_cb.read().notify_one();
            });
            let worker = SessionWorkerHandle::spawn(
                runtime.handle(),
                sid,
                Box::new(NoopTestTransport {
                    session_id: sid,
                    target: default_target.clone(),
                    closed,
                }),
                pawsh_term::worker::WorkerConfig::default(),
                Arc::new(AtomicU64::new(0)),
                on_dirty,
                hub_tx.clone(),
            );
            let worker_for_pane = worker.clone();
            wb.sessions
                .manager
                .adopt_session(sid, worker, dirty_slot, Arc::clone(&dirty_notify));
            wb.sessions
                .workers_map
                .write()
                .insert(sid, worker_for_pane.clone());

            let sink = Self::make_action_sink(cx);
            let on_size_changed = Some(Self::make_size_changed_callback(cx));
            let pane_theme = Arc::clone(&theme);
            let term_settings = config.terminal.clone();
            let pane_entity = cx.new(|cx| {
                let mut pane = TerminalPaneView::new(
                    pid,
                    sid,
                    initial_size,
                    pane_theme,
                    term_settings,
                    false,
                    motion,
                    idx == 0,
                    idx == 0,
                    sink,
                    on_size_changed,
                    cx,
                );
                pane.bind_worker(worker_for_pane, dirty_notify, cx);
                pane
            });
            wb.sessions.pane_views.insert(pid, pane_entity);
        }

        wb.sync_workspace_hub();
        wb.sync_root_a11y_focus_scope();
        (wb, tab_specs, closed_flags)
    }
}

fn test_runtime_and_hub() -> (
    Arc<tokio::runtime::Runtime>,
    Arc<WorkspaceHubState>,
    PathBuf,
) {
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());
    let dir = std::env::temp_dir().join(format!("pawsh-mw-test-{}", WindowId::new().as_u64()));
    (rt, hub, dir)
}

#[gpui_kit::test]
fn cross_window_tab_transfer_moves_live_tab_to_target_slot_without_closing_worker(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut a_tabs = Vec::new();
    let mut a_closed = HashMap::new();
    let mut b_tabs = Vec::new();
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, tabs, closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        a_tabs = tabs;
        a_closed = closed;
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, tabs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_b_id = Some(wb.state.window_id);
        b_tabs = tabs;
        wb
    });
    cx.run_until_parked();

    let (moved_tab_id, moved_pane_id, moved_session_id) = a_tabs[1];
    let target_first_tab = b_tabs[0].0;
    let target_window_id = win_b_id.expect("win_b id");

    win_a
        .update(cx, |wb, window, cx| {
            let payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: moved_tab_id,
                title: "Tab 2".to_string(),
                color: None,
                pinned: false,
            };
            wb.transfer_payload_to_window(
                &payload,
                target_window_id,
                None,
                Some(target_first_tab),
                false,
                None,
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();

    win_a
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 1);
            assert_eq!(wb.state.tabs[0].id, a_tabs[0].0);
        })
        .unwrap();

    win_b
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 2);
            assert_eq!(wb.state.tabs[0].id, moved_tab_id);
            assert_eq!(wb.state.tabs[1].id, target_first_tab);
            assert_eq!(wb.state.active_tab, moved_tab_id);
            assert!(wb.state.sessions.contains_key(&moved_session_id));
            assert!(wb.sessions.pane_views.contains_key(&moved_pane_id));
        })
        .unwrap();

    assert!(
        !a_closed[&moved_session_id].load(Ordering::SeqCst),
        "transferred session worker must remain alive without calling close()"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn moving_sole_tab_to_other_window_closes_source_window_and_removes_snapshot(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut a_tabs = Vec::new();
    let mut a_closed = HashMap::new();
    let mut win_a_id = None;
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, tabs, closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_a_id = Some(wb.state.window_id);
        a_tabs = tabs;
        a_closed = closed;
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _tabs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_b_id = Some(wb.state.window_id);
        wb
    });
    cx.run_until_parked();

    let win_a_id = win_a_id.expect("win_a id");
    let win_b_id = win_b_id.expect("win_b id");
    let (sole_tab_id, sole_pane_id, sole_session_id) = a_tabs[0];

    win_a
        .update(cx, |wb, window, cx| {
            let payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: sole_tab_id,
                title: "Tab 1".to_string(),
                color: None,
                pinned: false,
            };
            wb.transfer_payload_to_window(&payload, win_b_id, None, None, true, None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let remaining_windows = cx.update(|cx| all_workbench_windows(cx).len());
    assert_eq!(remaining_windows, 1);
    assert_eq!(hub.window_count(), 1);
    let ws = hub.collect_workspace_state(win_b_id, 1);
    assert_eq!(ws.windows.len(), 1);
    assert_ne!(ws.windows[0].id, format!("win-{}", win_a_id.as_u64()));

    win_b
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 2);
            assert!(wb.state.tabs.iter().any(|t| t.id == sole_tab_id));
            assert!(wb.state.sessions.contains_key(&sole_session_id));
            assert!(wb.sessions.pane_views.contains_key(&sole_pane_id));
        })
        .unwrap();
    assert!(
        !a_closed[&sole_session_id].load(Ordering::SeqCst),
        "sole-tab handoff must keep the live session worker open"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn detach_tab_to_new_window_spawns_second_window_adopting_live_session(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut a_tabs = Vec::new();
    let mut a_closed = HashMap::new();
    let mut win_a_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, tabs, closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        win_a_id = Some(wb.state.window_id);
        a_tabs = tabs;
        a_closed = closed;
        wb
    });
    cx.run_until_parked();

    let win_a_id = win_a_id.expect("win_a id");
    let (detached_tab_id, detached_pane_id, detached_session_id) = a_tabs[1];

    win_a
        .update(cx, |wb, window, cx| {
            wb.detach_tab_to_new_window(detached_tab_id, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let windows = cx.update(|cx| all_workbench_windows(cx));
    assert_eq!(
        windows.len(),
        2,
        "expected detached tab to open a new window"
    );

    win_a
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 1);
            assert_eq!(wb.state.tabs[0].id, a_tabs[0].0);
        })
        .unwrap();

    let found_adopted = cx.update(|cx| {
        windows.iter().any(|(_, wb_entity)| {
            let wb = wb_entity.read(cx);
            wb.state.window_id != win_a_id
                && wb.state.tabs.len() == 1
                && wb.state.tabs[0].id == detached_tab_id
                && wb.state.active_tab == detached_tab_id
                && wb.state.sessions.contains_key(&detached_session_id)
                && wb.sessions.pane_views.contains_key(&detached_pane_id)
        })
    });
    assert!(
        found_adopted,
        "new window must adopt the exact live tab and session"
    );
    assert!(
        !a_closed[&detached_session_id].load(Ordering::SeqCst),
        "detached session worker must remain alive"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn hit_test_other_workbench_window_maps_coordinates_between_windows(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_b_id = Some(wb.state.window_id);
        wb.layout.last_window_bounds =
            Bounds::new(point(px(1000.0), px(0.0)), size(px(960.0), px(640.0)));
        wb.layout.last_viewport_size = size(px(960.0), px(640.0));
        wb
    });
    cx.run_until_parked();
    let win_b_id = win_b_id.expect("win_b id");
    win_b
        .update(cx, |wb, _, _| {
            wb.layout.last_window_bounds =
                Bounds::new(point(px(1000.0), px(0.0)), size(px(960.0), px(640.0)));
            wb.layout.last_viewport_size = size(px(960.0), px(640.0));
        })
        .unwrap();

    win_a
        .update(cx, |wb, window, cx| {
            let miss = window_drag::hit_test_other_workbench_window(
                wb.state.window_id,
                point(px(200.0), px(20.0)),
                window,
                cx,
            );
            assert!(miss.is_none());

            let hit = window_drag::hit_test_other_workbench_window(
                wb.state.window_id,
                point(px(1120.0), px(20.0)),
                window,
                cx,
            )
            .expect("expected hit on window B");
            assert_eq!(hit.target_window_id, win_b_id);
            assert_eq!(hit.target_local_pos, point(px(120.0), px(20.0)));
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn closing_secondary_window_excludes_its_snapshot_from_workspace_state(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut win_a_id = None;
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_a_id = Some(wb.state.window_id);
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        win_b_id = Some(wb.state.window_id);
        wb
    });
    cx.run_until_parked();

    let win_a_id = win_a_id.expect("win_a id");
    let win_b_id = win_b_id.expect("win_b id");

    win_a
        .update(cx, |wb, window, _| {
            wb.flush_workspace_state_sync(window);
        })
        .unwrap();
    win_b
        .update(cx, |wb, window, _| {
            wb.flush_workspace_state_sync(window);
        })
        .unwrap();

    assert_eq!(hub.collect_workspace_state(win_a_id, 1).windows.len(), 2);

    win_b
        .update(cx, |wb, window, cx| {
            wb.perform_window_close(CloseConfirmIntent::CloseWindow, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    let ws = hub.collect_workspace_state(win_a_id, 2);
    assert_eq!(ws.windows.len(), 1);
    assert_eq!(ws.windows[0].id, format!("win-{}", win_a_id.as_u64()));
    assert_ne!(ws.windows[0].id, format!("win-{}", win_b_id.as_u64()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn workbench_overlays_occlude_terminal_ibeam_cursor(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1024.0), px(720.0)), |window, cx| {
        let (mut wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb.chrome.motion = MotionPolicy::instant();
        wb.overlays.settings_motion = PresenceController::for_overlay(false, &wb.chrome.motion);
        wb.overlays.close_confirm_motion =
            PresenceController::for_overlay(false, &wb.chrome.motion);
        wb.overlays.popover_slot = PresenceSlot::new(&wb.chrome.motion);
        wb.overlays.overlay_slot = PresenceSlot::new(&wb.chrome.motion);
        wb
    });
    cx.run_until_parked();

    let cursor_at = |cx: &mut gpui_kit::TestAppContext, pos: Point<Pixels>| -> String {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: pos,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        })
        .expect("dispatch mouse move");
        cx.run_until_parked();
        cx.update(|cx| {
            let state = cx.debug_state();
            state["windows"][0]["cursor_style"]
                .as_str()
                .unwrap_or("Arrow")
                .to_string()
        })
    };

    let current_cursor = |cx: &mut gpui_kit::TestAppContext| -> String {
        cx.update(|cx| {
            let state = cx.debug_state();
            state["windows"][0]["cursor_style"]
                .as_str()
                .unwrap_or("Arrow")
                .to_string()
        })
    };

    let terminal_center = point(px(512.0), px(360.0));
    // Strictly inside the terminal pane and to the right of the anchored local-profiles
    // popover (right edge <= 240 + 336 = 576px across Windows, macOS, and Linux).
    let popover_scrim_over_terminal = point(px(800.0), px(360.0));
    // Left non-interactive title region of the Settings modal header (clear of the centered
    // global SearchInput which intentionally sets CursorStyle::IBeam).
    let settings_header = point(px(120.0), px(60.0));
    let scrim_corner = point(px(24.0), px(120.0));

    // 1. Terminal area shows IBeam cursor when no overlay panel is open.
    assert_eq!(cursor_at(cx, terminal_center), "IBeam");

    // 2. Opening Core Settings overlay panel resets cursor immediately (even before moving
    //    the mouse) and shows Arrow over non-interactive panel regions and the scrim.
    win.update(cx, |wb, _, cx| {
        wb.set_settings_open(true, cx);
        cx.notify();
    })
    .expect("open settings");
    cx.run_until_parked();
    assert_ne!(
        current_cursor(cx),
        "IBeam",
        "Opening Settings over stationary cursor must immediately clear terminal IBeam"
    );
    assert_eq!(
        cursor_at(cx, settings_header),
        "Arrow",
        "Settings overlay header must show Arrow cursor instead of terminal IBeam"
    );
    assert_eq!(
        cursor_at(cx, scrim_corner),
        "Arrow",
        "Settings scrim over terminal must show Arrow cursor instead of terminal IBeam"
    );

    // 3. Closing Settings restores terminal IBeam cursor.
    win.update(cx, |wb, _, cx| {
        wb.set_settings_open(false, cx);
        cx.notify();
    })
    .expect("close settings");
    cx.run_until_parked();
    assert_eq!(cursor_at(cx, terminal_center), "IBeam");

    // 4. Opening Popover layer resets cursor over terminal area (both stationary and moved).
    assert_eq!(cursor_at(cx, popover_scrim_over_terminal), "IBeam");
    win.update(cx, |wb, _, cx| {
        wb.set_active_popover(
            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
            cx,
        );
        cx.notify();
    })
    .expect("open popover");
    cx.run_until_parked();
    assert_eq!(
        current_cursor(cx),
        "Arrow",
        "Open popover layer must immediately clear terminal IBeam cursor"
    );
    assert_eq!(
        cursor_at(cx, popover_scrim_over_terminal),
        "Arrow",
        "Open popover backdrop over terminal must show Arrow cursor instead of terminal IBeam"
    );
    assert_ne!(
        cursor_at(cx, terminal_center),
        "IBeam",
        "Open popover layer must not leak terminal IBeam cursor"
    );

    win.update(cx, |wb, _, cx| {
        wb.set_active_popover(None, cx);
        cx.notify();
    })
    .expect("close popover");
    cx.run_until_parked();
    assert_eq!(cursor_at(cx, terminal_center), "IBeam");

    // 5. Opening Close Confirm modal resets cursor over both modal card and scrim.
    win.update(cx, |wb, _, cx| {
        wb.overlays.close_confirm_open = true;
        wb.overlays
            .close_confirm_motion
            .set_open_at(true, cx.background_executor().now());
        cx.notify();
    })
    .expect("open close confirm modal");
    cx.run_until_parked();
    assert_ne!(
        cursor_at(cx, terminal_center),
        "IBeam",
        "Close confirm modal must not show terminal IBeam cursor"
    );
    assert_eq!(
        cursor_at(cx, scrim_corner),
        "Arrow",
        "Close confirm scrim must show Arrow cursor instead of terminal IBeam"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn recent_workspace_folders_record_pin_open_split_and_persist(cx: &mut gpui_kit::TestAppContext) {
    let base_dir = std::env::temp_dir().join(format!(
        "pawsh-recent-workspaces-wb-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let cfg_dir = base_dir.join("cfg");
    std::fs::create_dir_all(&cfg_dir).expect("create cfg dir");

    let mut folders = Vec::new();
    for idx in 1..=8 {
        let folder = base_dir.join(format!("workspace-{idx}"));
        std::fs::create_dir_all(&folder).expect("create workspace folder");
        folders.push(folder);
    }

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());
    let win = cx.open_window(size(px(1024.0), px(680.0)), {
        let cfg_dir = cfg_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    cx.run_until_parked();

    // 1. Record 8 opened workspace folders -> only the last 6 unpinned remain, newest first.
    win.update(cx, |wb, _, cx| {
        for (idx, folder) in folders.iter().enumerate() {
            let raw = folder.to_string_lossy();
            wb.state
                .recent_workspaces
                .record_opened(&raw, (idx as u64 + 1) * 1000);
        }
        wb.publish_and_save_recent_workspaces(cx);
        assert_eq!(wb.state.recent_workspaces.folders.len(), 6);
        assert_eq!(
            wb.state.recent_workspaces.folders[0].display_name(),
            "workspace-8"
        );
        assert_eq!(
            wb.state.recent_workspaces.folders[5].display_name(),
            "workspace-3"
        );
    })
    .expect("record 8 folders");

    // 2. Open the local profiles popover, star workspace-4 via command -> popover stays open
    //    and workspace-4 moves to the pinned top slot!
    let target_pin_path = win
        .update(cx, |wb, window, cx| {
            wb.set_active_popover(
                Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
                cx,
            );
            let path = wb.state.recent_workspaces.folders[4].path.clone();
            assert_eq!(
                wb.state.recent_workspaces.folders[4].display_name(),
                "workspace-4"
            );
            wb.dispatch_host_action(
                HostAction::InvokeCommand(CommandId::new(format!(
                    "{}{path}",
                    titlebar::CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX
                ))),
                window,
                cx,
            );
            assert_eq!(
                wb.state.active_popover.as_ref().map(OverlayId::as_str),
                Some(titlebar::CORE_POPOVER_LOCAL_PROFILES),
                "pinning a workspace folder must keep the dropdown open"
            );
            assert!(wb.state.recent_workspaces.folders[0].pinned);
            assert_eq!(wb.state.recent_workspaces.folders[0].path, path);
            path
        })
        .expect("pin workspace-4");

    // 3. Flush and verify atomic persistence in recent_workspaces.json.
    win.update(cx, |wb, _, _| {
        wb.flush_recent_workspaces_sync();
    })
    .expect("flush recent workspaces");
    let loaded = ConfigStore::at_dir(&cfg_dir)
        .load_recent_workspaces()
        .expect("load recent_workspaces.json")
        .expect("file should exist");
    assert!(loaded.is_pinned(&target_pin_path));
    assert_eq!(loaded.folders.len(), 6);

    // 4. Open workspace-5 via dropdown command -> closes popover, opens new local tab rooted at workspace-5.
    let open_folder = folders[4].clone();
    let expected_norm = normalize_workspace_folder_path(
        &open_folder
            .canonicalize()
            .unwrap_or_else(|_| open_folder.clone())
            .to_string_lossy(),
    )
    .expect("normalized open folder");
    win.update(cx, |wb, window, cx| {
        let tabs_before = wb.state.tabs.len();
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}{}",
                titlebar::CORE_CMD_WORKSPACE_OPEN_PREFIX,
                open_folder.display()
            ))),
            window,
            cx,
        );
        assert!(
            wb.state.active_popover.is_none(),
            "opening a workspace folder must close the dropdown"
        );
        assert_eq!(wb.state.tabs.len(), tabs_before + 1);
        let active_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .map(|p| normalize_workspace_folder_path(&p.to_string_lossy()).unwrap_or_default());
        assert_eq!(active_cwd.as_deref(), Some(expected_norm.as_str()));
    })
    .expect("open workspace folder tab");

    // 5. Open workspace-6 in split pane via dropdown split command -> splits active tab.
    let split_folder = folders[5].clone();
    win.update(cx, |wb, window, cx| {
        let panes_before = wb
            .state
            .active_tab_ref()
            .map_or(0, |t| t.layout.pane_count());
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}{}",
                titlebar::CORE_CMD_WORKSPACE_SPLIT_PREFIX,
                split_folder.display()
            ))),
            window,
            cx,
        );
        let panes_after = wb
            .state
            .active_tab_ref()
            .map_or(0, |t| t.layout.pane_count());
        assert_eq!(panes_after, panes_before + 1);
    })
    .expect("split workspace folder pane");

    // 6. Attempting to open a deleted/missing folder shows a warning notice without opening a tab.
    let missing_dir = base_dir.join("does-not-exist-anywhere");
    win.update(cx, |wb, window, cx| {
        let tabs_before = wb.state.tabs.len();
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}{}",
                titlebar::CORE_CMD_WORKSPACE_OPEN_PREFIX,
                missing_dir.display()
            ))),
            window,
            cx,
        );
        assert_eq!(wb.state.tabs.len(), tabs_before);
        let notice = wb
            .state
            .active_notice
            .as_ref()
            .expect("missing folder should display warning notice");
        assert_eq!(notice.notice.level, NoticeLevel::Warning);
        wb.sessions.manager.close_all();
    })
    .expect("missing folder notice");

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn quake_mode_repeated_toggles_restore_bounds_and_isolate_secondary_windows(
    cx: &mut gpui_kit::TestAppContext,
) {
    let base_dir = std::env::temp_dir().join(format!(
        "pawsh-quake-lifecycle-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&base_dir).expect("create temp cfg dir");

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());
    let win1 = cx.open_window(size(px(1100.0), px(720.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    let win2 = cx.open_window(size(px(900.0), px(640.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 2, window, cx).0
        }
    });
    cx.run_until_parked();

    // Trigger #1: enables Quake visor mode, saves normal bounds, and shows visor.
    win1.update(cx, |wb, window, cx| {
        assert!(!wb.state.config.window.quake.enabled);
        assert!(!wb.chrome.quake_controller.visor_active);
        let visible = wb.toggle_quake_window_with_source(false, window, cx);
        assert!(visible);
        assert!(wb.state.config.window.quake.enabled);
        assert!(wb.chrome.quake_controller.visor_active);
        assert!(wb.chrome.quake_controller.visible);
        assert!(wb.chrome.quake_controller.saved_normal_bounds.is_some());
        assert!(wb.chrome.quake_controller.last_shown_at.is_some());
        // Clear toggle debounce timestamp so the next simulated keypress runs immediately.
        wb.chrome.quake_controller.last_toggle_at = None;
    })
    .expect("quake trigger #1");
    cx.run_until_parked();

    // Secondary window remains isolated and is not hijacked as a Quake visor.
    win2.update(cx, |wb, window, cx| {
        assert!(!wb.chrome.quake_controller.visor_active);
        assert!(any_other_workbench_visor_active(window.window_handle(), cx));
    })
    .expect("secondary window isolation");

    // Trigger #2: hides the Quake visor cleanly without crashing or borrowing App re-entrantly.
    win1.update(cx, |wb, window, cx| {
        let visible = wb.toggle_quake_window_with_source(false, window, cx);
        assert!(!visible);
        assert!(wb.chrome.quake_controller.visor_active);
        assert!(!wb.chrome.quake_controller.visible);
        wb.chrome.quake_controller.last_toggle_at = None;
    })
    .expect("quake trigger #2");
    cx.run_until_parked();

    // Trigger #3: re-shows the Quake visor cleanly via global/IPC path.
    win1.update(cx, |wb, window, cx| {
        let visible = wb.toggle_quake_window_with_source(true, window, cx);
        assert!(visible);
        assert!(wb.chrome.quake_controller.visible);
        wb.chrome.quake_controller.last_toggle_at = None;
    })
    .expect("quake trigger #3");
    cx.run_until_parked();

    // Trigger #4 (hide) followed by `wake_hidden_quake_if_needed` (relaunch / Dock reopen / IPC).
    win1.update(cx, |wb, window, cx| {
        assert!(!wb.toggle_quake_window_with_source(true, window, cx));
        assert!(!wb.chrome.quake_controller.visible);
        assert!(wb.wake_hidden_quake_if_needed(window, cx));
        assert!(wb.chrome.quake_controller.visible);
        // Already visible -> wake returns false so normal multi-instance launch still works.
        assert!(!wb.wake_hidden_quake_if_needed(window, cx));
    })
    .expect("quake wake_hidden_quake_if_needed recovery");
    cx.run_until_parked();

    // Exiting Quake mode from a secondary window restores the primary visor cleanly.
    win2.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.exit_quake_mode")),
            window,
            cx,
        );
    })
    .expect("exit quake mode from secondary window");
    cx.run_until_parked();

    win1.update(cx, |wb, _, _| {
        assert!(!wb.state.config.window.quake.enabled);
        assert!(!wb.chrome.quake_controller.visor_active);
        assert!(wb.chrome.quake_controller.visible);
        assert!(wb.chrome.quake_controller.saved_normal_bounds.is_none());
        wb.sessions.manager.close_all();
    })
    .expect("verify primary visor restored");
    win2.update(cx, |wb, _, _| {
        wb.sessions.manager.close_all();
    })
    .expect("close win2 sessions");
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn quake_blur_hide_guards_post_grace_recheck_and_hide_dock_icon_setting(
    cx: &mut gpui_kit::TestAppContext,
) {
    let base_dir =
        std::env::temp_dir().join(format!("pawsh-quake-blur-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base_dir);
    std::fs::create_dir_all(&base_dir).expect("create temp dir");

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let hub = Arc::new(WorkspaceHubState::new());

    let win = cx.open_window(size(px(960.0), px(640.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.set_quake_enabled(true, window, cx);
        assert!(wb.chrome.quake_controller.visor_active);
        assert!(wb.chrome.quake_controller.visible);

        // 1. Inside show grace: blur defers instead of hiding immediately, scheduling a recheck.
        assert!(!wb.handle_quake_blur(window_modes::QuakeBlurReason::AppDeactivated, window, cx));
        assert!(wb.chrome.quake_controller.visible);
        assert!(wb.services.quake_blur_recheck_task.is_some());

        // 2. Past show grace: keep_open_pinned, settings_open, and hide_on_blur=false each block hiding.
        wb.chrome.quake_controller.last_shown_at =
            Instant::now().checked_sub(Duration::from_secs(2));
        wb.chrome.quake_controller.keep_open_pinned = true;
        assert!(!wb.handle_quake_blur(window_modes::QuakeBlurReason::AppDeactivated, window, cx));
        wb.chrome.quake_controller.keep_open_pinned = false;

        wb.state.settings_open = true;
        assert!(!wb.handle_quake_blur(window_modes::QuakeBlurReason::AppDeactivated, window, cx));
        wb.state.settings_open = false;

        wb.state.config.window.quake.hide_on_blur = false;
        assert!(!wb.handle_quake_blur(window_modes::QuakeBlurReason::AppDeactivated, window, cx));
        wb.state.config.window.quake.hide_on_blur = true;

        // 3. On headless TestWindow, `window.is_window_active()` is false by default; blur hides cleanly.
        let expected_hide = !window.is_window_active();
        assert_eq!(
            wb.handle_quake_blur(window_modes::QuakeBlurReason::AppDeactivated, window, cx),
            expected_hide
        );
        if expected_hide {
            assert!(!wb.chrome.quake_controller.visible);
            assert!(wb.services.quake_blur_recheck_task.is_none());
            // Wake back up and verify SpaceChanged also hides when unfocused past grace.
            assert!(wb.wake_hidden_quake_if_needed(window, cx));
            wb.chrome.quake_controller.last_shown_at =
                Instant::now().checked_sub(Duration::from_secs(2));
            assert!(wb.handle_quake_blur(window_modes::QuakeBlurReason::SpaceChanged, window, cx));
            assert!(!wb.chrome.quake_controller.visible);
            assert!(wb.wake_hidden_quake_if_needed(window, cx));
        }

        // 4. Toggling SetQuakeHideDockIcon updates config cleanly and survives Quake mode toggle.
        assert!(!wb.state.config.window.quake.hide_dock_icon);
        wb.handle_core_workspace_action(
            crate::core_settings::CoreWorkspaceAction::SetQuakeHideDockIcon(true),
            window,
            cx,
        );
        assert!(wb.state.config.window.quake.hide_dock_icon);

        // Disabling Quake preserves the preference while restoring Dock icon policy.
        wb.set_quake_enabled(false, window, cx);
        assert!(!wb.state.config.window.quake.enabled);
        assert!(wb.state.config.window.quake.hide_dock_icon);

        wb.handle_core_workspace_action(
            crate::core_settings::CoreWorkspaceAction::SetQuakeHideDockIcon(false),
            window,
            cx,
        );
        assert!(!wb.state.config.window.quake.hide_dock_icon);

        wb.sessions.manager.close_all();
    })
    .expect("quake blur-hide and hide_dock_icon checks");
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn quake_layout_customization_commands_swap_zen_and_secondary_isolation(
    cx: &mut gpui_kit::TestAppContext,
) {
    let base_dir =
        std::env::temp_dir().join(format!("pawsh-quake-layout-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base_dir);
    std::fs::create_dir_all(&base_dir).expect("create temp dir");

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let hub = Arc::new(WorkspaceHubState::new());

    let win1 = cx.open_window(size(px(960.0), px(640.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    let win2 = cx.open_window(size(px(900.0), px(640.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 2, window, cx).0
        }
    });
    cx.run_until_parked();

    win1.update(cx, |wb, window, cx| {
        wb.set_quake_enabled(true, window, cx);
        assert!(wb.current_chrome_layout().quake_active);

        // Swap bars + compact + MultipleTabs + Minimal status bar.
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_swap_bars")),
            window,
            cx,
        );
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_toggle_compact_bars")),
            window,
            cx,
        );
        wb.handle_core_workspace_action(
            crate::core_settings::CoreWorkspaceAction::SetQuakeTabBarMode(
                pawsh_config::QuakeTabBarMode::MultipleTabs,
            ),
            window,
            cx,
        );
        wb.handle_core_workspace_action(
            crate::core_settings::CoreWorkspaceAction::SetQuakeStatusBarMode(
                pawsh_config::QuakeStatusBarMode::Minimal,
            ),
            window,
            cx,
        );
        let cl1 = wb.current_chrome_layout();
        assert!(cl1.swap_bars);
        assert!(cl1.compact_bars);
        assert!(
            !cl1.show_tab_bar,
            "single tab hides tab bar under MultipleTabs"
        );
        assert!(cl1.show_status_bar);
        assert!(cl1.status_bar_at_top());
        assert!(cl1.hide_status_dimensions);
        assert!(cl1.hide_status_detail);
        assert!(cl1.hide_status_plugins);

        // Opening a second tab reveals the swapped bottom tab bar.
        wb.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
        assert_eq!(wb.state.tabs.len(), 2);
        let cl2 = wb.current_chrome_layout();
        assert!(cl2.show_tab_bar);
        assert!(cl2.titlebar_at_bottom());
        assert_eq!(
            cl2.titlebar_height(),
            pawsh_ui::QUAKE_COMPACT_TITLEBAR_HEIGHT
        );
        assert_eq!(
            cl2.status_bar_height(),
            pawsh_ui::QUAKE_COMPACT_STATUSBAR_HEIGHT
        );

        // Zen toggle hides both bars and remembers previous layout for roundtrip restore.
        let pre_zen = wb.state.config.window.quake.layout.clone();
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_toggle_zen")),
            window,
            cx,
        );
        let zen_cl = wb.current_chrome_layout();
        assert!(!zen_cl.show_tab_bar);
        assert!(!zen_cl.show_status_bar);
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_toggle_zen")),
            window,
            cx,
        );
        assert_eq!(wb.state.config.window.quake.layout, pre_zen);

        // Cycle screen edge: Top -> Bottom -> Left.
        assert_eq!(
            wb.state.config.window.quake.edge,
            pawsh_config::QuakeEdge::Top
        );
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_cycle_edge")),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.window.quake.edge,
            pawsh_config::QuakeEdge::Bottom
        );

        // Keep-open pin toggles independently and resets when exiting Quake mode.
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.quake_toggle_keep_open")),
            window,
            cx,
        );
        assert!(wb.chrome.quake_controller.keep_open_pinned);
        assert!(wb.current_chrome_layout().keep_open_pinned);

        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new("core.exit_quake_mode")),
            window,
            cx,
        );
        assert!(!wb.chrome.quake_controller.keep_open_pinned);
        assert!(wb.chrome.quake_controller.saved_pre_zen_layout.is_none());
        assert!(!wb.current_chrome_layout().quake_active);
        wb.sessions.manager.close_all();
    })
    .expect("quake layout customization checks");

    // Re-enable swapped bars on win1 and ensure win2 (non-visor) remains completely unaffected.
    win1.update(cx, |wb, window, cx| {
        wb.set_quake_enabled(true, window, cx);
        assert!(wb.current_chrome_layout().swap_bars);
        wb.sessions.manager.close_all();
    })
    .expect("re-enable quake visor");

    win2.update(cx, |wb, _, _| {
        let other_cl = wb.current_chrome_layout();
        assert!(!other_cl.quake_active);
        assert!(!other_cl.swap_bars);
        assert!(other_cl.show_tab_bar);
        assert!(other_cl.show_status_bar);
        wb.sessions.manager.close_all();
    })
    .expect("secondary window remains normal");
    cx.run_until_parked();

    // Draw win1 once with swapped bars enabled (plus smoke check with normal).
    cx.update_window(win1.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw win1");
    cx.update_window(win2.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw win2");

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn quake_swapped_bars_pixel_bounds_and_hidden_status_bar(cx: &mut gpui_kit::TestAppContext) {
    use pawsh_plugin_api::PluginCapabilities;
    use pawsh_ui::UiPlugin;
    use std::cell::RefCell;

    struct ProbeStatusBarPlugin {
        bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    }

    impl UiPlugin for ProbeStatusBarPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("pawsh.test.probe_status_bar")
        }

        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::STATUS_BAR_UI
        }

        fn provides_bottom_bar_shell(&self) -> bool {
            true
        }

        fn render_bottom_bar(
            &self,
            view: &WorkspaceRenderView<'_>,
            _left: Vec<AnyElement>,
            _right: Vec<AnyElement>,
            _sink: &HostActionSink,
        ) -> Option<AnyElement> {
            let slot = Rc::clone(&self.bounds);
            let h = view.chrome_layout.status_bar_height();
            Some(
                div()
                    .h(px(h))
                    .w_full()
                    .flex_shrink_0()
                    .relative()
                    .child(
                        canvas(
                            move |b, _, _| *slot.borrow_mut() = Some(b),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .into_any_element(),
            )
        }
    }

    let base_dir =
        std::env::temp_dir().join(format!("pawsh-quake-bounds-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base_dir);
    std::fs::create_dir_all(&base_dir).expect("create temp dir");

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let hub = Arc::new(WorkspaceHubState::new());
    let status_bounds = Rc::new(RefCell::new(None));

    let win = cx.open_window(size(px(960.0), px(640.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    cx.run_until_parked();

    let win_id = win
        .update(cx, |wb, window, cx| {
            let probe_id = PluginId::from("pawsh.test.probe_status_bar");
            wb.services
                .ui_extensions
                .register(Box::new(ProbeStatusBarPlugin {
                    bounds: Rc::clone(&status_bounds),
                }));
            let _ = wb
                .services
                .ui_extensions
                .activate(&probe_id, None, &base_dir, window, cx);
            wb.set_quake_enabled(true, window, cx);
            wb.state.config.window.quake.layout =
                pawsh_config::QuakeLayoutPreset::Standard.layout();
            cx.notify();
            wb.state.window_id
        })
        .expect("setup probe status bar");
    cx.run_until_parked();

    // 1. Normal Quake (swap_bars=false, compact_bars=false, Full, Always)
    *status_bounds.borrow_mut() = None;
    let vp_h_1 = cx
        .update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            f32::from(window.viewport_size().height)
        })
        .expect("draw normal quake");
    let normal_sb = status_bounds
        .borrow()
        .expect("status bar should paint in normal quake");
    let normal_sb_y = f32::from(normal_sb.origin.y);
    let normal_sb_h = f32::from(normal_sb.size.height);
    assert!(
        (normal_sb_h - pawsh_ui::STATUSBAR_HEIGHT).abs() < 1.0,
        "expected normal status bar height ~{}, got {normal_sb_h}",
        pawsh_ui::STATUSBAR_HEIGHT
    );
    assert!(
        (normal_sb_y - (vp_h_1 - pawsh_ui::STATUSBAR_HEIGHT)).abs() < 1.0,
        "expected normal status bar at bottom (~{}), got {normal_sb_y}",
        vp_h_1 - pawsh_ui::STATUSBAR_HEIGHT
    );
    let normal_slots = hub.window_tab_slots(win_id);
    assert!(!normal_slots.is_empty(), "expected measured top tab slots");
    assert!(
        normal_slots[0].top < pawsh_ui::TITLEBAR_HEIGHT,
        "expected normal tab slot near top, got top={}",
        normal_slots[0].top
    );

    // 2. Swapped + Compact Quake (swap_bars=true, compact_bars=true, Minimal, Always)
    win.update(cx, |wb, _, cx| {
        wb.state.config.window.quake.layout = pawsh_config::QuakeLayoutSettings {
            swap_bars: true,
            compact_bars: true,
            tab_bar_mode: pawsh_config::QuakeTabBarMode::Always,
            status_bar_mode: pawsh_config::QuakeStatusBarMode::Minimal,
            ..pawsh_config::QuakeLayoutSettings::default()
        };
        cx.notify();
    })
    .expect("switch to swapped compact quake");
    cx.run_until_parked();
    *status_bounds.borrow_mut() = None;
    let vp_h_2 = cx
        .update_window(win.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            f32::from(window.viewport_size().height)
        })
        .expect("draw swapped compact quake");
    let swapped_sb = status_bounds
        .borrow()
        .expect("status bar should paint at top when swapped");
    let swapped_sb_y = f32::from(swapped_sb.origin.y);
    let swapped_sb_h = f32::from(swapped_sb.size.height);
    assert!(
        swapped_sb_y.abs() < 1.0,
        "expected swapped status bar at top (~0.0), got {swapped_sb_y}"
    );
    assert!(
        (swapped_sb_h - pawsh_ui::QUAKE_COMPACT_STATUSBAR_HEIGHT).abs() < 1.0,
        "expected compact status bar height ~{}, got {swapped_sb_h}",
        pawsh_ui::QUAKE_COMPACT_STATUSBAR_HEIGHT
    );
    let swapped_slots = hub.window_tab_slots(win_id);
    assert!(
        !swapped_slots.is_empty(),
        "expected measured bottom tab slots"
    );
    assert!(
        swapped_slots[0].top >= vp_h_2 - pawsh_ui::QUAKE_COMPACT_TITLEBAR_HEIGHT,
        "expected swapped tab slot at bottom (>= {}), got top={}",
        vp_h_2 - pawsh_ui::QUAKE_COMPACT_TITLEBAR_HEIGHT,
        swapped_slots[0].top
    );
    assert!(
        swapped_sb_y < swapped_slots[0].top,
        "expected status_y ({swapped_sb_y}) < tab_top ({})",
        swapped_slots[0].top
    );

    // 3. Hidden Status Bar (status_bar_mode=Hidden)
    win.update(cx, |wb, _, cx| {
        wb.state.config.window.quake.layout.status_bar_mode =
            pawsh_config::QuakeStatusBarMode::Hidden;
        cx.notify();
    })
    .expect("hide status bar");
    cx.run_until_parked();
    *status_bounds.borrow_mut() = None;
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw hidden status bar quake");
    assert!(
        status_bounds.borrow().is_none(),
        "hidden status bar must not render or paint bounds"
    );

    win.update(cx, |wb, _, _| wb.sessions.manager.close_all())
        .expect("close test sessions");
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&base_dir);
}

#[test]
fn overlay_belongs_to_plugin_matches_exact_and_dotted_namespaces_without_prefix_collisions() {
    let ssh = PluginId::from("pawsh.ssh");
    let tunnels = PluginId::from("pawsh.ssh_tunnels");
    let palette = PluginId::from("pawsh.command_palette");

    assert!(PawshWorkbench::overlay_belongs_to_plugin(
        &OverlayId::new("pawsh.command_palette"),
        &palette
    ));
    assert!(PawshWorkbench::overlay_belongs_to_plugin(
        &OverlayId::new("pawsh.ssh.host_editor"),
        &ssh
    ));
    assert!(PawshWorkbench::overlay_belongs_to_plugin(
        &OverlayId::new("pawsh.ssh.new_connection_menu"),
        &ssh
    ));
    assert!(
        !PawshWorkbench::overlay_belongs_to_plugin(
            &OverlayId::new("pawsh.ssh_tunnels.modal"),
            &ssh
        ),
        "pawsh.ssh must not match pawsh.ssh_tunnels overlays"
    );
    assert!(PawshWorkbench::overlay_belongs_to_plugin(
        &OverlayId::new("pawsh.ssh_tunnels.modal"),
        &tunnels
    ));
    assert!(!PawshWorkbench::overlay_belongs_to_plugin(
        &OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES),
        &ssh
    ));
}

#[gpui_kit::test]
fn live_plugin_toggle_closes_plugin_tabs_clears_overlays_and_syncs_visibility(
    cx: &mut gpui_kit::TestAppContext,
) {
    use pawsh_plugin_api::{
        CommandSpec, PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
        PluginManifest, PluginResult,
    };
    use pawsh_ui::UiPlugin;

    struct StubDomainPlugin {
        id: &'static str,
        caps: PluginCapabilities,
        command_id: Option<&'static str>,
    }

    impl PawshPlugin for StubDomainPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest {
                id: PluginId::from(self.id),
                name: self.id,
                version: "1.0.0",
                description: self.id,
                author: "test",
                category: PluginCategory::Utility,
                capabilities: self.caps,
                enabled_by_default: true,
                optional_dependencies: &[],
            }
        }

        fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
            if let Some(cmd) = self.command_id {
                ctx.register_command(CommandSpec::new(cmd, self.id, cmd))?;
            }
            Ok(())
        }
    }

    struct StubUiPlugin {
        id: &'static str,
        caps: PluginCapabilities,
    }

    impl UiPlugin for StubUiPlugin {
        fn id(&self) -> PluginId {
            PluginId::from(self.id)
        }

        fn capabilities(&self) -> PluginCapabilities {
            self.caps
        }
    }

    let base_dir = std::env::temp_dir().join(format!(
        "pawsh-plugin-visibility-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&base_dir).expect("create temp cfg dir");

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());
    let win = cx.open_window(size(px(1000.0), px(700.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    cx.run_until_parked();

    let tunnels_id = PluginId::from("pawsh.ssh_tunnels");
    let sftp_id = PluginId::from("pawsh.sftp");
    let search_id = PluginId::from("pawsh.search");

    win.update(cx, |wb, window, cx| {
        wb.services
            .plugin_host
            .register(Box::new(StubDomainPlugin {
                id: "pawsh.ssh_tunnels",
                caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::COMMANDS,
                command_id: Some("ssh_tunnels.open"),
            }))
            .unwrap();
        wb.services.ui_extensions.register(Box::new(StubUiPlugin {
            id: "pawsh.ssh_tunnels",
            caps: PluginCapabilities::WORKSPACE_VIEW,
        }));

        wb.services
            .plugin_host
            .register(Box::new(StubDomainPlugin {
                id: "pawsh.sftp",
                caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::OVERLAY_UI,
                command_id: None,
            }))
            .unwrap();
        wb.services.ui_extensions.register(Box::new(StubUiPlugin {
            id: "pawsh.sftp",
            caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::OVERLAY_UI,
        }));

        wb.services
            .plugin_host
            .register(Box::new(StubDomainPlugin {
                id: "pawsh.search",
                caps: PluginCapabilities::PANE_OVERLAY_UI | PluginCapabilities::COMMANDS,
                command_id: Some("search.open"),
            }))
            .unwrap();
        wb.services.ui_extensions.register(Box::new(StubUiPlugin {
            id: "pawsh.search",
            caps: PluginCapabilities::PANE_OVERLAY_UI,
        }));

        // 1. Enable all three plugins live without restart.
        let mut q = VecDeque::new();
        wb.set_plugin_enabled_live(tunnels_id.clone(), true, &mut q, window, cx);
        wb.set_plugin_enabled_live(sftp_id.clone(), true, &mut q, window, cx);
        wb.set_plugin_enabled_live(search_id.clone(), true, &mut q, window, cx);

        let active_in_view = wb.with_render_view(window, cx, |_, view, _, _| {
            (
                view.is_plugin_active("pawsh.ssh_tunnels"),
                view.is_plugin_active("pawsh.sftp"),
                view.is_plugin_active("pawsh.search"),
            )
        });
        assert_eq!(active_in_view, (true, true, true));
        for pane in wb.sessions.pane_views.values() {
            assert!(pane.read(cx).is_search_available());
        }

        // 2. Open an SSH Tunnels workspace tab, then disable `pawsh.ssh_tunnels` live.
        wb.open_plugin_tab(
            tunnels_id.clone(),
            "tunnels".to_string(),
            "Tunnels".to_string(),
            None,
            None,
            window,
            cx,
        );
        assert!(wb.state.tabs.iter().any(|t| {
            t.plugin_view
                .as_ref()
                .is_some_and(|pv| pv.plugin_id == tunnels_id)
        }));

        wb.set_plugin_enabled_live(tunnels_id.clone(), false, &mut q, window, cx);
        assert!(
            !wb.state.tabs.iter().any(|t| {
                t.plugin_view
                    .as_ref()
                    .is_some_and(|pv| pv.plugin_id == tunnels_id)
            }),
            "disabling pawsh.ssh_tunnels must immediately close any open Tunnels tab"
        );
        let after_disable = wb.with_render_view(window, cx, |_, view, _, _| {
            (
                view.is_plugin_active("pawsh.ssh_tunnels"),
                view.is_plugin_active("pawsh.sftp"),
            )
        });
        assert_eq!(after_disable, (false, true));

        // 3. OpenPluginTab for a disabled plugin is ignored cleanly.
        let tabs_before = wb.state.tabs.len();
        wb.open_plugin_tab(
            tunnels_id.clone(),
            "tunnels".to_string(),
            "Tunnels".to_string(),
            None,
            None,
            window,
            cx,
        );
        assert_eq!(wb.state.tabs.len(), tabs_before);

        // 4. Disabling `pawsh.sftp` clears its active overlay/popover immediately.
        wb.set_active_overlay(Some(OverlayId::new("pawsh.sftp.preview")), cx);
        wb.set_active_popover(Some(OverlayId::new("pawsh.sftp.menu")), cx);
        wb.set_plugin_enabled_live(sftp_id.clone(), false, &mut q, window, cx);
        assert!(wb.state.active_overlay.is_none());
        assert!(wb.state.active_popover.is_none());

        // 5. Disabling `pawsh.search` immediately hides the Find action on all terminal panes,
        //    and re-enabling restores it immediately without restart.
        wb.set_plugin_enabled_live(search_id.clone(), false, &mut q, window, cx);
        for pane in wb.sessions.pane_views.values() {
            assert!(!pane.read(cx).is_search_available());
        }
        wb.set_plugin_enabled_live(search_id.clone(), true, &mut q, window, cx);
        for pane in wb.sessions.pane_views.values() {
            assert!(pane.read(cx).is_search_available());
        }

        // 6. Re-enabling `pawsh.ssh_tunnels` immediately restores visibility and tab opening.
        wb.set_plugin_enabled_live(tunnels_id.clone(), true, &mut q, window, cx);
        let after_reenable = wb.with_render_view(window, cx, |_, view, _, _| {
            view.is_plugin_active("pawsh.ssh_tunnels")
        });
        assert!(after_reenable);
        wb.open_plugin_tab(
            tunnels_id.clone(),
            "tunnels".to_string(),
            "Tunnels".to_string(),
            None,
            None,
            window,
            cx,
        );
        assert!(wb.state.tabs.iter().any(|t| {
            t.plugin_view
                .as_ref()
                .is_some_and(|pv| pv.plugin_id == tunnels_id)
        }));

        wb.sessions.manager.close_all();
    })
    .expect("live plugin visibility lifecycle test");
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn startup_window_size_actions_memorization_and_click_cursor_setting_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{CoreTerminalAction, CoreWorkspaceAction};
    use pawsh_config::{ClickToMoveCursorMode, WindowSettings, WindowStartupSizeMode};

    // 1. `sync_relevant_config_hash` ignores machine-local remembered_* fields while tracking custom size.
    let mut cfg_a = AppConfig::default();
    let mut cfg_b = AppConfig::default();
    cfg_b.window.record_remembered_size(1600, 960, true);
    assert_eq!(
        sync_relevant_config_hash(&config_to_toml_table(&cfg_a)),
        sync_relevant_config_hash(&config_to_toml_table(&cfg_b))
    );
    cfg_a.window.startup_width = 1440;
    assert_ne!(
        sync_relevant_config_hash(&config_to_toml_table(&cfg_a)),
        sync_relevant_config_hash(&config_to_toml_table(&cfg_b))
    );

    let base_dir = std::env::temp_dir().join(format!(
        "pawsh-startup-size-test-{}-{}",
        std::process::id(),
        unix_epoch_ms()
    ));
    let _ = std::fs::remove_dir_all(&base_dir);
    let store = ConfigStore::at_dir(&base_dir);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());

    let win = cx.open_window(size(px(1360.0), px(840.0)), {
        let cfg_dir = base_dir.clone();
        let runtime = Arc::clone(&runtime);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            PawshWorkbench::new_multiwindow_for_test(&hub, &runtime, cfg_dir, 1, window, cx).0
        }
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        // 2. Observing window bounds in RememberLast mode records and flushes dimensions to config.toml.
        wb.on_window_bounds_observed(window, cx);
        wb.flush_remembered_window_size_sync(Some(window));
        assert_eq!(wb.state.config.window.remembered_width, Some(1360));
        assert_eq!(wb.state.config.window.remembered_height, Some(840));
        assert!(!wb.state.config.window.remembered_maximized);

        let reloaded = store.load_config_readonly().expect("saved config.toml");
        assert_eq!(reloaded.window.remembered_width, Some(1360));
        assert_eq!(reloaded.window.remembered_height, Some(840));

        // 3. Custom startup size & mode actions clamp and sync workspace UI inputs cleanly.
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetStartupSizeMode(WindowStartupSizeMode::Custom),
            window,
            cx,
        );
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetStartupSize {
                width: 1520,
                height: 920,
            },
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.window.resolved_startup_size(),
            (1520, 920, false)
        );
        assert_eq!(wb.state.workspace_ui.width_input.text(), "1520");
        assert_eq!(wb.state.workspace_ui.height_input.text(), "920");

        // 4. UseCurrentWindowSize captures live dimensions into custom startup fields.
        wb.handle_core_workspace_action(CoreWorkspaceAction::UseCurrentWindowSize, window, cx);
        assert_eq!(wb.state.config.window.startup_width, 1360);
        assert_eq!(wb.state.config.window.startup_height, 840);

        // 5. ResetStartupSize restores default 1240 x 780 and clears memorized state.
        wb.handle_core_workspace_action(CoreWorkspaceAction::ResetStartupSize, window, cx);
        assert_eq!(
            wb.state.config.window.startup_width,
            WindowSettings::DEFAULT_STARTUP_WIDTH
        );
        assert_eq!(
            wb.state.config.window.startup_height,
            WindowSettings::DEFAULT_STARTUP_HEIGHT
        );
        assert_eq!(wb.state.config.window.remembered_width, None);
        assert_eq!(wb.state.config.window.remembered_height, None);

        // 6. Click-to-move-cursor setting updates config live via CoreTerminalAction.
        assert_eq!(
            wb.state.config.terminal.click_to_move_cursor,
            ClickToMoveCursorMode::Click
        );
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetClickToMoveCursor(ClickToMoveCursorMode::AltClick),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.terminal.click_to_move_cursor,
            ClickToMoveCursorMode::AltClick
        );

        wb.sessions.manager.close_all();
    })
    .expect("startup window size and click-cursor workbench test");
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[gpui_kit::test]
fn new_local_session_working_folder_policies_popover_and_settings_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::CoreTerminalAction;
    use pawsh_core::LocalShellConfig;
    use pawsh_term::{
        LocalProfileCatalog, LocalProfileKind, LocalProfileSource, LocalTerminalProfile,
    };

    let base_dir = std::env::temp_dir().join(format!(
        "pawsh-working-folder-test-{}-{}",
        std::process::id(),
        unix_epoch_ms()
    ));
    let _ = std::fs::remove_dir_all(&base_dir);
    let cfg_dir = base_dir.join("config");
    let custom_dir = base_dir.join("custom-workspace");
    let active_dir = base_dir.join("active-workspace");
    let picked_dir = base_dir.join("picked-workspace");
    let missing_dir = base_dir.join("does-not-exist");
    std::fs::create_dir_all(&cfg_dir).expect("create cfg dir");
    std::fs::create_dir_all(&custom_dir).expect("create custom dir");
    std::fs::create_dir_all(&active_dir).expect("create active dir");
    std::fs::create_dir_all(&picked_dir).expect("create picked dir");

    let expected_custom =
        workspace_persistence::resolve_existing_cwd_dir(&custom_dir).expect("resolve custom dir");
    let expected_active =
        workspace_persistence::resolve_existing_cwd_dir(&active_dir).expect("resolve active dir");
    let expected_picked =
        workspace_persistence::resolve_existing_cwd_dir(&picked_dir).expect("resolve picked dir");

    let (rt, hub, _) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1100.0), px(720.0)), {
        let rt = Arc::clone(&rt);
        let hub = Arc::clone(&hub);
        move |window, cx| {
            let (mut wb, _, _) =
                PawshWorkbench::new_multiwindow_for_test(&hub, &rt, cfg_dir, 1, window, cx);
            wb.state.local_profiles = LocalProfileCatalog {
                profiles: vec![
                    LocalTerminalProfile {
                        id: "profile-default".to_string(),
                        name: "Primary Shell".to_string(),
                        tab_title: Some("Primary Shell".to_string()),
                        shell: LocalShellConfig::default(),
                        icon_hint: None,
                        kind: LocalProfileKind::PowerShell,
                        source: LocalProfileSource::SystemDetected,
                        wt_source: None,
                        is_default: true,
                        appearance: None,
                    },
                    LocalTerminalProfile {
                        id: "profile-secondary".to_string(),
                        name: "Secondary Shell".to_string(),
                        tab_title: Some("Secondary Shell".to_string()),
                        shell: LocalShellConfig::default(),
                        icon_hint: None,
                        kind: LocalProfileKind::GitBash,
                        source: LocalProfileSource::SystemDetected,
                        wt_source: None,
                        is_default: false,
                        appearance: None,
                    },
                ],
                settings_path: None,
            };
            wb
        }
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        // 1. Preferences -> Terminal custom working folder validation & focus isolation.
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetNewSessionWorkingDirMode(NewSessionWorkingDirMode::Custom),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.terminal.new_session_working_dir_mode,
            NewSessionWorkingDirMode::Custom
        );

        // Missing directory produces inline error and does NOT overwrite saved config.
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetDefaultWorkingDir(Some(missing_dir.clone())),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.working_dir_error.is_some());
        assert_eq!(wb.state.config.terminal.default_working_dir, None);

        // Valid directory persists and clears error with status confirmation.
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetDefaultWorkingDir(Some(custom_dir.clone())),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.working_dir_error.is_none());
        assert!(wb.state.terminal_ui.working_dir_status.is_some());
        assert!(wb.state.config.terminal.default_working_dir.is_some());

        // Focus isolation: focusing working_dir blurs font_input, and leaving Custom blurs working_dir.
        wb.handle_core_terminal_action(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetWorkingDirInputFocus(true),
            window,
            cx,
        );
        assert!(wb.state.terminal_ui.working_dir_focused);
        assert!(!wb.state.terminal_ui.font_input_focused);

        // 2. Custom mode: OpenLocalTab and SplitActive (target: None) both start in custom_dir.
        wb.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
        let tab_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(tab_cwd.as_ref(), Some(&expected_custom));

        wb.dispatch_host_action(
            HostAction::SplitActive {
                direction: SplitDirection::Horizontal,
                target: None,
            },
            window,
            cx,
        );
        let split_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(split_cwd.as_ref(), Some(&expected_custom));

        // 3. ReuseCurrent mode: blurs working_dir input and reuses the active tab's CWD.
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetNewSessionWorkingDirMode(NewSessionWorkingDirMode::ReuseCurrent),
            window,
            cx,
        );
        assert!(!wb.state.terminal_ui.working_dir_focused);

        wb.open_workspace_folder(&active_dir, false, window, cx);
        assert_eq!(
            wb.active_local_working_dir(cx).as_ref(),
            Some(&expected_active)
        );
        wb.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
        let reused_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(reused_cwd.as_ref(), Some(&expected_active));

        // 4. ProfileDefault mode + one-shot `core.new_tab_in_current_folder` command.
        wb.handle_core_terminal_action(
            CoreTerminalAction::SetNewSessionWorkingDirMode(
                NewSessionWorkingDirMode::ProfileDefault,
            ),
            window,
            cx,
        );
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(titlebar::CORE_CMD_NEW_TAB_IN_CURRENT_FOLDER)),
            window,
            cx,
        );
        let current_cmd_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(current_cmd_cwd.as_ref(), Some(&expected_active));

        // 5. Popover Working Folder selector + launching a specific profile in that folder.
        wb.set_active_popover(
            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
            cx,
        );
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}{}",
                titlebar::CORE_CMD_POPOVER_CWD_SET_PREFIX,
                picked_dir.display()
            ))),
            window,
            cx,
        );
        assert_eq!(
            wb.state.active_popover.as_ref().map(OverlayId::as_str),
            Some(titlebar::CORE_POPOVER_LOCAL_PROFILES),
            "selecting a popover working folder must keep the popover open"
        );
        assert!(matches!(
            wb.state.popover_working_dir,
            state::PopoverWorkingDirSelection::Custom(_)
        ));

        // Launch Secondary Shell (index 1) -> opens in picked_dir, closes popover, resets selection.
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}1",
                titlebar::CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX
            ))),
            window,
            cx,
        );
        assert!(wb.state.active_popover.is_none());
        assert_eq!(
            wb.state.popover_working_dir,
            state::PopoverWorkingDirSelection::Default
        );
        let launched_meta = wb.state.active_session_meta().expect("launched profile");
        assert_eq!(launched_meta.target.label, "Secondary Shell");
        let launched_cwd = launched_meta
            .target
            .as_local_config()
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(launched_cwd.as_ref(), Some(&expected_picked));

        // 6. Popover `Current` mode + splitting with Secondary Shell (index 1).
        wb.set_active_popover(
            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
            cx,
        );
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(titlebar::CORE_CMD_POPOVER_CWD_CURRENT)),
            window,
            cx,
        );
        assert_eq!(
            wb.state.popover_working_dir,
            state::PopoverWorkingDirSelection::CurrentTab
        );
        let panes_before = wb
            .state
            .active_tab_ref()
            .map_or(0, |t| t.layout.pane_count());
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::new(format!(
                "{}1",
                titlebar::CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX
            ))),
            window,
            cx,
        );
        let panes_after = wb
            .state
            .active_tab_ref()
            .map_or(0, |t| t.layout.pane_count());
        assert_eq!(panes_after, panes_before + 1);
        let split_profile_cwd = wb
            .state
            .active_session_meta()
            .and_then(|m| m.target.as_local_config())
            .and_then(|c| c.working_dir)
            .and_then(|p| workspace_persistence::resolve_existing_cwd_dir(&p));
        assert_eq!(split_profile_cwd.as_ref(), Some(&expected_picked));

        // 7. Missing custom folder in Custom mode falls back cleanly with a warning notice.
        wb.state.config.terminal.new_session_working_dir_mode = NewSessionWorkingDirMode::Custom;
        wb.state.config.terminal.default_working_dir = Some(missing_dir.clone());
        wb.state.active_notice = None;
        let tabs_before = wb.state.tabs.len();
        wb.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
        assert_eq!(wb.state.tabs.len(), tabs_before + 1);
        assert!(
            wb.state.active_notice.is_some(),
            "missing custom working folder should show a warning notice"
        );

        wb.sessions.manager.close_all();
    })
    .expect("working folder policies, popover, and settings test");
    cx.run_until_parked();

    let _ = std::fs::remove_dir_all(&base_dir);
}

#[cfg(feature = "plugin-ssh")]
#[gpui_kit::test]
fn new_ssh_host_dialog_workbench_lifecycle_never_panics(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{
        InputEvent as _, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
        MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource,
        TouchPhase,
    };
    use pawsh_core::BackdropMode;

    let (rt, hub, dir) = test_runtime_and_hub();
    std::fs::create_dir_all(&dir).unwrap();
    let ssh_cfg = dir.join("ssh_config");
    std::fs::write(
        &ssh_cfg,
        "Host existing\n    HostName 10.0.0.1\n    User alice\n\nHost *\n    ServerAliveInterval 30\n",
    )
    .unwrap();

    let (ssh_domain, ssh_ui) = pawsh_plugin_ssh::create_plugin_pair();
    let ssh_shared = Arc::clone(ssh_domain.shared_state());
    ssh_shared.write().ssh_config_path_override = Some(ssh_cfg);

    let ultra = MotionPolicy::ultra();
    cx.update(|cx| {
        cx.set_global(ultra);
        cx.set_reduce_motion(false);
    });

    let win = cx.open_window(size(px(1100.0), px(740.0)), |window, cx| {
        let (mut wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb.chrome.motion = ultra;
        wb.overlays.settings_motion = PresenceController::for_overlay(false, &wb.chrome.motion);
        wb.overlays.close_confirm_motion =
            PresenceController::for_overlay(false, &wb.chrome.motion);
        wb.overlays.popover_slot = PresenceSlot::new(&wb.chrome.motion);
        wb.overlays.overlay_slot = PresenceSlot::new(&wb.chrome.motion);
        wb.chrome.notice_slot = PresenceSlot::new(&wb.chrome.motion);
        let theme_mut = Arc::make_mut(&mut wb.chrome.theme);
        theme_mut.surface_style.backdrop_mode = BackdropMode::Acrylic;
        theme_mut.surface_style.blur_radius = 16.0;
        theme_mut.components.acrylic_blur = true;

        let pid = wb
            .services
            .plugin_host
            .register(Box::new(ssh_domain))
            .unwrap();
        wb.services
            .plugin_host
            .activate_plugin(&pid, &wb.state.config.plugins, &dir)
            .unwrap();
        wb.services.ui_extensions.register(Box::new(ssh_ui));
        let _ = wb
            .services
            .ui_extensions
            .activate(&pid, None, &dir, window, cx);
        wb
    });
    cx.run_until_parked();

    // 1. Open New Connection popover, then transition straight into New SSH Host modal
    //    (popover exits while host editor enters simultaneously).
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_action(
            HostAction::TogglePopover(OverlayId::new(
                pawsh_plugin_ssh::OVERLAY_NEW_CONNECTION_MENU,
            )),
            window,
            cx,
        );
    })
    .expect("open new connection menu popover");
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_actions(
            vec![
                HostAction::ClosePopover,
                HostAction::InvokeCommand(CommandId::new(pawsh_plugin_ssh::CMD_NEW_HOST)),
            ],
            window,
            cx,
        );
    })
    .expect("open new ssh host modal");
    for _ in 0..8 {
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
    }

    // 2. Type into Name, Tab -> Hostname, type hostname, scroll, click checkboxes/buttons
    let dispatch = |cx: &mut gpui_kit::TestAppContext, ev: PlatformInput| {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(ev, cx);
        })
        .unwrap();
    };

    // Type via EntityInputHandler (IME/text) + KeyDown (Tab)
    win.update(cx, |wb, window, cx| {
        use gpui_kit::EntityInputHandler as _;
        wb.replace_and_mark_text_in_range(None, "ceshi", None, window, cx);
        wb.replace_text_in_range(None, "生产服务器", window, cx);
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    // Tab to Hostname
    dispatch(
        cx,
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers::default(),
                key: "tab".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }),
    );
    win.update(cx, |wb, window, cx| {
        use gpui_kit::EntityInputHandler as _;
        wb.replace_text_in_range(None, "10.0.0.42", window, cx);
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    // Scroll modal body and move mouse around
    for dy in [-3.0_f32, -3.0, 2.0] {
        dispatch(
            cx,
            ScrollEvent {
                position: point(px(550.0), px(370.0)),
                delta: ScrollDelta::Lines(point(0.0, dy)),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::default(),
            }
            .to_platform_input(),
        );
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
    }

    // 3. Submit via clicking Save Host (or pressing Enter)
    // First press Enter -> saves host, closes overlay, persists config, starts exit animation!
    dispatch(
        cx,
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers::default(),
                key: "enter".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }),
    );
    for step in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(16));
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(120.0), px(100.0 + (step as f32) * 16.0)),
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
        );
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
    }

    assert_eq!(ssh_shared.read().saved_profiles.len(), 1);
    assert!(
        win.read_with(cx, |wb, _| wb.state.active_overlay.is_none())
            .unwrap()
    );

    // 4. Reopen New SSH Host modal, switch to PrivateKey + non-ASCII Windows key path,
    //    fill valid fields, and click Save Host via real mouse click!
    win.update(cx, |wb, window, cx| {
        wb.dispatch_host_actions(
            vec![
                HostAction::InvokeCommand(CommandId::new(pawsh_plugin_ssh::CMD_NEW_HOST)),
                HostAction::plugin_message(
                    pawsh_plugin_ssh::PLUGIN_ID,
                    pawsh_plugin_ssh::SshUiMessage::SetHostDraftAuth(
                        pawsh_plugin_ssh::HostAuthChoice::PrivateKey,
                    ),
                ),
            ],
            window,
            cx,
        );
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    // Tab through Name -> Hostname -> Port -> Username -> Group -> IdentityFile and type a
    // non-ASCII Windows key path (reproducing the UTF-8 char-boundary sync crash).
    win.update(cx, |wb, window, cx| {
        use gpui_kit::EntityInputHandler as _;
        wb.replace_text_in_range(None, "web-two", window, cx);
    })
    .unwrap();
    let send_tab = |cx: &mut gpui_kit::TestAppContext| {
        dispatch(
            cx,
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::default(),
                    key: "tab".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }),
        );
    };
    send_tab(cx); // -> Hostname
    win.update(cx, |wb, window, cx| {
        use gpui_kit::EntityInputHandler as _;
        wb.replace_text_in_range(None, "10.0.0.43", window, cx);
    })
    .unwrap();
    send_tab(cx); // -> Port
    send_tab(cx); // -> Username
    send_tab(cx); // -> Group
    send_tab(cx); // -> IdentityFile
    // Clear default `~/.ssh/id_ed25519` with Ctrl+U and type non-ASCII Windows path
    dispatch(
        cx,
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control: true,
                    ..Modifiers::default()
                },
                key: "u".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }),
    );
    win.update(cx, |wb, window, cx| {
        use gpui_kit::EntityInputHandler as _;
        wb.replace_text_in_range(None, r"D:\工作\密钥\id_ed25519", window, cx);
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    // Click bottom-right of modal card (560px wide centered in 1100px => left=270, right=830)
    // Footer is at bottom of 680px card centered in 740px => top=30, bottom=710; button ~ (780, 682)
    let mut clicked = false;
    for y_off in (16..96).step_by(8) {
        let pt = point(px(776.0), px(710.0 - (y_off as f32)));
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pt,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                position: pt,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                position: pt,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
            }),
        );
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        cx.run_until_parked();
        if win
            .read_with(cx, |wb, _| wb.state.active_overlay.is_none())
            .unwrap()
        {
            clicked = true;
            break;
        }
    }
    assert!(
        clicked,
        "clicking Save Host button in PawshWorkbench should submit and close modal"
    );
    assert_eq!(ssh_shared.read().saved_profiles.len(), 2);

    // Animate exit + debounced save timer
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, _, _| wb.sessions.manager.close_all())
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn adaptive_fg_process_poller_pauses_when_unfocused_or_idle_and_backs_off() {
    use super::startup::next_fg_poll_delay;

    // Unfocused/minimized windows pause completely regardless of command/activity state.
    assert_eq!(next_fg_poll_delay(0, false, true, true), None);
    assert_eq!(next_fg_poll_delay(0, false, false, false), None);

    // PTY activity immediately drops delay to snappy 250ms.
    assert_eq!(
        next_fg_poll_delay(5, true, false, true),
        Some(Duration::from_millis(250))
    );

    // Idle shell at prompt with no running command runs 1 verification poll (250ms) then pauses!
    assert_eq!(
        next_fg_poll_delay(0, true, false, false),
        Some(Duration::from_millis(250))
    );
    assert_eq!(next_fg_poll_delay(1, true, false, false), None);
    assert_eq!(next_fg_poll_delay(4, true, false, false), None);

    // Active running command backs off smoothly: 250ms -> 1s -> 3s -> 5s.
    assert_eq!(
        next_fg_poll_delay(0, true, true, false),
        Some(Duration::from_millis(250))
    );
    assert_eq!(
        next_fg_poll_delay(1, true, true, false),
        Some(Duration::from_secs(1))
    );
    assert_eq!(
        next_fg_poll_delay(2, true, true, false),
        Some(Duration::from_secs(3))
    );
    assert_eq!(
        next_fg_poll_delay(3, true, true, false),
        Some(Duration::from_secs(3))
    );
    assert_eq!(
        next_fg_poll_delay(4, true, true, false),
        Some(Duration::from_secs(5))
    );
    assert_eq!(
        next_fg_poll_delay(10, true, true, false),
        Some(Duration::from_secs(5))
    );
}

#[gpui_kit::test]
fn workbench_config_recovery_preserves_last_good_reloads_fix_and_resets_safely(
    cx: &mut gpui_kit::TestAppContext,
) {
    use super::a11y::A11Y_NODE_CONFIG_RECOVERY_BANNER;
    use super::config_recovery_banner::ConfigRecoveryAction;
    use crate::workspace_hub::SharedConfigWatchEvent;
    use pawsh_config::{
        ConfigError, ConfigStore, ConfigWatchEvent, ConfigWatchOptions, ConfigWatchState,
    };

    let dir = std::env::temp_dir().join(format!(
        "pawsh-wb-recovery-test-{}-{}",
        std::process::id(),
        pawsh_core::unix_epoch_ms()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp config dir");

    let store = ConfigStore::at_dir(&dir);
    let mut good_cfg = AppConfig::default();
    good_cfg.terminal.font_size = 18.0;
    store
        .save_config(&good_cfg)
        .expect("save good initial config");

    let win = cx.open_window(size(px(960.0), px(640.0)), {
        let store = store.clone();
        let good_cfg = good_cfg.clone();
        move |window, cx| {
            let (mut wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
            wb.state.config_store = store;
            wb.state.config = good_cfg;
            wb.state.base_font_size = wb.state.config.terminal.font_size;
            wb.layout.focus_handle.focus(window, cx);
            wb
        }
    });
    cx.run_until_parked();

    // 1. Corrupt edit via hot-reload watcher -> enters recovery, preserves 18.0 in memory,
    //    blocks save_config, mounts persistent recovery banner & a11y alert node.
    let mut watcher = ConfigWatchState::new(
        store.clone(),
        &good_cfg,
        ConfigWatchOptions {
            poll_interval: Duration::from_millis(20),
            debounce: Duration::from_millis(50),
            watch_themes: false,
        },
    );
    let broken_v1 = "[terminal]\nfont_size = 18.0\nbroken = [[\n";
    std::fs::write(store.config_path(), broken_v1).expect("write broken config");
    let t0 = Instant::now();
    let _ = watcher.poll_once(t0);
    let watch_events = watcher.poll_once(t0 + Duration::from_millis(100));
    assert_eq!(watch_events.len(), 1);
    let shared_fail = SharedConfigWatchEvent::from_watch_event(watch_events[0].clone(), 1);

    win.update(cx, |wb, window, cx| {
        wb.apply_external_config_watch_event(&shared_fail, window, cx);
        assert_eq!(wb.state.config.terminal.font_size, 18.0);
        assert!(wb.state.config_store.is_in_recovery());
        let rec = wb
            .chrome
            .config_recovery
            .as_ref()
            .expect("recovery banner active");
        assert_eq!(rec.error_line, Some(3));
        assert!(rec.backup_path.as_ref().is_some_and(|p| p.exists()));
        assert!(
            wb.overlays
                .a11y
                .tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_BANNER)
                .is_some()
        );
        assert!(matches!(
            wb.state.config_store.save_config(&wb.state.config),
            Err(ConfigError::ReadOnlyRecovery { .. })
        ));
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    // 2. Clicking Reload while file is still broken on line 2 updates line/column and stays in recovery.
    std::fs::write(store.config_path(), "[terminal]\nfont_size = \"nan\"\n")
        .expect("write second broken config");
    win.update(cx, |wb, window, cx| {
        wb.handle_config_recovery_action(ConfigRecoveryAction::Reload, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |wb, _, _| {
        assert!(wb.state.config_store.is_in_recovery());
        let rec = wb
            .chrome
            .config_recovery
            .as_ref()
            .expect("still in recovery");
        assert_eq!(rec.error_line, Some(2));
        assert_eq!(rec.error_column, Some(13));
        assert_eq!(wb.state.config.terminal.font_size, 18.0);
    })
    .unwrap();

    // 3. Fixing config.toml and clicking Reload exits recovery, removes banner, and applies 20.5.
    std::fs::write(store.config_path(), "[terminal]\nfont_size = 20.5\n").expect("write fix");
    win.update(cx, |wb, window, cx| {
        wb.handle_config_recovery_action(ConfigRecoveryAction::Reload, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |wb, _, _| {
        assert!(!wb.state.config_store.is_in_recovery());
        assert!(wb.chrome.config_recovery.is_none());
        assert_eq!(wb.state.config.terminal.font_size, 20.5);
        assert!(
            wb.overlays
                .a11y
                .tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_BANNER)
                .is_none()
        );
    })
    .unwrap();

    // 4. Re-entering recovery and clicking Reset to defaults keeps the backup, exits recovery,
    //    and writes clean defaults.
    let broken_v2 = "[terminal\ncorrupt = !!\n";
    std::fs::write(store.config_path(), broken_v2).expect("write broken v2");
    let _ = store.load_config().expect_err("re-enter recovery");
    let rec_v2 = store.recovery_state().expect("recovery v2");
    let preserved_backup = rec_v2.backup_path.clone().expect("backup v2 path");
    let fail_v2 = SharedConfigWatchEvent::from_watch_event(
        ConfigWatchEvent::ReloadFailed {
            path: store.config_path(),
            error: rec_v2.error_message.clone(),
            recovery: rec_v2,
        },
        2,
    );
    win.update(cx, |wb, window, cx| {
        wb.apply_external_config_watch_event(&fail_v2, window, cx);
        assert!(wb.chrome.config_recovery.is_some());
        wb.handle_config_recovery_action(ConfigRecoveryAction::ResetToDefaults, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |wb, _, _| {
        assert!(!wb.state.config_store.is_in_recovery());
        assert!(wb.chrome.config_recovery.is_none());
        assert_eq!(
            wb.state.config.terminal.font_size,
            AppConfig::default().terminal.font_size
        );
        assert!(preserved_backup.exists());
        wb.sessions.manager.close_all();
    })
    .unwrap();

    let reloaded_disk = store.load_config().expect("clean defaults persisted");
    assert_eq!(reloaded_disk, AppConfig::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn visual_bell_pane_isolation_toggle_reduced_motion_and_clean_stop(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::terminal_tab::{TerminalAdvancedAction, dispatch_advanced_action};
    use crate::terminal_pane::visual_bell::{
        VISUAL_BELL_ANIMATED_MAX_MS, VISUAL_BELL_REDUCED_MOTION_MS, VisualBellMode,
    };
    use pawsh_core::SessionControlEvent;
    use pawsh_motion::MotionPolicy;

    let mut ids = None;
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
        wb.chrome.motion = MotionPolicy::balanced();
        wb.state.config.terminal.visual_bell = true;
        wb.push_appearance_to_all_panes(cx);
        ids = Some((p1, s1, p2, s2));
        wb
    });
    let (pane_1_id, session_1, pane_2_id, session_2) = ids.expect("split pane IDs");
    cx.run_until_parked();

    // 1. Animated mode: BEL on session_1 triggers visual bell ONLY on pane_1 (pane isolation!).
    win.update(cx, |wb, window, cx| {
        wb.chrome.motion = MotionPolicy::balanced();
        cx.set_reduce_motion(false);
        wb.push_appearance_to_all_panes(cx);
        wb.handle_control_event_batch(vec![(session_1, SessionControlEvent::Bell)], window, cx);
        let p1 = wb.sessions.pane_views[&pane_1_id].read(cx);
        let p2 = wb.sessions.pane_views[&pane_2_id].read(cx);
        assert!(p1.is_visual_bell_active());
        assert_eq!(
            p1.visual_bell_mode_for_test(),
            Some(VisualBellMode::Animated)
        );
        assert!(p1.has_visual_bell_task_for_test());
        assert!(!p2.is_visual_bell_active());
        assert!(!p2.has_visual_bell_task_for_test());
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    // Advancing past the animation duration cleans up both state and timer task (0 idle churn).
    cx.executor()
        .advance_clock(Duration::from_millis(VISUAL_BELL_ANIMATED_MAX_MS + 50));
    cx.run_until_parked();
    win.update(cx, |wb, _, cx| {
        let p1 = wb.sessions.pane_views[&pane_1_id].read(cx);
        assert!(!p1.is_visual_bell_active());
        assert!(!p1.has_visual_bell_task_for_test());
    })
    .unwrap();

    // 2. Reduced Motion: BEL on session_2 uses static border with one-shot timer, never flickering.
    win.update(cx, |wb, window, cx| {
        cx.set_reduce_motion(true);
        wb.chrome.motion = MotionPolicy::instant();
        wb.push_appearance_to_all_panes(cx);
        wb.handle_control_event_batch(vec![(session_2, SessionControlEvent::Bell)], window, cx);
        let p1 = wb.sessions.pane_views[&pane_1_id].read(cx);
        let p2 = wb.sessions.pane_views[&pane_2_id].read(cx);
        assert!(!p1.is_visual_bell_active());
        assert!(p2.is_visual_bell_active());
        assert_eq!(
            p2.visual_bell_mode_for_test(),
            Some(VisualBellMode::ReducedMotionStatic)
        );
        assert!(p2.has_visual_bell_task_for_test());
    })
    .unwrap();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();

    // Rapid repeat BEL mid-hold extends static hold without clearing or flickering.
    cx.executor()
        .advance_clock(Duration::from_millis(VISUAL_BELL_REDUCED_MOTION_MS / 2));
    win.update(cx, |wb, window, cx| {
        wb.handle_control_event_batch(vec![(session_2, SessionControlEvent::Bell)], window, cx);
        let p2 = wb.sessions.pane_views[&pane_2_id].read(cx);
        assert!(p2.is_visual_bell_active());
        assert_eq!(
            p2.visual_bell_mode_for_test(),
            Some(VisualBellMode::ReducedMotionStatic)
        );
    })
    .unwrap();

    // After the extended hold expires, the one-shot timer stops cleanly.
    cx.executor()
        .advance_clock(Duration::from_millis(VISUAL_BELL_REDUCED_MOTION_MS + 50));
    cx.run_until_parked();
    win.update(cx, |wb, _, cx| {
        let p2 = wb.sessions.pane_views[&pane_2_id].read(cx);
        assert!(!p2.is_visual_bell_active());
        assert!(!p2.has_visual_bell_task_for_test());
    })
    .unwrap();

    // 3. Disabling `visual_bell` via Preferences action clears active flash and suppresses future BELs.
    win.update(cx, |wb, window, cx| {
        wb.handle_control_event_batch(vec![(session_1, SessionControlEvent::Bell)], window, cx);
        assert!(
            wb.sessions.pane_views[&pane_1_id]
                .read(cx)
                .is_visual_bell_active()
        );

        dispatch_advanced_action(TerminalAdvancedAction::SetVisualBell(false), window, cx);
    })
    .unwrap();
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        assert!(!wb.state.config.terminal.visual_bell);
        assert!(
            !wb.sessions.pane_views[&pane_1_id]
                .read(cx)
                .is_visual_bell_active()
        );
        assert!(
            !wb.sessions.pane_views[&pane_1_id]
                .read(cx)
                .has_visual_bell_task_for_test()
        );

        wb.handle_control_event_batch(
            vec![
                (session_1, SessionControlEvent::Bell),
                (session_2, SessionControlEvent::Bell),
            ],
            window,
            cx,
        );
        assert!(
            !wb.sessions.pane_views[&pane_1_id]
                .read(cx)
                .is_visual_bell_active()
        );
        assert!(
            !wb.sessions.pane_views[&pane_2_id]
                .read(cx)
                .is_visual_bell_active()
        );
        wb.sessions.manager.close_all();
    })
    .unwrap();
}

#[gpui_kit::test]
fn per_profile_appearance_live_updates_split_panes_and_global_inheritance(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{CoreProfileEditorAction, CoreTerminalAction};
    use pawsh_core::{
        AppearanceOverrides, BackgroundImageFit, CursorShape, LocalShellConfig, SplitDirection,
    };
    use pawsh_term::{
        LocalProfileCatalog, LocalProfileKind, LocalProfileSource, LocalTerminalProfile,
    };
    use pawsh_ui::AppearanceEditorAction;

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let hub = Arc::new(WorkspaceHubState::new());
    let cfg_dir = std::env::temp_dir().join(format!(
        "pawsh-p23-profile-appearance-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cfg_dir);
    std::fs::create_dir_all(&cfg_dir).expect("create temp dir");

    let win = cx.add_window({
        let rt = Arc::clone(&rt);
        let hub = Arc::clone(&hub);
        let cfg_dir = cfg_dir.clone();
        move |window, cx| {
            let (mut wb, _, _) =
                PawshWorkbench::new_multiwindow_for_test(&hub, &rt, cfg_dir, 1, window, cx);
            let ops_overrides = AppearanceOverrides {
                theme: Some("pawsh-core-light".to_string()),
                font_family: Some("Fira Code".to_string()),
                font_size: Some(16.0),
                line_height: Some(1.42),
                cursor_shape: Some(CursorShape::Underline),
                cursor_blink: Some(false),
                opacity: Some(0.82),
                background_image: Some("~/Pictures/ops.png".to_string()),
                background_image_opacity: Some(0.25),
                background_image_fit: Some(BackgroundImageFit::Contain),
            };
            wb.state
                .config
                .profile_appearances
                .set("profile-ops", Some(ops_overrides));
            wb.state.local_profiles = LocalProfileCatalog {
                profiles: vec![
                    LocalTerminalProfile {
                        id: "profile-dev".to_string(),
                        name: "Dev Shell".to_string(),
                        tab_title: Some("Dev Shell".to_string()),
                        shell: LocalShellConfig::default(),
                        icon_hint: None,
                        kind: LocalProfileKind::UnixShell,
                        source: LocalProfileSource::SystemDetected,
                        wt_source: None,
                        is_default: true,
                        appearance: None,
                    },
                    LocalTerminalProfile {
                        id: "profile-ops".to_string(),
                        name: "Ops Shell".to_string(),
                        tab_title: Some("Ops Shell".to_string()),
                        shell: LocalShellConfig::default(),
                        icon_hint: None,
                        kind: LocalProfileKind::UnixShell,
                        source: LocalProfileSource::SystemDetected,
                        wt_source: None,
                        is_default: false,
                        appearance: None,
                    },
                ],
                settings_path: None,
            };
            wb.sync_local_profile_appearances();
            wb
        }
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        // 1. Open two split panes side-by-side: Dev Shell (inherits global) and Ops Shell (overridden).
        let dev_target = wb.state.local_profiles.profiles[0].to_session_target();
        let ops_target = wb.state.local_profiles.profiles[1].to_session_target();

        let (_, dev_pane, _) = wb.open_new_tab_returning_ids(&dev_target, window, cx);
        let (_, ops_pane, _) = wb
            .split_pane_directional_returning_ids(
                dev_pane,
                crate::ipc::SplitPaneDirection::Right,
                &ops_target,
                window,
                cx,
            )
            .expect("split ops pane");

        {
            let dev_ref = wb.sessions.pane_views[&dev_pane].read(cx);
            let ops_ref = wb.sessions.pane_views[&ops_pane].read(cx);
            assert_eq!(
                dev_ref.theme_for_test().palette.id,
                wb.chrome.theme.palette.id
            );
            assert_eq!(ops_ref.theme_for_test().palette.id, "pawsh-core-light");
            assert_eq!(
                ops_ref.terminal_settings_for_test().font_family,
                "Fira Code"
            );
            assert!((ops_ref.terminal_settings_for_test().font_size - 16.0).abs() < 0.001);
            assert_eq!(
                ops_ref.terminal_settings_for_test().cursor_style,
                CursorShape::Underline
            );
            assert!(!ops_ref.terminal_settings_for_test().cursor_blink);
            assert!((ops_ref.theme_for_test().eff_window_opacity - 0.82).abs() < 0.001);
            assert!(ops_ref.visual_effects_for_test().has_wallpaper());
            assert!(!dev_ref.visual_effects_for_test().has_wallpaper());
        }

        // 2. Changing global font size updates Dev pane (inherited) while Ops pane keeps 16.0pt!
        wb.handle_core_terminal_action(CoreTerminalAction::SetFontSize(14.5), window, cx);
        {
            let dev_ref = wb.sessions.pane_views[&dev_pane].read(cx);
            let ops_ref = wb.sessions.pane_views[&ops_pane].read(cx);
            assert!((dev_ref.terminal_settings_for_test().font_size - 14.5).abs() < 0.001);
            assert!((ops_ref.terminal_settings_for_test().font_size - 16.0).abs() < 0.001);
        }

        // 3. Edit Dev Shell appearance live via Local Profile Appearance Editor dialog and save!
        wb.handle_core_terminal_action(
            CoreTerminalAction::OpenProfileAppearanceEditor("profile-dev".to_string()),
            window,
            cx,
        );
        assert!(wb.overlays.profile_editor.is_some());
        wb.handle_profile_editor_action(
            CoreProfileEditorAction::Appearance(AppearanceEditorAction::SetCursorShape(Some(
                CursorShape::Beam,
            ))),
            window,
            cx,
        );
        wb.handle_profile_editor_action(
            CoreProfileEditorAction::Appearance(AppearanceEditorAction::SetOpacityPct(Some(88))),
            window,
            cx,
        );
        wb.handle_profile_editor_action(CoreProfileEditorAction::Save, window, cx);

        assert!(wb.overlays.profile_editor.is_none());
        assert!(
            wb.state
                .config
                .profile_appearances
                .get("profile-dev")
                .is_some()
        );
        {
            let dev_ref = wb.sessions.pane_views[&dev_pane].read(cx);
            assert_eq!(
                dev_ref.terminal_settings_for_test().cursor_style,
                CursorShape::Beam
            );
            assert!((dev_ref.theme_for_test().eff_window_opacity - 0.88).abs() < 0.001);
            // Still inherits live global font size (14.5pt) because only cursor & opacity were overridden!
            assert!((dev_ref.terminal_settings_for_test().font_size - 14.5).abs() < 0.001);
        }

        // 4. Resetting Ops Shell overrides back to Inherit immediately reverts the already-open pane!
        wb.handle_core_terminal_action(
            CoreTerminalAction::OpenProfileAppearanceEditor("profile-ops".to_string()),
            window,
            cx,
        );
        wb.handle_profile_editor_action(
            CoreProfileEditorAction::Appearance(AppearanceEditorAction::ResetAll),
            window,
            cx,
        );
        wb.handle_profile_editor_action(CoreProfileEditorAction::Save, window, cx);
        assert!(
            wb.state
                .config
                .profile_appearances
                .get("profile-ops")
                .is_none()
        );
        {
            let ops_ref = wb.sessions.pane_views[&ops_pane].read(cx);
            assert_eq!(
                ops_ref.theme_for_test().palette.id,
                wb.chrome.theme.palette.id
            );
            assert!((ops_ref.terminal_settings_for_test().font_size - 14.5).abs() < 0.001);
            assert!(!ops_ref.visual_effects_for_test().has_wallpaper());
        }

        let _ = SplitDirection::Horizontal;
        wb.sessions.manager.close_all();
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(&cfg_dir);
}

#[gpui_kit::test]
fn shell_integration_mode_syncs_session_manager_and_legacy_cleanup_command_opens_section(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{CoreTerminalAction, TAB_TERMINAL};
    use pawsh_config::ShellIntegrationMode;
    use pawsh_plugin_api::{CommandId, HostAction};

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
        actions::register_core_commands(wb.services.plugin_host.commands_mut());
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        assert_eq!(
            wb.state.config.terminal.shell_integration,
            ShellIntegrationMode::Auto
        );
        assert!(wb.sessions.manager.auto_shell_integration());
        assert!(
            wb.services
                .plugin_host
                .commands()
                .get(&CommandId::from("core.remove_legacy_shell_integration"))
                .is_some()
        );

        wb.handle_core_terminal_action(
            CoreTerminalAction::SetShellIntegrationMode(ShellIntegrationMode::Manual),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.terminal.shell_integration,
            ShellIntegrationMode::Manual
        );
        assert!(!wb.sessions.manager.auto_shell_integration());

        wb.handle_core_terminal_action(
            CoreTerminalAction::SetShellIntegrationMode(ShellIntegrationMode::Off),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.terminal.shell_integration,
            ShellIntegrationMode::Off
        );
        assert!(!wb.sessions.manager.auto_shell_integration());

        wb.handle_core_terminal_action(
            CoreTerminalAction::SetShellIntegrationMode(ShellIntegrationMode::Auto),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.terminal.shell_integration,
            ShellIntegrationMode::Auto
        );
        assert!(wb.sessions.manager.auto_shell_integration());

        // Invoking the Command Palette command opens Preferences -> Terminal anchored at shell_integration.
        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::from("core.remove_legacy_shell_integration")),
            window,
            cx,
        );
        assert!(wb.state.settings_open);
        assert_eq!(wb.state.active_settings_tab, TAB_TERMINAL);
        assert_eq!(
            wb.state
                .settings_search_ui
                .highlighted_target
                .as_ref()
                .map(|t| t.anchor_id.as_str()),
            Some("shell_integration")
        );

        wb.sessions.manager.close_all();
    })
    .unwrap();
}

#[gpui_kit::test]
fn history_ctrl_r_intercept_vs_off_and_clear_history_confirmation_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use super::history_overlay::{ClearHistoryConfirmAction, HistoryOverlayAction};
    use pawsh_config::CtrlRMode;

    let (rt, hub, dir) = test_runtime_and_hub();
    let mut active_session = None;
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, tabs, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        active_session = Some(tabs[0].2);
        wb
    });
    cx.run_until_parked();
    let sid = active_session.expect("active test session");

    win.update(cx, |wb, window, cx| {
        // 1. OSC 133 recording applies leading-space skip AND mandatory P1.5 redaction.
        wb.record_osc133_completed_command(
            sid,
            "cargo test --workspace".to_string(),
            false,
            Some(0),
            Some(250),
            Some("/repo/pawsh".to_string()),
        );
        wb.record_osc133_completed_command(
            sid,
            "echo secret_space_ignored".to_string(),
            true,
            Some(0),
            Some(5),
            Some("/repo/pawsh".to_string()),
        );
        wb.record_osc133_completed_command(
            sid,
            "export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE".to_string(),
            false,
            Some(0),
            Some(10),
            Some("/repo/pawsh".to_string()),
        );
        assert_eq!(wb.services.history_service.cached_len(), 2);
        let stored = wb.services.history_service.recent_records(10);
        assert!(
            stored
                .iter()
                .all(|r| !r.command.contains("AKIAIOSFODNN7EXAMPLE"))
        );
        assert!(
            stored
                .iter()
                .any(|r| r.command.contains("[REDACTED_AWS_KEY]"))
        );

        // 2. Ctrl+R in `Intercept` mode opens fuzzy overlay, blocks prompt nav actions, and
        //    supports single-entry delete.
        assert_eq!(wb.state.config.history.ctrl_r_mode, CtrlRMode::Intercept);
        assert!(!wb.prompt_action_blocked_by_modal());
        wb.open_history_search_overlay(window, cx);
        assert!(wb.overlays.history_overlay.is_some());
        assert!(wb.prompt_action_blocked_by_modal());
        assert_eq!(
            wb.overlays
                .history_overlay
                .as_ref()
                .map(|o| o.results.len()),
            Some(2)
        );
        wb.handle_history_overlay_action(HistoryOverlayAction::DeleteSelected, window, cx);
        assert_eq!(wb.services.history_service.cached_len(), 1);
        assert_eq!(
            wb.overlays
                .history_overlay
                .as_ref()
                .map(|o| o.results.len()),
            Some(1)
        );
        wb.handle_history_overlay_action(HistoryOverlayAction::Close, window, cx);
        assert!(wb.overlays.history_overlay.is_none());
        assert!(!wb.prompt_action_blocked_by_modal());

        // 3. Toggling Ctrl+R mode switches cleanly between `Off` and `Intercept`.
        wb.toggle_ctrl_r_mode_command(cx);
        assert_eq!(wb.state.config.history.ctrl_r_mode, CtrlRMode::Off);
        wb.toggle_ctrl_r_mode_command(cx);
        assert_eq!(wb.state.config.history.ctrl_r_mode, CtrlRMode::Intercept);

        // 4. Clear History confirmation modal blocks prompt actions, clears local history only
        //    on Confirm, and surfaces explicit error notices when disk delete/clear fails.
        wb.open_clear_history_confirm(window, cx);
        assert!(wb.overlays.clear_history_confirm_open);
        assert!(wb.prompt_action_blocked_by_modal());
        wb.handle_clear_history_confirm_action(ClearHistoryConfirmAction::Cancel, window, cx);
        assert!(!wb.overlays.clear_history_confirm_open);
        assert!(!wb.prompt_action_blocked_by_modal());
        assert_eq!(wb.services.history_service.cached_len(), 1);

        wb.apply_delete_history_result(99, Err(pawsh_core::HistoryStoreError::WorkerClosed), cx);
        assert_eq!(
            wb.state.active_notice.as_ref().map(|n| n.notice.level),
            Some(NoticeLevel::Error)
        );
        wb.apply_clear_history_result(Err(pawsh_core::HistoryStoreError::WorkerClosed), cx);
        assert_eq!(
            wb.state.active_notice.as_ref().map(|n| n.notice.level),
            Some(NoticeLevel::Error)
        );
        assert!(
            wb.state
                .active_notice
                .as_ref()
                .is_some_and(|n| !n.notice.message.contains("Command history cleared"))
        );

        wb.open_clear_history_confirm(window, cx);
        assert!(wb.overlays.clear_history_confirm_open);
        wb.handle_clear_history_confirm_action(ClearHistoryConfirmAction::Confirm, window, cx);
        assert!(!wb.overlays.clear_history_confirm_open);
        assert_eq!(wb.services.history_service.cached_len(), 0);
        assert_eq!(
            wb.state.active_notice.as_ref().map(|n| n.notice.level),
            Some(NoticeLevel::Success)
        );

        wb.sessions.manager.close_all();
    })
    .expect("workbench history lifecycle assertions");
}

#[gpui_kit::test]
fn titlebar_button_visibility_actions_update_config_shared_state_and_render(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::CoreWorkspaceAction;
    use pawsh_plugin_api::{TitlebarButtonDescriptor, TitlebarSlot};

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetTitlebarButtonVisible {
                button_id: titlebar::CORE_TITLEBAR_BTN_NEW_WINDOW.to_string(),
                visible: false,
            },
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.ui.hidden_titlebar_buttons,
            vec![titlebar::CORE_TITLEBAR_BTN_NEW_WINDOW.to_string()]
        );
        assert_eq!(
            cx.global::<AppSharedContext>()
                .shared_hidden_titlebar_buttons,
            vec![titlebar::CORE_TITLEBAR_BTN_NEW_WINDOW.to_string()]
        );

        let core_btns = titlebar::core_titlebar_buttons();
        assert_eq!(
            core_btns.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            vec![
                titlebar::CORE_TITLEBAR_BTN_NEW_WINDOW,
                titlebar::CORE_TITLEBAR_BTN_ALWAYS_ON_TOP,
            ]
        );
        assert!(
            core_btns
                .iter()
                .all(|b| b.slot == TitlebarSlot::Right && b.icon_path.is_some())
        );

        let all_btns: Vec<TitlebarButtonDescriptor> =
            titlebar::all_titlebar_buttons(&wb.services.ui_extensions);
        assert_eq!(all_btns.len(), core_btns.len());

        wb.handle_core_workspace_action(CoreWorkspaceAction::ResetTitlebarButtons, window, cx);
        assert_eq!(
            wb.state.config.ui.hidden_titlebar_buttons,
            Vec::<String>::new()
        );
        assert_eq!(
            cx.global::<AppSharedContext>()
                .shared_hidden_titlebar_buttons,
            Vec::<String>::new()
        );

        wb.sessions.manager.close_all();
    })
    .expect("titlebar button visibility assertions");
}

#[gpui_kit::test]
fn side_panel_dock_actions_commands_and_history_guarded_execution_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::CoreWorkspaceAction;
    use pawsh_config::SidePanelDock;
    use pawsh_plugin_api::{
        CommandExecutionContext, CommandInterceptDecision, GuardSeverity, HookFlags, PawshPlugin,
        PluginActivateContext, PluginCapabilities, PluginCategory, PluginManifest, PluginResult,
    };

    struct TestProdGuardPlugin;

    impl PawshPlugin for TestProdGuardPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest {
                id: PluginId::from("test.prod_guard"),
                name: "Test Prod Guard",
                version: "0.1.0",
                description: "Intercepts rm -rf commands",
                author: "Pawsh Test",
                category: PluginCategory::Utility,
                capabilities: PluginCapabilities::SESSION_HOOKS,
                optional_dependencies: &[],
                enabled_by_default: true,
            }
        }

        fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
            ctx.subscribe_hooks(HookFlags::ON_COMMAND_INTERCEPT)?;
            Ok(())
        }

        fn before_command_execute(
            &self,
            ctx: &CommandExecutionContext,
        ) -> CommandInterceptDecision {
            if ctx.command.contains("rm -rf") {
                CommandInterceptDecision::Confirm {
                    rule_id: "prod-rm-rf".to_string(),
                    reason: "Destructive command blocked in PROD".to_string(),
                    matched_pattern: Some("rm -rf".to_string()),
                    severity: GuardSeverity::Critical,
                    require_typed_confirmation: Some("DELETE".to_string()),
                }
            } else {
                CommandInterceptDecision::Allow
            }
        }
    }

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1024.0), px(680.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        // 1. CoreWorkspaceAction::SetPluginPanelDock updates config, lock-free registry, and AppSharedContext.
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetPluginPanelDock {
                plugin_id: "pawsh.ssh".to_string(),
                dock: SidePanelDock::Right,
            },
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.ui.plugin_panel_docks.get("pawsh.ssh"),
            Some(&SidePanelDock::Right)
        );
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective("pawsh.ssh", SidePanelDock::Left),
            SidePanelDock::Right
        );
        assert_eq!(
            cx.global::<AppSharedContext>()
                .shared_plugin_panel_docks
                .get("pawsh.ssh"),
            Some(&SidePanelDock::Right)
        );

        // 2. HostAction::TogglePluginPanelDock & dynamic Command Palette actions toggle cleanly.
        wb.dispatch_host_action(
            HostAction::TogglePluginPanelDock(PluginId::from("pawsh.ssh")),
            window,
            cx,
        );
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective("pawsh.ssh", SidePanelDock::Left),
            SidePanelDock::Left
        );

        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::from("core.panel_dock.right:pawsh.history")),
            window,
            cx,
        );
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective("pawsh.history", SidePanelDock::Left),
            SidePanelDock::Right
        );

        wb.dispatch_host_action(
            HostAction::InvokeCommand(CommandId::from("core.panel_dock.left:pawsh.history")),
            window,
            cx,
        );
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective("pawsh.history", SidePanelDock::Right),
            SidePanelDock::Left
        );

        wb.handle_core_workspace_action(CoreWorkspaceAction::ResetPluginPanelDocks, window, cx);
        assert!(wb.state.config.ui.plugin_panel_docks.is_empty());
        assert!(wb.layout.panel_dock_registry.snapshot().is_empty());
        assert!(
            cx.global::<AppSharedContext>()
                .shared_plugin_panel_docks
                .is_empty()
        );

        // 3. HostAction::ShowNotice surfaces notice cleanly on active session.
        let active_sid = wb
            .state
            .active_pane_and_session()
            .expect("active session")
            .1;
        wb.dispatch_host_action(
            HostAction::ShowNotice {
                session_id: Some(active_sid),
                notice: SessionNotice::success("Imported 42 commands from prod-api", 3_000),
            },
            window,
            cx,
        );
        assert_eq!(
            wb.state.active_notice.as_ref().map(|n| n.notice.level),
            Some(NoticeLevel::Success)
        );

        // 4. HostAction::ExecuteGuardedCommand MUST route through command-execution interceptor
        //    and open the command guard modal on hazardous commands!
        let pid = wb
            .services
            .plugin_host
            .register(Box::new(TestProdGuardPlugin))
            .expect("register guard plugin");
        wb.services
            .plugin_host
            .activate_plugin(&pid, &wb.state.config.plugins, &dir)
            .expect("activate guard plugin");
        assert!(wb.overlays.command_guard_pending.is_none());

        wb.dispatch_host_action(
            HostAction::ExecuteGuardedCommand {
                session_id: active_sid,
                command: "rm -rf /var/data".to_string(),
            },
            window,
            cx,
        );
        assert!(
            wb.overlays.command_guard_pending.is_some(),
            "ExecuteGuardedCommand must trigger command guard modal for hazardous command"
        );
        assert_eq!(
            wb.overlays
                .command_guard_pending
                .as_ref()
                .map(|p| p.command.as_str()),
            Some("rm -rf /var/data")
        );

        wb.sessions.manager.close_all();
    })
    .expect("side panel dock and guarded execution assertions");
}

#[cfg(feature = "plugin-history")]
#[gpui_kit::test]
fn reset_plugin_panel_docks_restores_history_to_right_consistently(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::CoreWorkspaceAction;
    use pawsh_config::SidePanelDock;
    use pawsh_plugin_history::{HistoryPanelMessage, PLUGIN_ID as HISTORY_PLUGIN_ID};

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1024.0), px(680.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.services
            .plugin_host
            .services()
            .register_core(Arc::clone(&wb.layout.panel_dock_registry));
        wb.services
            .plugin_host
            .services()
            .register_core(Arc::clone(&wb.services.history_service));

        let (domain, ui) = pawsh_plugin_history::create_plugin();
        let pid = wb
            .services
            .plugin_host
            .register(domain)
            .expect("register history");
        wb.services.ui_extensions.register(ui);
        wb.services
            .plugin_host
            .activate_plugin(&pid, &wb.state.config.plugins, &dir)
            .expect("activate history domain");
        let _ = wb.services.ui_extensions.activate(
            &pid,
            wb.state.config.plugins.raw_settings(HISTORY_PLUGIN_ID),
            &dir,
            window,
            cx,
        );

        // Open History panel so it renders into side panel buckets.
        wb.dispatch_host_action(
            HostAction::PluginMessage {
                plugin_id: pid.clone(),
                payload: Box::new(HistoryPanelMessage::OpenPanel),
            },
            window,
            cx,
        );

        // Switch History dock position to Left via Preferences -> History Panel (`SetDefaultDock`).
        wb.dispatch_host_action(
            HostAction::PluginMessage {
                plugin_id: pid.clone(),
                payload: Box::new(HistoryPanelMessage::SetDefaultDock(SidePanelDock::Left)),
            },
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.ui.plugin_panel_docks.get(HISTORY_PLUGIN_ID),
            Some(&SidePanelDock::Left)
        );
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective(HISTORY_PLUGIN_ID, SidePanelDock::Right),
            SidePanelDock::Left
        );

        let sink = host_action_sink(|_, _, _| {});
        let i18n = global_i18n().snapshot();
        macro_rules! view_for {
            ($wb:expr) => {
                WorkspaceRenderView {
                    window_id: $wb.state.window_id,
                    theme: &$wb.chrome.theme,
                    motion: &$wb.chrome.motion,
                    i18n: &i18n,
                    system_tone: $wb.chrome.system_tone,
                    system_accent: $wb.chrome.system_accent,
                    terminal_settings: &$wb.state.config.terminal,
                    active_sessions_display: $wb.state.config.ui.active_sessions_display,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: $wb.state.tabs[0].id,
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: Some(100),
                    window_focused: true,
                    viewport_size: size(px(1024.0), px(680.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: $wb.services.plugin_host.commands(),
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: $wb.services.plugin_host.services(),
                }
            };
        }

        // Before reset: History renders on the Left.
        let (left_before, right_before) = {
            let mut ext = std::mem::take(&mut wb.services.ui_extensions);
            let res = {
                let view = view_for!(wb);
                ext.render_docked_side_panels_detailed(&view, window, &sink)
            };
            wb.services.ui_extensions = ext;
            res
        };
        assert_eq!(left_before.len(), 1);
        assert_eq!(left_before[0].plugin_id.as_str(), HISTORY_PLUGIN_ID);
        assert_eq!(left_before[0].current_dock, SidePanelDock::Left);
        assert_eq!(left_before[0].default_dock, SidePanelDock::Right);
        assert!(right_before.is_empty());

        // Click Reset Defaults in Preferences -> Workspace & Window -> Panel Positions.
        wb.handle_core_workspace_action(CoreWorkspaceAction::ResetPluginPanelDocks, window, cx);
        assert!(wb.state.config.ui.plugin_panel_docks.is_empty());
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective(HISTORY_PLUGIN_ID, SidePanelDock::Right),
            SidePanelDock::Right
        );
        let desc = wb
            .services
            .ui_extensions
            .dockable_side_panels()
            .iter()
            .find(|d| d.plugin_id.as_str() == HISTORY_PLUGIN_ID)
            .expect("history dockable descriptor");
        assert_eq!(desc.default_dock, SidePanelDock::Right);

        // After reset: History consistently renders on the Right again.
        let (left_after_reset, right_after_reset) = {
            let mut ext = std::mem::take(&mut wb.services.ui_extensions);
            let res = {
                let view = view_for!(wb);
                ext.render_docked_side_panels_detailed(&view, window, &sink)
            };
            wb.services.ui_extensions = ext;
            res
        };
        assert!(left_after_reset.is_empty());
        assert_eq!(right_after_reset.len(), 1);
        assert_eq!(right_after_reset[0].plugin_id.as_str(), HISTORY_PLUGIN_ID);
        assert_eq!(right_after_reset[0].current_dock, SidePanelDock::Right);
        assert_eq!(right_after_reset[0].default_dock, SidePanelDock::Right);

        // First click on header toggle immediately switches Right -> Left (never a no-op).
        wb.dispatch_host_action(HostAction::TogglePluginPanelDock(pid), window, cx);
        assert_eq!(
            wb.layout
                .panel_dock_registry
                .effective(HISTORY_PLUGIN_ID, SidePanelDock::Right),
            SidePanelDock::Left
        );
        let (left_after_toggle, right_after_toggle) = {
            let mut ext = std::mem::take(&mut wb.services.ui_extensions);
            let res = {
                let view = view_for!(wb);
                ext.render_docked_side_panels_detailed(&view, window, &sink)
            };
            wb.services.ui_extensions = ext;
            res
        };
        assert_eq!(left_after_toggle.len(), 1);
        assert_eq!(left_after_toggle[0].plugin_id.as_str(), HISTORY_PLUGIN_ID);
        assert!(right_after_toggle.is_empty());

        wb.sessions.manager.close_all();
    })
    .expect("reset plugin panel docks consistency assertions");
}

#[gpui_kit::test]
fn workbench_unknown_keys_banner_dismisses_and_clears_on_hot_reload(
    cx: &mut gpui_kit::TestAppContext,
) {
    use super::unknown_keys_banner::UnknownKeysBannerAction;
    use crate::workspace_hub::SharedConfigWatchEvent;
    use std::fs;

    let tmp_dir =
        std::env::temp_dir().join(format!("pawsh-wb-unknown-keys-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).expect("create temp dir");

    let store = ConfigStore::at_dir(&tmp_dir);
    fs::write(
        store.config_path(),
        "config_version = 2\n[terminal]\nfont_size = 15.0\ntypo_unknown_key = true\n",
    )
    .expect("write config with unknown key");
    let loaded = store.load_config().expect("load config with unknown key");
    assert!(!store.unknown_keys().is_empty());

    let win = cx.open_window(size(px(1080.0), px(720.0)), move |window, cx| {
        let (mut wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
        wb.state.config_store = store;
        wb.state.config = loaded;
        wb.state.base_font_size = wb.state.config.terminal.font_size;
        wb.refresh_config_load_report();
        wb.layout.focus_handle.focus(window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.refresh_config_load_report();
        assert!(wb.should_show_unknown_keys_banner());

        // Dismiss hides the banner for this exact warning signature.
        wb.handle_unknown_keys_banner_action(UnknownKeysBannerAction::Dismiss, window, cx);
        assert!(!wb.should_show_unknown_keys_banner());

        // Fixing the typo on disk and receiving a hot-reload clears warnings and dismissal cleanly.
        let fixed_store = wb.state.config_store.clone();
        fs::write(
            fixed_store.config_path(),
            "config_version = 2\n[terminal]\nfont_size = 16.0\n",
        )
        .expect("write clean config");
        let clean_cfg = fixed_store
            .load_config_readonly()
            .expect("load clean config");
        let ev = SharedConfigWatchEvent::ConfigReloaded {
            revision: 1,
            config: Box::new(clean_cfg),
        };
        wb.apply_external_config_watch_event(&ev, window, cx);
        assert!(!wb.chrome.config_load_report.has_warnings());
        assert!(!wb.should_show_unknown_keys_banner());
        assert!(wb.chrome.unknown_keys_dismissed_sig.is_none());

        wb.sessions.manager.close_all();
    })
    .expect("unknown-keys banner hot-reload assertions");

    let _ = fs::remove_dir_all(&tmp_dir);
}

#[gpui_kit::test]
fn workbench_settings_bundle_import_preview_and_reset_all_settings_flow(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::CoreSettingsBundleAction;
    use pawsh_config::{export_settings_bundle, inspect_settings_bundle};
    use std::fs;

    let base = std::env::temp_dir().join(format!(
        "pawsh-wb-bundle-test-{}-{}",
        std::process::id(),
        pawsh_core::unix_epoch_ms()
    ));
    let src_dir = base.join("src");
    let dst_dir = base.join("dst");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&src_dir).expect("src dir");
    fs::create_dir_all(&dst_dir).expect("dst dir");

    // Export a valid bundle with font_size = 18.5
    let src_store = ConfigStore::at_dir(&src_dir);
    let mut src_cfg = AppConfig::default();
    src_cfg.terminal.font_size = 18.5;
    src_store.save_config(&src_cfg).expect("save src config");
    let zip_path = base.join("bundle.zip");
    export_settings_bundle(&src_store, &zip_path).expect("export bundle");

    // Prepare destination workbench with font_size = 14.0
    let dst_store = ConfigStore::at_dir(&dst_dir);
    let mut dst_cfg = AppConfig::default();
    dst_cfg.terminal.font_size = 14.0;
    dst_store.save_config(&dst_cfg).expect("save dst config");

    let preview = inspect_settings_bundle(&dst_store, &zip_path).expect("inspect bundle");
    assert!(preview.includes_config());

    let win = cx.open_window(size(px(1080.0), px(720.0)), move |window, cx| {
        let (mut wb, _, _, _, _) = PawshWorkbench::new_split_for_test(window, cx);
        wb.state.config_store = dst_store;
        wb.state.config = dst_cfg;
        wb.state.base_font_size = wb.state.config.terminal.font_size;
        wb.layout.focus_handle.focus(window, cx);
        wb
    });
    cx.run_until_parked();

    // 1. Open preview modal (calling twice must NOT duplicate the modal focus scope), then confirm
    // import -> applies 18.5 live + creates pre-import backup!
    win.update(cx, |wb, window, cx| {
        wb.open_settings_import_preview(preview.clone(), window, cx);
        wb.open_settings_import_preview(preview, window, cx);
        assert!(wb.overlays.settings_bundle_ui.import_preview.is_some());
        assert!(wb.overlays.a11y.focus_manager().is_trapped());
        wb.handle_settings_bundle_action(CoreSettingsBundleAction::ConfirmImport, window, cx);
    })
    .expect("confirm import");
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        assert!(!wb.overlays.settings_bundle_ui.busy);
        assert!(wb.overlays.settings_bundle_ui.import_preview.is_none());
        assert!(!wb.overlays.a11y.focus_manager().is_trapped());
        assert!((wb.state.config.terminal.font_size - 18.5).abs() < f32::EPSILON);
        assert!(wb.overlays.settings_bundle_ui.status_banner.is_some());

        // 2. Request Reset All Settings -> opens confirmation modal -> ConfirmResetAll restores defaults!
        wb.handle_settings_bundle_action(CoreSettingsBundleAction::RequestResetAll, window, cx);
        assert!(wb.overlays.settings_bundle_ui.reset_confirm_open);
        assert!(wb.overlays.a11y.focus_manager().is_trapped());
        wb.handle_settings_bundle_action(CoreSettingsBundleAction::ConfirmResetAll, window, cx);
    })
    .expect("confirm reset");
    cx.run_until_parked();

    win.update(cx, |wb, _, _| {
        assert!(!wb.overlays.settings_bundle_ui.busy);
        assert!(!wb.overlays.settings_bundle_ui.reset_confirm_open);
        assert!(!wb.overlays.a11y.focus_manager().is_trapped());
        assert!(
            (wb.state.config.terminal.font_size - AppConfig::default().terminal.font_size).abs()
                < f32::EPSILON
        );
        let backups_dir = wb
            .state
            .config_store
            .root_dir()
            .join(pawsh_config::SETTINGS_BACKUPS_DIRNAME);
        let backup_count = fs::read_dir(&backups_dir)
            .expect("backups dir exists")
            .flatten()
            .count();
        assert!(
            backup_count >= 2,
            "expected pre-import + pre-reset backups, found {backup_count}"
        );
        wb.sessions.manager.close_all();
    })
    .expect("verify reset and backups");

    let _ = fs::remove_dir_all(&base);
}

#[cfg(all(feature = "external-plugins", feature = "plugin-env-isolation"))]
#[gpui_kit::test]
fn external_terminal_write_blocks_env_isolation_matched_session_without_target_env_tag(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::workbench::external_ui::WorkbenchExternalTerminalBridge;
    use pawsh_plugin_runtime::{RuntimeError, TerminalBridge};

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, tabs, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        // Activate built-in env-isolation plugin (whose default rules match `*prod*` hosts).
        let (domain, ui) = pawsh_plugin_env_isolation::create_plugin();
        let env_plugin_id = wb
            .services
            .plugin_host
            .register(domain)
            .expect("register env_isolation");
        wb.services
            .plugin_host
            .activate_plugin(&env_plugin_id, &wb.state.config.plugins, &dir)
            .expect("activate env_isolation");
        wb.services.ui_extensions.register(ui);
        let _ = wb
            .services
            .ui_extensions
            .activate(&env_plugin_id, None, &dir, window, cx);

        // Configure active session with a `prod` SSH host label while `target.env_tag` is `None`!
        let sid = tabs[0].2;
        if let Some(meta) = wb.state.sessions.get_mut(&sid) {
            meta.target.transport_id = "ssh".to_string();
            meta.target.label = "deploy@prod-db-01.internal".to_string();
            meta.target.env_tag = None;
            meta.target.payload = serde_json::json!({ "host": "prod-db-01.internal" });
        }
        wb.sync_external_terminal_bridge_snapshot();
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, _, _| {
        let sid = wb
            .state
            .active_pane_and_session()
            .expect("active session")
            .1;
        let snap = wb.sessions.external_terminal_snapshot.read().clone();
        let meta = snap
            .sessions
            .get(&sid)
            .expect("snapshot contains active session");
        assert_eq!(
            meta.env_tag.as_deref(),
            Some("prod"),
            "env-isolation rule should populate effective env_tag even when target.env_tag is None"
        );
        assert!(
            meta.protected_env_guard,
            "prod env-isolation style should set protected_env_guard"
        );

        let bridge = WorkbenchExternalTerminalBridge {
            workers: Arc::clone(&wb.sessions.workers_map),
            snapshot: Arc::clone(&wb.sessions.external_terminal_snapshot),
        };
        let err = bridge.write_text(None, "rm -rf /\n").unwrap_err();
        assert!(
            matches!(err, RuntimeError::TerminalDenied { .. }),
            "TERMINAL_WRITE must be refused on env-isolation protected session without explicit env_tag"
        );
        wb.sessions.manager.close_all();
    })
    .expect("env-isolation terminal write guard assertion");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "external-plugins")]
#[gpui_kit::test]
fn hot_disabling_external_runtime_clears_drawer_modal_and_command_registry(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::plugin_browser::{
        PendingPluginPermissionModal, PluginRuntimeBadgeKind, PluginSignatureBadge,
    };
    use crate::workbench::external_ui::{ActiveExternalDrawerState, ExternalPanelUi};
    use pawsh_plugin_api::{CommandId, CommandSpec};
    use pawsh_plugin_runtime::ExternalPluginHost;

    let (rt, hub, dir) = test_runtime_and_hub();
    let ext_dir = dir
        .join("plugins")
        .join("external")
        .join("demo_hot_disable");
    std::fs::create_dir_all(&ext_dir).expect("create demo external plugin dir");
    std::fs::write(
        ext_dir.join("plugin.toml"),
        r#"
id = "com.test.hot_disable"
name = "Hot Disable Demo"
version = "1.0.0"
api_version = 2
entry = "init.lua"
capabilities = ["COMMAND_PALETTE"]
"#,
    )
    .expect("write plugin.toml");
    std::fs::write(
        ext_dir.join("init.lua"),
        r#"pawsh.register_command({ id = "ext.hot.ping", title = "Hot Ping" })"#,
    )
    .expect("write init.lua");

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        let ext_host = ExternalPluginHost::for_config_dir(&dir);
        let _ = wb.services.plugin_host.register(ext_host.as_pawsh_plugin());
        let _ = wb.services.plugin_host.activate_plugin(
            &PluginId::from("pawsh.external_runtime"),
            &wb.state.config.plugins,
            &dir,
        );
        wb.init_external_plugins_bridge();
        wb.sync_external_commands_now(cx);
        // Also seed an open drawer and pending approval modal to verify full cleanup.
        wb.overlays.external_drawer = Some(ActiveExternalDrawerState::open(ExternalPanelUi {
            plugin_id: "com.test.hot_disable".to_string(),
            id: "demo_panel".to_string(),
            title: "Demo".to_string(),
            subtitle: None,
            children: Vec::new(),
        }));
        wb.open_plugin_permission_modal(
            PendingPluginPermissionModal {
                plugin_id: "com.test.pending".to_string(),
                name: "Pending".to_string(),
                version: "1.0.0".to_string(),
                author: "Test".to_string(),
                description: String::new(),
                runtime: PluginRuntimeBadgeKind::Lua,
                api_version: 2,
                min_pawsh_version: None,
                source_label: "/tmp/pending.zip".to_string(),
                sha256: "00".to_string(),
                is_update: false,
                compatible: true,
                incompatibility_reason: None,
                signature: PluginSignatureBadge::Unsigned,
                capabilities: Vec::new(),
                allowed_domains: Vec::new(),
                allowed_paths: Vec::new(),
                staging_dir: PathBuf::new(),
            },
            cx,
        );
        let _: Option<&CommandSpec> = wb
            .services
            .plugin_host
            .commands()
            .get(&CommandId::from("ext.hot.ping"));
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        assert!(
            wb.services
                .plugin_host
                .commands()
                .get(&CommandId::from("ext.hot.ping"))
                .is_some(),
            "external command must be registered before hot-disable"
        );
        assert!(wb.overlays.external_drawer.is_some());
        assert!(wb.state.plugins_ui.browser.pending_approval.is_some());

        // Hot-disable `"pawsh.external_runtime"` via the live settings action!
        let mut queue = VecDeque::new();
        wb.set_plugin_enabled_live(
            PluginId::from("pawsh.external_runtime"),
            false,
            &mut queue,
            window,
            cx,
        );

        assert!(
            wb.overlays.external_drawer.is_none(),
            "external declarative drawer must close on hot-disable"
        );
        assert!(
            wb.state.plugins_ui.browser.pending_approval.is_none(),
            "pending permission modal must close on hot-disable"
        );
        assert!(
            wb.state.plugins_ui.browser.installed.is_empty(),
            "browser installed list must clear on hot-disable"
        );
        assert!(
            wb.services
                .plugin_host
                .commands()
                .get(&CommandId::from("ext.hot.ping"))
                .is_none(),
            "all external plugin commands must be unregistered from CommandRegistry on hot-disable"
        );
        wb.sessions.manager.close_all();
    })
    .expect("hot-disable external runtime cleanup assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "plugin-history")]
#[gpui_kit::test]
fn remote_ssh_non_osc133_commands_update_history_and_side_panel_live(
    cx: &mut gpui_kit::TestAppContext,
) {
    use pawsh_core::{
        CapturedPromptCommand, HistoryDateFilter, NewHistoryEntry, Osc133Marker,
        SessionControlEvent, TerminalProtocolEvent,
    };
    use pawsh_plugin_history::{
        ActiveSessionContext, HistoryScopeFilter, query_history_panel_records,
    };

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1024.0), px(680.0)), |window, cx| {
        let (mut wb, tabs, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        let sid = tabs[0].2;
        if let Some(meta) = wb.state.sessions.get_mut(&sid) {
            meta.target = SessionTarget::custom("ssh", "雨见", &serde_json::json!({})).unwrap();
            meta.has_osc133 = false;
            meta.cwd = None;
        }
        // Seed 150 older history records for `"雨见"` (reproducing the screenshot state).
        let base_ts = 1_700_000_000_000_i64;
        for i in 0..150i64 {
            assert!(
                wb.services
                    .history_service
                    .record_async(NewHistoryEntry::new(
                        format!("du -sh /var/{i}"),
                        "/root",
                        "雨见",
                        "bash",
                        Some(0),
                        Some(50),
                        base_ts + i * 1_000,
                    ))
            );
        }
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        let sid = wb
            .state
            .active_pane_and_session()
            .expect("active session")
            .1;
        let rev_before = wb.services.history_service.revision();

        // 1. Simulate live non-OSC-133 SSH commands emitted from `TermProxy` via worker events:
        //    `ls`, `cd /opt/`, `ll`, `pwd`, a leading-space private command, and a token-bearing command.
        let batch = vec![
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "ls".to_string(),
                        started_with_space: false,
                        cwd: Some("~".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "cd /opt/".to_string(),
                        started_with_space: false,
                        cwd: Some("~".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "ll".to_string(),
                        started_with_space: false,
                        cwd: Some("/opt".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "pwd".to_string(),
                        started_with_space: false,
                        cwd: Some("/opt".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "secret_ignored_cmd".to_string(),
                        started_with_space: true,
                        cwd: Some("/opt".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
            (
                sid,
                SessionControlEvent::PluginEvent(
                    TerminalProtocolEvent::PromptCommandSubmitted(CapturedPromptCommand {
                        command: "export GITHUB_TOKEN=ghp_1234567890abcdef1234567890abcdef1234"
                            .to_string(),
                        started_with_space: false,
                        cwd: Some("/opt".to_string()),
                    })
                    .into_plugin_event(sid),
                ),
            ),
        ];
        wb.handle_control_event_batch(batch, window, cx);

        assert!(
            wb.services.history_service.revision() > rev_before,
            "HistoryService revision must advance immediately when remote commands are submitted"
        );

        // 2. Programmatic guarded Run (`HostAction::ExecuteGuardedCommand`) on non-OSC-133 SSH
        //    also records into HistoryService immediately.
        wb.dispatch_host_action(
            HostAction::ExecuteGuardedCommand {
                session_id: sid,
                command: "uname -a".to_string(),
            },
            window,
            cx,
        );

        let all = wb.services.history_service.recent_records(usize::MAX);
        // Leading-space command must NEVER be recorded.
        assert!(!all.iter().any(|r| r.command.contains("secret_ignored_cmd")));
        // Mandatory P1.5 secret redaction must scrub the GitHub token.
        assert!(!all.iter().any(|r| r.command.contains("ghp_1234567890")));
        assert!(
            all.iter()
                .any(|r| r.command.starts_with("export GITHUB_TOKEN=") && r.host == "雨见")
        );

        // 3. Query under ThisHost (`当前主机`), Remote (`远程`), and ThisCwd (`当前目录`).
        let ctx = ActiveSessionContext {
            session_id: Some(sid),
            is_local: false,
            is_remote: true,
            host_label: Some("雨见".to_string()),
            transport_id: Some("ssh".to_string()),
            shell_name: Some("ssh".to_string()),
            cwd: Some("/opt".to_string()),
            can_fetch_remote: true,
        };
        let now_ms = i64::MAX / 2;
        let host_res = query_history_panel_records(
            &all,
            "",
            HistoryScopeFilter::ThisHost,
            HistoryDateFilter::All,
            &ctx,
            now_ms,
            150,
        );
        let top_host: Vec<&str> = host_res
            .iter()
            .take(6)
            .map(|m| m.record.command.as_str())
            .collect();
        assert_eq!(top_host[0], "uname -a");
        assert!(top_host[1].starts_with("export GITHUB_TOKEN="));
        assert_eq!(&top_host[2..6], &["pwd", "ll", "cd /opt/", "ls"]);

        let remote_res = query_history_panel_records(
            &all,
            "",
            HistoryScopeFilter::Remote,
            HistoryDateFilter::All,
            &ctx,
            now_ms,
            150,
        );
        assert_eq!(remote_res[0].record.command, "uname -a");

        let cwd_res = query_history_panel_records(
            &all,
            "",
            HistoryScopeFilter::ThisCwd,
            HistoryDateFilter::All,
            &ctx,
            now_ms,
            150,
        );
        let cwd_cmds: Vec<&str> = cwd_res.iter().map(|m| m.record.command.as_str()).collect();
        assert!(cwd_cmds.contains(&"pwd"));
        assert!(cwd_cmds.contains(&"ll"));
        assert!(!cwd_cmds.contains(&"cd /opt/"));

        // 4. Non-OSC-133 -> OSC-133 transition deduplication: if OSC 133 CommandFinished
        //    arrives right after the same command was recorded via prompt capture, skip duplicate.
        let count_before_osc = wb.services.history_service.cached_len();
        wb.record_osc133_completed_command(
            sid,
            "uname -a".to_string(),
            false,
            Some(0),
            Some(10),
            Some("/opt".to_string()),
        );
        assert_eq!(
            wb.services.history_service.cached_len(),
            count_before_osc,
            "OSC 133 completion right after prompt capture of identical command must not duplicate"
        );

        // Once OSC 133 is active on the outer shell, prompt capture is disabled.
        if let Some(meta) = wb.state.sessions.get_mut(&sid) {
            meta.has_osc133 = true;
        }
        assert!(!wb.should_capture_non_osc133_prompt_history(sid));
        let _ = Osc133Marker::CommandStart;

        wb.sessions.manager.close_all();
    })
    .expect("remote non-OSC-133 live history integration assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn settings_submenu_exit_shortcut_and_layout_switch_clear_input_focus(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{
        CoreSettingsSearchAction, CoreWorkspaceAction, SettingsHighlightTarget, SettingsSubSection,
        TAB_TERMINAL, TerminalSettingsCategory,
    };
    use gpui_kit::{KeyDownEvent, Keystroke, Modifiers};
    use pawsh_config::SettingsLayoutMode;

    let (rt, hub, dir) = test_runtime_and_hub();
    let win = cx.open_window(size(px(1024.0), px(680.0)), |window, cx| {
        let (wb, _, _) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        wb.set_settings_open(true, cx);
        wb.open_settings_tab(TAB_TERMINAL.to_string(), cx);

        // 1. Switch Flat -> SubMenu while inputs are focused -> focus is cleared across all tabs.
        wb.state.terminal_ui.font_input_focused = true;
        wb.state.workspace_ui.width_focused = true;
        wb.state.plugins_ui.search_focused = true;
        wb.state.settings_search_ui.search_focused = true;
        wb.state.keybindings_ui.search_focused = true;
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetSettingsLayoutMode(SettingsLayoutMode::SubMenu),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.ui.settings_layout_mode,
            SettingsLayoutMode::SubMenu
        );
        assert!(!wb.state.terminal_ui.font_input_focused);
        assert!(!wb.state.workspace_ui.width_focused);
        assert!(!wb.state.plugins_ui.search_focused);
        assert!(!wb.state.settings_search_ui.search_focused);
        assert!(!wb.state.keybindings_ui.search_focused);

        // 2. Drill into Terminal -> Display, focus a field, then dispatch ExitSubSection
        //    (emitted by the `< Category` back button and parent breadcrumb).
        let display_sub = SettingsSubSection::Terminal(TerminalSettingsCategory::Display);
        wb.state
            .settings_search_ui
            .enter_sub_section(display_sub.clone());
        wb.state.settings_search_ui.highlighted_target = Some(SettingsHighlightTarget {
            tab_id: TAB_TERMINAL.to_string(),
            anchor_id: "fonts".to_string(),
            title: "Fonts".to_string(),
        });
        wb.state.settings_search_ui.pending_anchor_scroll.set(true);
        wb.state.terminal_ui.font_input_focused = true;
        wb.state.settings_search_ui.search_focused = true;
        wb.handle_core_settings_search_action(CoreSettingsSearchAction::ExitSubSection, window, cx);
        assert_eq!(
            wb.state
                .settings_search_ui
                .active_sub_section_for_tab(TAB_TERMINAL),
            None
        );
        assert!(wb.state.settings_search_ui.highlighted_target.is_none());
        assert!(!wb.state.settings_search_ui.pending_anchor_scroll.get());
        assert!(!wb.state.terminal_ui.font_input_focused);
        assert!(!wb.state.settings_search_ui.search_focused);

        // 3. Re-enter Terminal -> Display, focus font_input, and press the platform Back
        //    shortcut (`Cmd+[` on macOS where `Option+Left` is word-left editing inside
        //    TextEditState, `Alt+Left` on Windows/Linux). Back navigation must clear input focus.
        wb.state.settings_search_ui.enter_sub_section(display_sub);
        wb.state.terminal_ui.font_input_focused = true;
        let back_shortcut = if cfg!(target_os = "macos") {
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers {
                        platform: true,
                        ..Modifiers::default()
                    },
                    key: "[".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }
        } else {
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers {
                        alt: true,
                        ..Modifiers::default()
                    },
                    key: "left".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }
        };
        wb.on_key_down(&back_shortcut, window, cx);
        assert_eq!(
            wb.state
                .settings_search_ui
                .active_sub_section_for_tab(TAB_TERMINAL),
            None
        );
        assert!(!wb.state.terminal_ui.font_input_focused);

        // 4. Switching SubMenu -> Flat also clears any focused input cleanly.
        wb.state.workspace_ui.height_focused = true;
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetSettingsLayoutMode(SettingsLayoutMode::Flat),
            window,
            cx,
        );
        assert_eq!(
            wb.state.config.ui.settings_layout_mode,
            SettingsLayoutMode::Flat
        );
        assert!(!wb.state.workspace_ui.height_focused);

        wb.sessions.manager.close_all();
    })
    .expect("settings sub-menu focus clearing integration assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn host_action_mcp_toggle_and_plugin_settings_focus_clearing_work_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{
        CoreSettingsSearchAction, CoreWorkspaceAction, SettingsSubSection, TAB_TERMINAL,
        TAB_WORKSPACE,
    };
    use gpui_kit::{KeyDownEvent, Keystroke, Modifiers};
    use pawsh_config::SettingsLayoutMode;
    use pawsh_core::PluginId;
    use pawsh_plugin_api::{HostAction, PluginCapabilities, SettingsTabDescriptor};
    use pawsh_ui::UiPlugin;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FocusTrackingPlugin {
        clear_calls: Arc<AtomicUsize>,
        swallow_keys: bool,
    }

    impl UiPlugin for FocusTrackingPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("test.focus_tracker")
        }
        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::SETTINGS_UI
        }
        fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
            vec![SettingsTabDescriptor {
                id: "focus_tab".to_string(),
                owner: PluginId::from("test.focus_tracker"),
                label: "Focus Tab".to_string(),
                icon_path: None,
                priority: 80,
            }]
        }
        fn clear_settings_input_focus(&mut self) {
            self.clear_calls.fetch_add(1, Ordering::SeqCst);
        }
        fn handle_key_down(
            &mut self,
            _keystroke: &Keystroke,
            view: &WorkspaceRenderView<'_>,
            _window: &mut Window,
            _cx: &mut gpui_kit::App,
        ) -> Option<Vec<HostAction>> {
            if self.swallow_keys
                && view.settings_open
                && view.active_settings_tab == Some("focus_tab")
            {
                Some(Vec::new())
            } else {
                None
            }
        }
    }

    let (rt, hub, dir) = test_runtime_and_hub();
    let clear_calls = Arc::new(AtomicUsize::new(0));
    let clear_calls_clone = Arc::clone(&clear_calls);
    let win = cx.open_window(size(px(1080.0), px(720.0)), {
        let dir = dir.clone();
        move |window, cx| {
            let (mut wb, _, _) =
                PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
            wb.services
                .ui_extensions
                .register(Box::new(FocusTrackingPlugin {
                    clear_calls: clear_calls_clone,
                    swallow_keys: true,
                }));
            let _ = wb.services.ui_extensions.activate(
                &PluginId::from("test.focus_tracker"),
                None,
                &dir,
                window,
                cx,
            );
            wb
        }
    });
    cx.run_until_parked();

    win.update(cx, |wb, window, cx| {
        // 1. HostAction::SetMcpServerEnabled toggles Core's canonical MCP state + config.
        assert!(!wb.state.workspace_ui.mcp_server_enabled);
        wb.dispatch_host_actions(vec![HostAction::SetMcpServerEnabled(true)], window, cx);
        assert!(wb.state.workspace_ui.mcp_server_enabled);
        assert!(crate::mcp_server::read_mcp_server_config(&wb.state.config).enabled);

        wb.dispatch_host_actions(vec![HostAction::SetMcpServerEnabled(false)], window, cx);
        assert!(!wb.state.workspace_ui.mcp_server_enabled);
        assert!(!crate::mcp_server::read_mcp_server_config(&wb.state.config).enabled);

        // 2. Plugin settings input focus is cleared on tab switch, layout switch, Back shortcut
        //    (which MUST NOT be swallowed by the plugin's handle_key_down!), and settings close.
        wb.set_settings_open(true, cx);
        wb.handle_core_workspace_action(
            CoreWorkspaceAction::SetSettingsLayoutMode(SettingsLayoutMode::SubMenu),
            window,
            cx,
        );
        let after_layout = clear_calls.load(Ordering::SeqCst);
        assert!(
            after_layout >= 1,
            "layout switch must clear plugin settings focus"
        );

        wb.open_settings_tab("focus_tab".to_string(), cx);
        let after_tab = clear_calls.load(Ordering::SeqCst);
        assert!(
            after_tab > after_layout,
            "left-rail tab switch must clear plugin settings focus"
        );

        wb.state
            .settings_search_ui
            .enter_sub_section(SettingsSubSection::plugin("focus_tab", "sub_a"));
        let back_shortcut = if cfg!(target_os = "macos") {
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers {
                        platform: true,
                        ..Modifiers::default()
                    },
                    key: "[".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }
        } else {
            KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers {
                        alt: true,
                        ..Modifiers::default()
                    },
                    key: "left".to_string(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }
        };
        wb.on_key_down(&back_shortcut, window, cx);
        assert_eq!(
            wb.state
                .settings_search_ui
                .active_sub_section_for_tab("focus_tab"),
            None,
            "Back shortcut must exit plugin sub-section even when plugin swallows other keys"
        );
        let after_back = clear_calls.load(Ordering::SeqCst);
        assert!(
            after_back > after_tab,
            "sub-section exit must clear plugin settings focus"
        );

        wb.handle_core_settings_search_action(CoreSettingsSearchAction::ExitSubSection, window, cx);
        assert!(clear_calls.load(Ordering::SeqCst) > after_back);

        wb.open_settings_tab(TAB_WORKSPACE.to_string(), cx);
        wb.open_settings_tab(TAB_TERMINAL.to_string(), cx);
        let before_close = clear_calls.load(Ordering::SeqCst);
        wb.set_settings_open(false, cx);
        assert!(
            clear_calls.load(Ordering::SeqCst) > before_close,
            "closing settings must clear plugin settings focus"
        );

        wb.sessions.manager.close_all();
    })
    .expect("host action MCP & plugin focus clearing assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

struct StubWorkspaceLayoutPlugin;

impl UiPlugin for StubWorkspaceLayoutPlugin {
    fn id(&self) -> PluginId {
        PluginId::new("pawsh.split_panes.stub")
    }

    fn capabilities(&self) -> PluginCapabilities {
        PluginCapabilities::WORKSPACE_LAYOUT
    }

    fn render_workspace_layout(
        &self,
        layout: &pawsh_core::LayoutNode,
        focused_pane: PaneId,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
        render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    ) -> Option<AnyElement> {
        let sid = layout.session_for_pane(focused_pane)?;
        Some(render_leaf(focused_pane, sid, true))
    }
}

#[gpui_kit::test]
fn drag_inactive_tab_into_session_area_shows_split_preview_and_docks_without_closing_session(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut closed = HashMap::new();

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, specs, flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        tabs = specs;
        closed = flags;
        wb
    });
    cx.run_until_parked();

    let (tab0, p0, _s0) = tabs[0];
    let (tab1, p1, s1) = tabs[1];

    win.update(cx, |wb, window, cx| {
        let win_id = wb.state.window_id;
        assert_eq!(wb.state.active_tab, tab0);
        wb.state.zoomed_pane = Some(p0);
        hub.update_window_pane_slots(
            win_id,
            vec![pawsh_plugin_api::PaneSlotRect {
                pane_id: p0,
                left: 0.0,
                top: 40.0,
                right: 960.0,
                bottom: 640.0,
            }],
        );

        let origin = point(px(200.0), px(18.0));
        let drop_pos = point(px(820.0), px(340.0));

        // Active tab itself resolves against the fallback non-plugin-view tab (tab1/p1),
        // NEVER self-splitting onto p0.
        let active_payload = TabDragPayload::Tab {
            source_window_id: win_id,
            tab_id: tab0,
            title: "Tab 1".to_string(),
            color: None,
            pinned: false,
        };
        let active_preview = wb
            .resolve_local_split_drop_preview(&active_payload, origin, drop_pos, None, window)
            .expect("active tab in 2-tab window must preview split onto fallback tab");
        assert_eq!(active_preview.target_pane_id, p1);
        assert_eq!(active_preview.side, pawsh_core::SpatialDirection::Right);

        // Group payload never triggers split drop.
        let group_payload = TabDragPayload::Group {
            source_window_id: win_id,
            group_id: 1,
            name: "Group".to_string(),
            color: "#3B82F6".to_string(),
            count: 2,
        };
        assert_eq!(
            wb.resolve_local_split_drop_preview(&group_payload, origin, drop_pos, None, window),
            None
        );

        // Dragging inactive tab1 into right half of active pane resolves Right split preview.
        let inactive_payload = TabDragPayload::Tab {
            source_window_id: win_id,
            tab_id: tab1,
            title: "Tab 2".to_string(),
            color: None,
            pinned: false,
        };
        let preview = wb
            .resolve_local_split_drop_preview(&inactive_payload, origin, drop_pos, None, window)
            .expect("inactive tab over right half must produce split preview");
        assert_eq!(preview.target_pane_id, p0);
        assert_eq!(preview.side, pawsh_core::SpatialDirection::Right);

        // Commit via mouse-up handler (prioritized ahead of tear-off past 72px!).
        wb.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload: inactive_payload,
            origin_pos: origin,
            last_pos: drop_pos,
            last_target: None,
            last_slot: None,
            stashed_active_tab: None,
        });
        wb.layout.split_drop_preview = Some(preview);
        wb.complete_tab_drag_on_mouse_up(drop_pos, window, cx);

        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.tabs.len(), 1);
        assert_eq!(wb.state.tabs[0].id, tab0);
        assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p0, p1]);
        assert_eq!(wb.state.tabs[0].focused_pane, p1);
        assert_eq!(wb.state.zoomed_pane, None);
        assert!(
            wb.state.closed_tabs.is_empty(),
            "docking a tab into a split must not push it into closed-tab history"
        );
        assert!(wb.sessions.pane_views.contains_key(&p1));
        assert!(
            !closed[&s1].load(Ordering::SeqCst),
            "docking tab into split must preserve the live session worker"
        );
        wb.sessions.manager.close_all();
    })
    .expect("drag inactive tab into session area assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn drag_split_pane_redocks_inside_tab_and_breaks_out_to_standalone_tab(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut closed = HashMap::new();

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, specs, flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        tabs = specs;
        closed = flags;
        wb
    });
    cx.run_until_parked();

    let (tab0, p0, _s0) = tabs[0];
    let (tab1, p1, s1) = tabs[1];

    win.update(cx, |wb, window, cx| {
        let win_id = wb.state.window_id;
        assert!(wb.dock_tab_into_pane_split(
            tab1,
            p0,
            pawsh_core::SpatialDirection::Right,
            window,
            cx,
        ));
        assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p0, p1]);

        hub.update_window_pane_slots(
            win_id,
            vec![
                pawsh_plugin_api::PaneSlotRect {
                    pane_id: p0,
                    left: 0.0,
                    top: 40.0,
                    right: 477.0,
                    bottom: 640.0,
                },
                pawsh_plugin_api::PaneSlotRect {
                    pane_id: p1,
                    left: 483.0,
                    top: 40.0,
                    right: 960.0,
                    bottom: 640.0,
                },
            ],
        );

        let pane_payload = TabDragPayload::Pane {
            source_window_id: win_id,
            tab_id: tab0,
            pane_id: p1,
            title: "Tab 2".to_string(),
            color: None,
        };
        let hdr_origin = point(px(600.0), px(52.0));

        // Dragging p1 over itself must NOT trigger self-split.
        assert_eq!(
            wb.resolve_local_split_drop_preview(
                &pane_payload,
                hdr_origin,
                point(px(700.0), px(300.0)),
                None,
                window,
            ),
            None
        );

        // Dragging p1 onto bottom zone of p0 resolves Down split on p0.
        let down_pos = point(px(240.0), px(580.0));
        let preview = wb
            .resolve_local_split_drop_preview(&pane_payload, hdr_origin, down_pos, None, window)
            .expect("dragging p1 over bottom of p0 must preview Down split");
        assert_eq!(preview.target_pane_id, p0);
        assert_eq!(preview.side, pawsh_core::SpatialDirection::Down);

        // Re-dock via HostAction::MovePaneIntoSplit.
        wb.dispatch_host_action(
            HostAction::MovePaneIntoSplit {
                source_pane_id: p1,
                target_pane_id: p0,
                side: pawsh_core::SpatialDirection::Down,
            },
            window,
            cx,
        );
        let bounds = wb.state.tabs[0].layout.compute_bounds();
        assert_eq!(bounds.len(), 2);
        assert_eq!(bounds[0].pane_id, p0);
        assert_eq!(bounds[1].pane_id, p1);
        assert!(
            bounds[0].rect.y < bounds[1].rect.y,
            "p1 should now be stacked below p0"
        );
        assert_eq!(wb.state.tabs[0].focused_pane, p1);

        // Break p1 back out into a standalone tab placed BEFORE tab0.
        wb.dispatch_host_action(
            HostAction::BreakPaneToTab {
                pane_id: p1,
                target_tab_id: Some(tab0),
                place_after: false,
            },
            window,
            cx,
        );
        assert_eq!(wb.state.tabs.len(), 2);
        assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p1]);
        assert_eq!(wb.state.tabs[1].id, tab0);
        assert_eq!(wb.state.tabs[1].layout.pane_ids(), vec![p0]);
        assert_eq!(wb.state.active_tab, wb.state.tabs[0].id);
        assert!(
            !closed[&s1].load(Ordering::SeqCst),
            "re-docking and breaking pane out must preserve live session worker"
        );
        wb.sessions.manager.close_all();
    })
    .expect("drag split pane redock and break-out assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn split_drop_respects_workspace_layout_gate_overlay_suppression_and_cancel(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, specs, _flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        tabs = specs;
        wb
    });
    cx.run_until_parked();

    let (_tab0, p0, _s0) = tabs[0];
    let (tab1, _p1, _s1) = tabs[1];

    win.update(cx, |wb, window, cx| {
        let win_id = wb.state.window_id;
        hub.update_window_pane_slots(
            win_id,
            vec![pawsh_plugin_api::PaneSlotRect {
                pane_id: p0,
                left: 0.0,
                top: 40.0,
                right: 960.0,
                bottom: 640.0,
            }],
        );
        let payload = TabDragPayload::Tab {
            source_window_id: win_id,
            tab_id: tab1,
            title: "Tab 2".to_string(),
            color: None,
            pinned: false,
        };
        let origin = point(px(200.0), px(18.0));
        let drop_pos = point(px(120.0), px(340.0));

        // Without split-panes workspace layout plugin active, preview & dock both decline cleanly.
        assert!(!wb.services.ui_extensions.has_workspace_layout());
        assert_eq!(
            wb.resolve_local_split_drop_preview(&payload, origin, drop_pos, None, window),
            None
        );
        assert!(!wb.dock_tab_into_pane_split(
            tab1,
            p0,
            pawsh_core::SpatialDirection::Left,
            window,
            cx,
        ));
        assert_eq!(wb.state.tabs.len(), 2);

        // Enable layout plugin -> preview activates, unless an interactive overlay is open.
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        assert!(
            !wb.services.ui_extensions.has_workspace_layout(),
            "registered-but-inactive layout plugin must stay gated off"
        );
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        assert!(wb.services.ui_extensions.has_workspace_layout());
        wb.overlays.last_has_interactive_overlay = true;
        assert_eq!(
            wb.resolve_local_split_drop_preview(&payload, origin, drop_pos, None, window),
            None
        );

        wb.overlays.last_has_interactive_overlay = false;
        let preview = wb
            .resolve_local_split_drop_preview(&payload, origin, drop_pos, None, window)
            .expect("split preview active when overlay closed");
        wb.layout.split_drop_preview = Some(preview);
        wb.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload,
            origin_pos: origin,
            last_pos: drop_pos,
            last_target: None,
            last_slot: None,
            stashed_active_tab: None,
        });

        // Canceling drag (Esc / blur) clears preview without mutating tabs.
        wb.cancel_active_tab_drag(cx);
        assert_eq!(wb.layout.split_drop_preview, None);
        assert!(wb.layout.active_tab_drag.is_none());
        assert_eq!(wb.state.tabs.len(), 2);
        wb.sessions.manager.close_all();
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn docking_multi_pane_tab_and_cross_window_split_drop_preserve_all_sessions(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut a_tabs = Vec::new();
    let mut a_closed = HashMap::new();
    let mut b_tabs = Vec::new();
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, tabs, closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 3, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        a_tabs = tabs;
        a_closed = closed;
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, tabs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        win_b_id = Some(wb.state.window_id);
        b_tabs = tabs;
        wb
    });
    cx.run_until_parked();

    let (tab0, p0, _s0) = a_tabs[0];
    let (tab1, p1, s1) = a_tabs[1];
    let (tab2, p2, s2) = a_tabs[2];
    let (b_tab0, b_p0, _b_s0) = b_tabs[0];
    let target_win_id = win_b_id.expect("win_b id");

    // 1. In win_a, build a 2-pane tab1 ([p1 | p2]), then transfer tab1 straight into win_b's
    //    active pane on the Left side via cross-window split-drop!
    win_a
        .update(cx, |wb, window, cx| {
            assert!(wb.dock_tab_into_pane_split(
                tab2,
                p1,
                pawsh_core::SpatialDirection::Right,
                window,
                cx,
            ));
            assert_eq!(wb.state.tabs.len(), 2);
            let t1 = wb
                .state
                .tabs
                .iter()
                .find(|t| t.id == tab1)
                .expect("tab1 exists");
            assert_eq!(t1.layout.pane_ids(), vec![p1, p2]);

            let payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: tab1,
                title: "Split Tab".to_string(),
                color: None,
                pinned: false,
            };
            wb.transfer_payload_to_window(
                &payload,
                target_win_id,
                None,
                None,
                true,
                Some((b_p0, pawsh_core::SpatialDirection::Left)),
                window,
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();

    win_a
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 1);
            assert_eq!(wb.state.tabs[0].id, tab0);
            assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p0]);
        })
        .unwrap();

    win_b
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 1);
            assert_eq!(wb.state.tabs[0].id, b_tab0);
            // Multi-pane tab1 ([p1, p2]) spliced onto the Left of b_p0 -> [p1, p2, b_p0].
            assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p1, p2, b_p0]);
            assert_eq!(wb.state.tabs[0].focused_pane, p2);
            assert!(wb.sessions.pane_views.contains_key(&p1));
            assert!(wb.sessions.pane_views.contains_key(&p2));
            assert!(wb.state.sessions.contains_key(&s1));
            assert!(wb.state.sessions.contains_key(&s2));
        })
        .unwrap();
    assert!(!a_closed[&s1].load(Ordering::SeqCst));
    assert!(!a_closed[&s2].load(Ordering::SeqCst));

    let _ = win_a.update(cx, |wb, _, _| wb.sessions.manager.close_all());
    let _ = win_b.update(cx, |wb, _, _| wb.sessions.manager.close_all());
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn cross_window_split_target_rejects_plugin_view_source_and_fallback_preserves_session(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut a_tabs = Vec::new();
    let mut a_closed = HashMap::new();
    let mut b_tabs = Vec::new();
    let mut win_b_id = None;

    let win_a = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, tabs, closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        a_tabs = tabs;
        a_closed = closed;
        wb
    });
    let win_b = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, tabs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        win_b_id = Some(wb.state.window_id);
        b_tabs = tabs;
        wb
    });
    cx.run_until_parked();

    let (tab1, p1, s1) = a_tabs[1];
    let (_b_tab0, b_p0, _b_s0) = b_tabs[0];
    let target_win_id = win_b_id.expect("win_b id");
    let target_handle: AnyWindowHandle = win_b.into();

    hub.update_window_pane_slots(
        target_win_id,
        vec![pawsh_plugin_api::PaneSlotRect {
            pane_id: b_p0,
            left: 0.0,
            top: 40.0,
            right: 960.0,
            bottom: 640.0,
        }],
    );

    win_a
        .update(cx, |wb, window, cx| {
            // Push a plugin-view tab into win_a and verify cross-window split preview rejects it.
            let plugin_tab = WorkspaceTab::plugin_view(
                "SFTP",
                PluginId::new("pawsh.sftp"),
                "browser".to_string(),
                None,
                None,
            );
            let plugin_tab_id = plugin_tab.id;
            wb.state.tabs.push(plugin_tab);
            let hit = window_drag::CrossWindowHit {
                target_window_id: target_win_id,
                target_handle,
                target_local_pos: point(px(800.0), px(340.0)),
                target_viewport_size: size(px(960.0), px(640.0)),
            };
            let plugin_payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: plugin_tab_id,
                title: "SFTP".to_string(),
                color: None,
                pinned: false,
            };
            assert_eq!(
                wb.resolve_cross_window_split_target(&plugin_payload, &hit, false, cx),
                None,
                "dragging a plugin-view tab across windows must never show a split drop preview"
            );

            // Real terminal tab DOES resolve the cross-window split preview.
            let term_payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: tab1,
                title: "Tab 2".to_string(),
                color: None,
                pinned: false,
            };
            let split_hit = wb
                .resolve_cross_window_split_target(&term_payload, &hit, false, cx)
                .expect("terminal tab over target pane resolves split preview");
            assert_eq!(split_hit.target_pane_id, b_p0);
            assert_eq!(split_hit.side, pawsh_core::SpatialDirection::Right);

            // Transferring with a stale/missing target PaneId must fall back to standalone-tab
            // adoption without dropping the live session.
            wb.transfer_payload_to_window(
                &term_payload,
                target_win_id,
                Some(target_handle),
                None,
                true,
                Some((PaneId::new(), pawsh_core::SpatialDirection::Left)),
                window,
                cx,
            );
        })
        .expect("cross-window plugin-view guard and stale-split fallback assertions");
    cx.run_until_parked();

    win_b
        .update(cx, |wb, _, _| {
            assert_eq!(wb.state.tabs.len(), 2);
            assert!(wb.state.tabs.iter().any(|t| t.id == tab1));
            assert!(wb.sessions.pane_views.contains_key(&p1));
            assert!(wb.state.sessions.contains_key(&s1));
        })
        .expect("win_b adopted fallback standalone tab");
    assert!(!a_closed[&s1].load(Ordering::SeqCst));

    let _ = win_a.update(cx, |wb, _, _| wb.sessions.manager.close_all());
    let _ = win_b.update(cx, |wb, _, _| wb.sessions.manager.close_all());
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn drag_active_tab_reveals_fallback_tab_docks_into_split_and_restores_on_cancel(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut closed = HashMap::new();

    // 1. Sole-tab window: dragging the only tab must never self-split.
    let solo_win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, specs, _flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 1, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        tabs = specs;
        wb
    });
    cx.run_until_parked();
    let (solo_tab, solo_pane, _solo_sid) = tabs[0];
    solo_win
        .update(cx, |wb, window, _| {
            hub.update_window_pane_slots(
                wb.state.window_id,
                vec![pawsh_plugin_api::PaneSlotRect {
                    pane_id: solo_pane,
                    left: 0.0,
                    top: 40.0,
                    right: 960.0,
                    bottom: 640.0,
                }],
            );
            let solo_payload = TabDragPayload::Tab {
                source_window_id: wb.state.window_id,
                tab_id: solo_tab,
                title: "Solo".to_string(),
                color: None,
                pinned: false,
            };
            assert_eq!(
                wb.resolve_local_split_drop_preview(
                    &solo_payload,
                    point(px(160.0), px(18.0)),
                    point(px(800.0), px(340.0)),
                    None,
                    window,
                ),
                None
            );
            wb.sessions.manager.close_all();
        })
        .unwrap();

    // 2. Multi-tab window with a plugin-view tab: active drag picks MRU non-plugin tab,
    //    live-reveals it, restores on titlebar return & cancel, and docks cleanly on mouse up.
    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, specs, flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 3, window, cx);
        wb.services
            .ui_extensions
            .register(Box::new(StubWorkspaceLayoutPlugin));
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new("pawsh.split_panes.stub"),
            None,
            &dir,
            window,
            cx,
        );
        tabs = specs;
        closed = flags;
        wb
    });
    cx.run_until_parked();

    let (tab0, p0, _s0) = tabs[0];
    let (_tab1, _p1, _s1) = tabs[1];
    let (tab2, p2, s2) = tabs[2];

    win.update(cx, |wb, window, cx| {
        let win_id = wb.state.window_id;
        // Add a plugin-view tab and verify MRU selection skips plugin views.
        let plugin_tab = WorkspaceTab::plugin_view(
            "SFTP",
            PluginId::new("pawsh.sftp"),
            "browser".to_string(),
            None,
            None,
        );
        wb.state.tabs.push(plugin_tab);

        // Select tab0 then tab2 so `last_active_tab == Some(tab0)` and `active_tab == tab2`.
        wb.state.set_active_tab(tab0);
        wb.state.set_active_tab(tab2);
        wb.state.zoomed_pane = Some(p2);
        assert_eq!(wb.state.active_tab, tab2);
        assert_eq!(wb.state.last_active_tab, Some(tab0));

        hub.update_window_pane_slots(
            win_id,
            vec![pawsh_plugin_api::PaneSlotRect {
                pane_id: p2,
                left: 0.0,
                top: 40.0,
                right: 960.0,
                bottom: 640.0,
            }],
        );

        let origin = point(px(300.0), px(18.0));
        let in_guard_pos = point(px(300.0), px(46.0));
        let right_drop_pos = point(px(820.0), px(340.0));
        let active_payload = TabDragPayload::Tab {
            source_window_id: win_id,
            tab_id: tab2,
            title: "Tab 3".to_string(),
            color: None,
            pinned: false,
        };

        // Titlebar forgiveness band keeps active tab untouched.
        assert_eq!(
            wb.resolve_local_split_drop_preview(
                &active_payload,
                origin,
                in_guard_pos,
                None,
                window
            ),
            None
        );

        // Pulling into the workspace pane area resolves to MRU fallback tab0/p0 (Frame-0 projection).
        let preview = wb
            .resolve_local_split_drop_preview(&active_payload, origin, right_drop_pos, None, window)
            .expect("dragging active tab2 into pane area previews split on MRU tab0");
        assert_eq!(preview.target_pane_id, p0);
        assert_eq!(preview.side, pawsh_core::SpatialDirection::Right);

        // Simulate live reveal by setting up the drag session directly (mirroring on_root_tab_drag_move).
        wb.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload: active_payload.clone(),
            origin_pos: origin,
            last_pos: right_drop_pos,
            last_target: None,
            last_slot: None,
            stashed_active_tab: Some((tab2, Some(p2))),
        });
        wb.layout.split_drop_preview = Some(preview);
        wb.state.active_tab = tab0;
        wb.state.zoomed_pane = None;
        hub.set_tab_drag_visual_mode(pawsh_plugin_api::TabDragVisualMode::InWindow);

        // Verify cancel restores original active tab2 + zoomed_pane without mutating tabs.
        wb.cancel_active_tab_drag(cx);
        assert_eq!(wb.state.active_tab, tab2);
        assert_eq!(wb.state.zoomed_pane, Some(p2));
        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.tabs.len(), 4);

        // Simulate dragging down and returning back to titlebar -> restores tab2 + zoomed_pane.
        wb.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload: active_payload.clone(),
            origin_pos: origin,
            last_pos: right_drop_pos,
            last_target: None,
            last_slot: None,
            stashed_active_tab: Some((tab2, Some(p2))),
        });
        wb.state.active_tab = tab0;
        wb.state.zoomed_pane = None;
        // Releasing in titlebar (no-op) restores tab2 + zoomed_pane cleanly.
        wb.complete_tab_drag_on_mouse_up(in_guard_pos, window, cx);
        assert_eq!(wb.state.active_tab, tab2);
        assert_eq!(wb.state.zoomed_pane, Some(p2));
        assert_eq!(wb.state.tabs.len(), 4);

        // Dragging down again and releasing in the right half docks tab2 into tab0 without
        // closing the live session or pushing into closed-tab history.
        wb.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload: active_payload,
            origin_pos: origin,
            last_pos: right_drop_pos,
            last_target: None,
            last_slot: None,
            stashed_active_tab: Some((tab2, Some(p2))),
        });
        wb.layout.split_drop_preview = Some(preview);
        wb.state.active_tab = tab0;
        wb.state.zoomed_pane = None;
        wb.complete_tab_drag_on_mouse_up(right_drop_pos, window, cx);

        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.active_tab, tab0);
        assert_eq!(wb.state.tabs.len(), 3);
        let merged = wb
            .state
            .tabs
            .iter()
            .find(|t| t.id == tab0)
            .expect("target tab0 still present");
        assert_eq!(merged.layout.pane_ids(), vec![p0, p2]);
        assert_eq!(merged.focused_pane, p2);
        assert_eq!(wb.state.zoomed_pane, None);
        assert_eq!(wb.state.closed_tabs.len(), 0);
        assert!(!closed[&s2].load(Ordering::SeqCst));
        wb.sessions.manager.close_all();
    })
    .expect("drag active tab reveal/cancel/dock assertions");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "plugin-split-panes", feature = "plugin-tabs"))]
#[gpui_kit::test]
fn gpui_end_to_end_mouse_drag_active_and_inactive_tabs_trigger_split_drop(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut closed = HashMap::new();

    let win = cx.open_window(size(px(1080.0), px(720.0)), |window, cx| {
        let (mut wb, specs, flags) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        let (split_domain, split_ui) = pawsh_plugin_split_panes::create_plugin();
        let (tabs_domain, tabs_ui) = pawsh_plugin_tabs::create_plugin();
        let _ = wb.services.plugin_host.register(split_domain);
        let _ = wb.services.plugin_host.register(tabs_domain);
        wb.services
            .plugin_host
            .activate_configured(&pawsh_plugin_api::PluginsConfig::default(), &dir);
        wb.services.ui_extensions.register(split_ui);
        wb.services.ui_extensions.register(tabs_ui);
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new(pawsh_plugin_split_panes::PLUGIN_ID),
            None,
            &dir,
            window,
            cx,
        );
        let _ = wb.services.ui_extensions.activate(
            &PluginId::new(pawsh_plugin_tabs::PLUGIN_ID),
            None,
            &dir,
            window,
            cx,
        );
        tabs = specs;
        closed = flags;
        wb
    });

    let mut vcx = gpui_kit::VisualTestContext::from_window(win.into(), cx);
    vcx.run_until_parked();

    let (tab0, p0, s0) = tabs[0];
    let (tab1, p1, s1) = tabs[1];

    // Grab the ACTIVE tab (tab0) from its real rendered TabSlotRect and drag into the right half.
    let (active_start, right_drop) = win
        .update(&mut vcx, |wb, _, _| {
            assert_eq!(wb.state.active_tab, tab0);
            let slots = hub.window_tab_slots(wb.state.window_id);
            let panes = hub.window_pane_slots(wb.state.window_id);
            let tab0_slot = slots
                .iter()
                .find(|s| s.tab_id == tab0)
                .expect("tab0 slot measured by real GPUI canvas");
            let pane0_slot = panes
                .iter()
                .find(|p| p.pane_id == p0)
                .expect("p0 slot measured by real GPUI canvas");
            let start = point(
                px(f32::midpoint(tab0_slot.left, tab0_slot.right)),
                px(f32::midpoint(tab0_slot.top, tab0_slot.bottom)),
            );
            let drop = point(
                px(pane0_slot.left + (pane0_slot.right - pane0_slot.left) * 0.85),
                px(f32::midpoint(pane0_slot.top, pane0_slot.bottom)),
            );
            (start, drop)
        })
        .unwrap();

    vcx.simulate_mouse_down(
        active_start,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(active_start.x + px(12.0), active_start.y + px(12.0)),
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        right_drop,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();

    win.update(&mut vcx, |wb, _, _| {
        let preview = wb
            .layout
            .split_drop_preview
            .expect("active tab mouse drag must activate split drop preview");
        assert_eq!(preview.target_pane_id, p1);
        assert_eq!(preview.side, pawsh_core::SpatialDirection::Right);
        assert_eq!(wb.state.active_tab, tab1);
        assert_eq!(
            hub.active_tab_drag_visual_mode(),
            pawsh_plugin_api::TabDragVisualMode::InWindow
        );
    })
    .unwrap();

    // Drag back to titlebar and verify original active tab0 is restored cleanly.
    vcx.simulate_mouse_move(
        active_start,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();
    win.update(&mut vcx, |wb, _, _| {
        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.active_tab, tab0);
    })
    .unwrap();

    // Drag back into the right half and release to merge active tab0 into tab1.
    vcx.simulate_mouse_move(
        right_drop,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();
    vcx.simulate_mouse_up(
        right_drop,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();

    win.update(&mut vcx, |wb, window, cx| {
        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.tabs.len(), 1);
        assert_eq!(wb.state.tabs[0].id, tab1);
        assert_eq!(wb.state.tabs[0].layout.pane_ids(), vec![p1, p0]);
        assert!(!closed[&s0].load(Ordering::SeqCst));
        assert!(!closed[&s1].load(Ordering::SeqCst));

        // Open a 3rd tab (becomes active) and switch back to tab1 so tab2 is INACTIVE.
        let target = wb.state.default_local_target();
        wb.open_new_tab(&target, window, cx);
        let tab2 = wb.state.active_tab;
        wb.select_tab_by_id(tab1, window, cx);
        assert_ne!(tab2, tab1);
    })
    .unwrap();
    vcx.run_until_parked();

    // Drag the INACTIVE tab (tab2) into the bottom half of the rendered pane viewport.
    let (inactive_start, bottom_drop) = win
        .update(&mut vcx, |wb, _, _| {
            let slots = hub.window_tab_slots(wb.state.window_id);
            let panes = hub.window_pane_slots(wb.state.window_id);
            let tab2_slot = slots
                .iter()
                .find(|s| s.tab_id != tab1)
                .expect("inactive tab slot measured");
            let pane_slot = panes
                .iter()
                .find(|p| p.pane_id == p0)
                .expect("p0 slot measured");
            let start = point(
                px(f32::midpoint(tab2_slot.left, tab2_slot.right)),
                px(f32::midpoint(tab2_slot.top, tab2_slot.bottom)),
            );
            let drop = point(
                px(f32::midpoint(pane_slot.left, pane_slot.right)),
                px(pane_slot.top + (pane_slot.bottom - pane_slot.top) * 0.88),
            );
            (start, drop)
        })
        .unwrap();

    vcx.simulate_mouse_down(
        inactive_start,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        point(inactive_start.x + px(12.0), inactive_start.y + px(12.0)),
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        bottom_drop,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();

    win.update(&mut vcx, |wb, _, _| {
        let preview = wb
            .layout
            .split_drop_preview
            .expect("inactive tab mouse drag must activate split drop preview");
        assert_eq!(preview.target_pane_id, p0);
        assert_eq!(preview.side, pawsh_core::SpatialDirection::Down);
    })
    .unwrap();

    vcx.simulate_mouse_up(
        bottom_drop,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::none(),
    );
    vcx.run_until_parked();

    win.update(&mut vcx, |wb, _, _| {
        assert_eq!(wb.layout.split_drop_preview, None);
        assert_eq!(wb.state.tabs.len(), 1);
        assert_eq!(wb.state.tabs[0].layout.pane_count(), 3);
        wb.sessions.manager.close_all();
    })
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui_kit::test]
fn titlebar_tab_drag_does_not_trigger_window_move(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };

    let oobe_opts = cx.update(|cx| crate::oobe::oobe_window_options(cx));
    assert!(
        oobe_opts.app_owns_titlebar_drag,
        "OOBE window must own titlebar drag so AppKit does not intercept top-bar interactions"
    );

    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut win_id = WindowId::new();

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (wb, specs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        win_id = wb.state.window_id;
        tabs = specs;
        wb
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw workbench window");

    let (tab0, _, _) = tabs[0];
    let (tab1, _, _) = tabs[1];
    let slots = hub.window_tab_slots(win_id);
    assert_eq!(slots.len(), 2, "expected 2 measured Core tab slots");
    let slot0 = slots
        .iter()
        .find(|s| s.tab_id == tab0)
        .copied()
        .expect("tab0 slot");
    let slot1 = slots
        .iter()
        .find(|s| s.tab_id == tab1)
        .copied()
        .expect("tab1 slot");

    let start = point(
        px(f32::midpoint(slot0.left, slot0.right)),
        px(f32::midpoint(slot0.top, slot0.bottom)),
    );
    let drag_begin = point(start.x + px(8.0), start.y);
    let drop_right_of_tab1 = point(
        px(slot1.left + (slot1.right - slot1.left) * 0.75),
        px(f32::midpoint(slot1.top, slot1.bottom)),
    );

    let dispatch = |cx: &mut gpui_kit::TestAppContext, ev: PlatformInput| {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(ev, cx);
        })
        .expect("dispatch mouse event");
    };

    // On macOS/Linux, TestWindow::start_window_move panics with "not implemented", so completing
    // this drag proves tab pills never leak mouse-down to pawsh-titlebar's window move handler.
    dispatch(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: start,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    dispatch(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: drag_begin,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "dragging Core tab pill past threshold must activate GPUI drag"
    );

    dispatch(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: drop_right_of_tab1,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("redraw after drag move");
    win.update(cx, |wb, _, _| {
        assert!(matches!(
            wb.layout.active_tab_drag.as_ref().map(|d| &d.payload),
            Some(TabDragPayload::Tab { tab_id, .. }) if *tab_id == tab0
        ));
    })
    .expect("active tab drag payload");

    dispatch(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: drop_right_of_tab1,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    cx.run_until_parked();

    win.update(cx, |wb, _, _| {
        let order: Vec<TabId> = wb.state.tabs.iter().map(|t| t.id).collect();
        assert_eq!(
            order,
            vec![tab1, tab0],
            "dropping tab0 past tab1 midpoint must reorder"
        );
        wb.sessions.manager.close_all();
    })
    .expect("verify reordered Core tabs");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(feature = "plugin-tabs")]
#[gpui_kit::test]
fn titlebar_plugin_tabs_drag_does_not_trigger_window_move(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };

    let (rt, hub, dir) = test_runtime_and_hub();
    let mut tabs = Vec::new();
    let mut win_id = WindowId::new();

    let win = cx.open_window(size(px(960.0), px(640.0)), |window, cx| {
        let (mut wb, specs, _closed) =
            PawshWorkbench::new_multiwindow_for_test(&hub, &rt, dir.clone(), 2, window, cx);
        let (tabs_domain, tabs_ui) = pawsh_plugin_tabs::create_plugin();
        wb.services
            .plugin_host
            .register(tabs_domain)
            .expect("register pawsh.tabs domain");
        wb.services.ui_extensions.register(tabs_ui);
        let tabs_id = PluginId::new("pawsh.tabs");
        wb.services
            .plugin_host
            .activate_plugin(&tabs_id, &wb.state.config.plugins, &dir)
            .expect("activate pawsh.tabs domain");
        let _ = wb
            .services
            .ui_extensions
            .activate(&tabs_id, None, &dir, window, cx);
        win_id = wb.state.window_id;
        tabs = specs;
        wb
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw workbench with pawsh.tabs");

    let (tab0, _, _) = tabs[0];
    let (tab1, _, _) = tabs[1];
    let slots = hub.window_tab_slots(win_id);
    assert_eq!(slots.len(), 2, "expected 2 measured pawsh.tabs slots");
    let slot0 = slots
        .iter()
        .find(|s| s.tab_id == tab0)
        .copied()
        .expect("tab0 slot");
    let slot1 = slots
        .iter()
        .find(|s| s.tab_id == tab1)
        .copied()
        .expect("tab1 slot");

    let start = point(
        px(f32::midpoint(slot0.left, slot0.right)),
        px(f32::midpoint(slot0.top, slot0.bottom)),
    );
    let drag_begin = point(start.x + px(8.0), start.y);
    let drop_right_of_tab1 = point(
        px(slot1.left + (slot1.right - slot1.left) * 0.75),
        px(f32::midpoint(slot1.top, slot1.bottom)),
    );

    let dispatch = |cx: &mut gpui_kit::TestAppContext, ev: PlatformInput| {
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_event(ev, cx);
        })
        .expect("dispatch mouse event");
    };

    dispatch(
        cx,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: start,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    dispatch(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: drag_begin,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "dragging pawsh.tabs pill past threshold must activate GPUI drag"
    );

    dispatch(
        cx,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: drop_right_of_tab1,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("redraw after plugin tab drag move");

    dispatch(
        cx,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: drop_right_of_tab1,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    cx.run_until_parked();

    win.update(cx, |wb, _, _| {
        let order: Vec<TabId> = wb.state.tabs.iter().map(|t| t.id).collect();
        assert_eq!(
            order,
            vec![tab1, tab0],
            "dropping pawsh.tabs pill past tab1 midpoint must reorder"
        );
        wb.sessions.manager.close_all();
    })
    .expect("verify reordered pawsh.tabs tabs");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(target_os = "windows"))]
#[gpui_kit::test]
#[should_panic(expected = "not implemented")]
fn titlebar_empty_drag_spacer_still_starts_window_move(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, PlatformInput};

    let policy = MotionPolicy::instant();
    let win = cx.open_window(size(px(960.0), px(120.0)), move |_, _| {
        AppChromeHarnessView {
            policy,
            theme: ResolvedTheme::core_default(),
            ui_ext: UiExtensionRegistry::new(),
            settings_motion: PresenceController::for_overlay(false, &policy),
            settings_pages: PageTransitionController::new("general".to_string()),
            popover_slot: PresenceSlot::new(&policy),
            notice_slot: PresenceSlot::new(&policy),
            active_tab: "general".to_string(),
        }
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
        .expect("draw titlebar harness");

    // In a 960px window with one tab pill, x=550, y=19 lies squarely inside `titlebar-drag-spacer`.
    cx.update_window(win.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(550.0), px(19.0)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("dispatch mouse down on empty titlebar spacer");
}
