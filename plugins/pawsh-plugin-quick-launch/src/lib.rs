//! Cross-platform OS taskbar & dock right-click quick-launch history plugin (`pawsh.quick_launch`).
//!
//! Tracks recently opened and pinned local directories, SSH hosts, containers, and other terminal
//! sessions, persisting sanitized targets to `<config_root>/quick_launch_history.json` and
//! publishing them to:
//! - **Windows**: Win32 `ICustomDestinationList` Taskbar Jump List
//! - **macOS**: AppKit Dock right-click menu (`App::set_dock_menu`) & Recent Documents
//! - **Linux**: Freedesktop XDG `.desktop` quicklist actions

pub mod i18n;
pub mod platform;
pub mod state;
pub mod store;

mod settings_tab;

pub use platform::{
    OsMenuLabels, OsMenuSyncOutcome, OsMenuSyncRequest,
    linux::{
        MANAGED_ACTION_PREFIX, MANAGED_LAUNCH_CONFIG_ACTION_PREFIX, MANAGED_NEW_TAB_ACTION,
        MANAGED_NEW_WINDOW_ACTION, clear_desktop_file_at, default_desktop_entry_template,
        escape_desktop_exec_arg, render_desktop_entry_with_quick_launch, sanitize_desktop_value,
        strip_quick_launch_actions, sync_desktop_file_at,
    },
    macos::{
        CMD_CLEAR_HISTORY, CMD_CORE_NEW_TAB, CMD_CORE_NEW_WINDOW, CMD_OPEN_PREFIX,
        build_dock_menu_items,
    },
    windows::{
        CLI_FLAG_OPEN_HISTORY, DEFAULT_WINDOWS_AUMID, WindowsJumpListCategory, WindowsJumpListIcon,
        WindowsJumpListLink, WindowsJumpListPlan, build_windows_jump_list_plan,
        escape_windows_cmdline_arg, format_windows_launch_config_args,
        format_windows_launch_config_args_with_repo, format_windows_open_history_args,
        parse_open_history_id_from_args,
    },
};
pub use state::{
    DEFAULT_MENU_ITEMS, HISTORY_SCHEMA_VERSION, LaunchConfigMenuItem, MAX_DESCRIPTION_CHARS,
    MAX_DISMISSED_IDS, MAX_DISPLAY_LABEL_CHARS, MAX_ITEMS_PRESETS, MAX_MENU_ITEMS,
    MAX_STORED_PINNED, MAX_STORED_UNPINNED, MIN_MENU_ITEMS, PlatformMenuBackend, QuickLaunchConfig,
    QuickLaunchEntry, QuickLaunchHistoryFile, QuickLaunchMessage, QuickLaunchOpenBehavior,
    QuickLaunchState, build_entry_from_target, build_local_folder_entry, compute_entry_id,
    compute_menu_fingerprint, compute_menu_fingerprint_with_launch_configs,
    detect_platform_backend, duplicate_title_set, folder_display_name, is_plausible_local_dir_path,
    is_valid_entry_id, sanitize_launch_config_cli_name, sanitize_session_target,
    sanitize_single_line, transport_badge_label,
};
pub use store::{QUICK_LAUNCH_HISTORY_FILENAME, QuickLaunchStore};

use gpui_kit::{AnyElement, App, Window};
#[cfg(not(target_os = "macos"))]
use parking_lot::Mutex;
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionTarget, global_i18n};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, LaunchConfigService, PawshPlugin,
    PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsSubSectionDescriptor, SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
#[cfg(not(target_os = "macos"))]
use std::sync::atomic::{AtomicU64, Ordering};

/// Stable plugin identifier registered with `PluginHost`.
pub const PLUGIN_ID: &str = "pawsh.quick_launch";

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Preferences drawer tab slug contributed by this plugin.
pub const TAB_QUICK_LAUNCH: &str = "quick_launch";

/// Command palette ID to open the Quick Launch settings tab.
pub const CMD_OPEN_SETTINGS: &str = "quick_launch.open_settings";

/// Command palette ID to force-synchronize the OS taskbar/dock menu immediately.
pub const CMD_SYNC_NOW: &str = "quick_launch.sync_now";

/// Embedded SVG icon asset path registered during `init()`.
pub const ICON_HISTORY_ASSET_PATH: &str = "icons/pawsh-quick-launch-history.svg";

const ICON_HISTORY_SVG: &[u8] = IconName::History.svg_bytes();

const CAPABILITIES: PluginCapabilities = PluginCapabilities::SESSION_HOOKS
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::CLI_FLAGS);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_LOCALE_CHANGED)
    .union(HookFlags::ON_CONFIG_SAVED);

/// Serializes OS taskbar/desktop background synchronization (COM STA Jump List & XDG `.desktop`
/// writes) so concurrent events never overlap on the same AUMID or file.
#[cfg(not(target_os = "macos"))]
static OS_MENU_SYNC_LOCK: Mutex<()> = Mutex::new(());

/// Monotonic generation counter allowing superseded queued background syncs to skip cleanly.
#[cfg(not(target_os = "macos"))]
static OS_MENU_SYNC_GEN: AtomicU64 = AtomicU64::new(0);

/// Constructs the paired zero-UI (`PawshPlugin`) and GPUI (`UiPlugin`) instances for
/// `pawsh.quick_launch` sharing synchronized configuration and history state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(QuickLaunchState::default()));
    (
        Box::new(QuickLaunchPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(QuickLaunchUiPlugin { shared }),
    )
}

fn persist_history_locked(
    state: &mut QuickLaunchState,
    explicitly_removed: &HashSet<String>,
    replace_entirely: bool,
) {
    let Some(config_root) = state.config_root.clone() else {
        return;
    };
    let store = QuickLaunchStore::in_config_dir(config_root);
    if let Err(err) = store.save_merged(&mut state.history, explicitly_removed, replace_entirely) {
        tracing::warn!(
            ?err,
            path = %store.path().display(),
            "failed to persist quick_launch_history.json"
        );
    }
}

fn resolve_and_mark_entry_for_launch(
    shared: &Arc<RwLock<QuickLaunchState>>,
    entry_id: &str,
) -> Option<(SessionTarget, QuickLaunchOpenBehavior)> {
    let now_ms = pawsh_core::time::unix_epoch_ms();
    let mut guard = shared.write();
    if !guard.active {
        return None;
    }

    if guard.find_entry(entry_id).is_none()
        && let Some(config_root) = guard.config_root.clone()
    {
        let store = QuickLaunchStore::in_config_dir(config_root);
        if let Some(disk_history) = store.load_raw() {
            guard.history.merge_from(&disk_history, &HashSet::new());
        }
    }

    let target = guard.mark_launched(entry_id, now_ms)?;
    let behavior = guard.config.open_behavior;
    persist_history_locked(&mut guard, &HashSet::new(), false);
    Some((target, behavior))
}

fn build_open_actions(
    target: SessionTarget,
    behavior: QuickLaunchOpenBehavior,
    close_settings: bool,
) -> Vec<HostAction> {
    let mut actions = Vec::with_capacity(3);
    if close_settings {
        actions.push(HostAction::CloseSettings);
    }
    match behavior {
        QuickLaunchOpenBehavior::ReuseWindow => actions.push(HostAction::OpenTab(target)),
        QuickLaunchOpenBehavior::NewWindow => {
            actions.push(HostAction::OpenNewWindowWithTarget(target));
        }
    }
    actions.push(HostAction::NotifyPluginUi);
    actions
}

/// Zero-UI lifecycle plugin registering bilingual translations, `--open-history` CLI flag,
/// commands, and session hooks.
pub struct QuickLaunchPlugin {
    shared: Arc<RwLock<QuickLaunchState>>,
}

impl PawshPlugin for QuickLaunchPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Taskbar & Dock Quick Launch",
            version: env!("CARGO_PKG_VERSION"),
            description: "Publish recent & pinned folders and remote sessions to Windows Taskbar Jump Lists, macOS Dock menus, and Linux desktop quicklists.",
            author: "Pawsh",
            category: PluginCategory::Navigation,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_HISTORY_ASSET_PATH, ICON_HISTORY_SVG);
        ctx.register_cli_flag(
            CLI_FLAG_OPEN_HISTORY,
            true,
            "Open a persisted quick-launch history entry by its opaque ID",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let config_root = ctx.config_root().to_path_buf();
        let store = QuickLaunchStore::in_config_dir(&config_root);
        let loaded_history = store.load_or_seed();

        let launch_svc = ctx
            .services()
            .get::<Arc<dyn LaunchConfigService>>()
            .map(|b| Arc::clone(&*b));

        {
            let mut guard = self.shared.write();
            guard.activate_with(ctx.raw_config(), config_root);
            guard.history = loaded_history;
            guard.launch_configs_service = launch_svc;
        }

        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                "Open Taskbar & Dock Quick Launch Settings",
            )
            .with_description(
                "Manage pinned/recent sessions published to the OS taskbar or dock right-click menu",
            )
            .with_category("Preferences")
            .with_icon(IconName::History.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_SYNC_NOW, PLUGIN_ID, "Sync OS Taskbar / Dock Menu")
                .with_description(
                    "Force-refresh the Windows Jump List, macOS Dock menu, or Linux desktop quicklist",
                )
                .with_category("Navigation")
                .with_icon(IconName::History.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_CLEAR_HISTORY,
                PLUGIN_ID,
                "Clear Taskbar / Dock Quick Launch History",
            )
            .with_description("Clear all saved quick-launch history entries from disk and OS menus")
            .with_category("Navigation")
            .with_icon(IconName::History.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let mut guard = self.shared.write();
        guard.config = QuickLaunchConfig::from_toml(Some(config));
        guard.last_synced_fingerprint = None;
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => {
                self.shared.write().last_synced_fingerprint = None;
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin synchronizing native OS taskbar/dock menus and rendering the
/// Quick Launch Preferences tab.
pub struct QuickLaunchUiPlugin {
    shared: Arc<RwLock<QuickLaunchState>>,
}

impl QuickLaunchUiPlugin {
    fn schedule_os_menu_sync(&self, force: bool, show_feedback: bool, cx: &mut App) {
        if cx.is_test() {
            return;
        }

        let i18n = global_i18n().snapshot();
        let req = {
            let mut guard = self.shared.write();
            if !guard.active {
                return;
            }
            let visible = guard.visible_os_menu_entries();
            let launch_configs = guard.visible_launch_configs();
            let fp = compute_menu_fingerprint_with_launch_configs(
                &guard.config,
                i18n.locale().code(),
                &visible,
                &launch_configs,
            );
            if !force && guard.last_synced_fingerprint == Some(fp) {
                return;
            }
            guard.last_synced_fingerprint = Some(fp);
            OsMenuSyncRequest {
                enabled: guard.config.enabled,
                open_behavior: guard.config.open_behavior,
                show_quick_tasks: guard.config.show_quick_tasks,
                entries: visible,
                launch_configs,
                labels: OsMenuLabels::from_i18n(&i18n),
                home_dir: dirs::home_dir(),
            }
        };

        // macOS updates `NSMenu` directly on the AppKit main thread.
        platform::sync_os_menu_main_thread(&req, cx);

        #[cfg(target_os = "macos")]
        {
            if show_feedback {
                let mut guard = self.shared.write();
                guard.sync_feedback_ok = true;
                guard.last_sync_error = None;
            }
            let _ = force;
        }

        #[cfg(not(target_os = "macos"))]
        {
            let target_gen = OS_MENU_SYNC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
            let shared = Arc::clone(&self.shared);
            cx.spawn(async move |cx| {
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        let _lock = OS_MENU_SYNC_LOCK.lock();
                        if OS_MENU_SYNC_GEN.load(Ordering::SeqCst) != target_gen {
                            return None;
                        }
                        Some(platform::sync_os_menu_background(&req))
                    })
                    .await;

                let Some(outcome) = outcome else {
                    return;
                };

                cx.update(|cx| {
                    let mut should_refresh = false;
                    {
                        let mut guard = shared.write();
                        if !guard.active {
                            return;
                        }
                        if !outcome.dismissed_ids.is_empty()
                            && guard.apply_os_dismissals(&outcome.dismissed_ids)
                        {
                            let removed: HashSet<String> =
                                outcome.dismissed_ids.iter().cloned().collect();
                            persist_history_locked(&mut guard, &removed, false);
                            should_refresh = true;
                        }
                        if guard.last_sync_error != outcome.error {
                            guard.last_sync_error.clone_from(&outcome.error);
                            should_refresh = true;
                        }
                        if show_feedback {
                            guard.sync_feedback_ok = outcome.error.is_none();
                            should_refresh = true;
                        }
                    }
                    if should_refresh {
                        cx.refresh_windows();
                    }
                });
            })
            .detach();
        }
    }

    fn schedule_os_menu_clear(cx: &mut App) {
        if cx.is_test() {
            return;
        }
        platform::clear_os_menu_main_thread(cx);

        #[cfg(not(target_os = "macos"))]
        {
            let target_gen = OS_MENU_SYNC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
            cx.background_executor()
                .spawn(async move {
                    let _lock = OS_MENU_SYNC_LOCK.lock();
                    if OS_MENU_SYNC_GEN.load(Ordering::SeqCst) != target_gen {
                        return;
                    }
                    let _ = platform::clear_os_menu_background();
                })
                .detach();
        }
    }

    /// Handles `HostEvent::CliFlag` headlessly (called by [`UiPlugin::handle_event`] and unit tests).
    pub fn process_cli_flag(&mut self, flag: &str, value: Option<&str>) -> Vec<HostAction> {
        if (flag == CLI_FLAG_OPEN_HISTORY || flag == "open-history")
            && let Some(entry_id) = value
        {
            if let Some((target, behavior)) =
                resolve_and_mark_entry_for_launch(&self.shared, entry_id)
            {
                return build_open_actions(target, behavior, false);
            }
            tracing::warn!(
                entry_id,
                "quick-launch CLI flag --open-history did not match any persisted entry"
            );
        }
        Vec::new()
    }

    /// Processes a UI message (callable both live with GPUI and headlessly in unit tests).
    pub fn process_message(
        &mut self,
        msg: &QuickLaunchMessage,
        cx: Option<&mut App>,
    ) -> Vec<HostAction> {
        match msg {
            QuickLaunchMessage::SetEnabled(enabled) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.enabled = *enabled;
                    guard.last_synced_fingerprint = None;
                    guard.sync_feedback_ok = false;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(true, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetOpenBehavior(behavior) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.open_behavior = *behavior;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetMaxItems(limit) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.max_items = (*limit).clamp(MIN_MENU_ITEMS, MAX_MENU_ITEMS);
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetShowQuickTasks(show) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.show_quick_tasks = *show;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetShowLaunchConfigs(show) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.show_launch_configs = *show;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetTrackLocalDirs(track) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.track_local_dirs = *track;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetTrackSshHosts(track) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.track_ssh_hosts = *track;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SetTrackOtherTransports(track) => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config.track_other_transports = *track;
                    guard.last_synced_fingerprint = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(false, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::OpenEntry(entry_id) => {
                if let Some((target, behavior)) =
                    resolve_and_mark_entry_for_launch(&self.shared, entry_id)
                {
                    if let Some(app) = cx {
                        self.schedule_os_menu_sync(false, false, app);
                    }
                    return build_open_actions(target, behavior, true);
                }
                Vec::new()
            }
            QuickLaunchMessage::TogglePinEntry(entry_id) => {
                let changed = {
                    let mut guard = self.shared.write();
                    let toggled = guard
                        .toggle_pin(entry_id, pawsh_core::time::unix_epoch_ms())
                        .is_some();
                    if toggled {
                        guard.last_synced_fingerprint = None;
                        persist_history_locked(&mut guard, &HashSet::new(), true);
                    }
                    toggled
                };
                if changed {
                    if let Some(app) = cx {
                        self.schedule_os_menu_sync(false, false, app);
                    }
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            QuickLaunchMessage::RemoveEntry(entry_id) => {
                let removed = {
                    let mut guard = self.shared.write();
                    let did_remove = guard.remove_entry(entry_id);
                    if did_remove {
                        guard.last_synced_fingerprint = None;
                        let mut explicit = HashSet::new();
                        explicit.insert(entry_id.clone());
                        persist_history_locked(&mut guard, &explicit, false);
                    }
                    did_remove
                };
                if removed {
                    if let Some(app) = cx {
                        self.schedule_os_menu_sync(false, false, app);
                    }
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            QuickLaunchMessage::ClearHistory => {
                {
                    let mut guard = self.shared.write();
                    guard.clear_history();
                    guard.last_synced_fingerprint = None;
                    persist_history_locked(&mut guard, &HashSet::new(), true);
                }
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(true, false, app);
                }
                vec![HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::SyncNow => {
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(true, true, app);
                } else {
                    self.shared.write().sync_feedback_ok = true;
                }
                vec![HostAction::NotifyPluginUi]
            }
            QuickLaunchMessage::ResetDefaults => {
                let save = {
                    let mut guard = self.shared.write();
                    guard.config = QuickLaunchConfig::default();
                    guard.last_synced_fingerprint = None;
                    guard.sync_feedback_ok = false;
                    guard.last_sync_error = None;
                    ACTIONS.save_config(guard.config.to_toml())
                };
                if let Some(app) = cx {
                    self.schedule_os_menu_sync(true, false, app);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
        }
    }
}

impl UiPlugin for QuickLaunchUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        72
    }

    fn subscribed_events(&self) -> HookFlags {
        SUBSCRIBED_HOOKS
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut guard = self.shared.write();
            if !guard.active {
                let store = QuickLaunchStore::in_config_dir(config_root);
                let loaded = store.load_or_seed();
                guard.activate_with(config, config_root.to_path_buf());
                guard.history = loaded;
            }
        }
        self.schedule_os_menu_sync(true, false, cx);
        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, cx: &mut App) -> Vec<HostAction> {
        self.shared.write().deactivate();
        Self::schedule_os_menu_clear(cx);
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                let recorded = {
                    let mut guard = self.shared.write();
                    let entry = guard.record_session_opened(
                        *session_id,
                        target,
                        pawsh_core::time::unix_epoch_ms(),
                    );
                    if entry.is_some() {
                        persist_history_locked(&mut guard, &HashSet::new(), false);
                    }
                    entry
                };
                if let Some(entry) = recorded {
                    if !cx.is_test()
                        && let Some(dir) = entry.local_dir_path()
                    {
                        platform::note_recent_local_folder(&dir, cx);
                    }
                    self.schedule_os_menu_sync(false, false, cx);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionCwdUpdated(update) => {
                // On live runs, verify the reported path exists locally so SSH sessions run
                // manually inside a local shell do not pollute local directory quick-launch history.
                if !cx.is_test() && !Path::new(&update.cwd).is_dir() {
                    return Vec::new();
                }
                let recorded = {
                    let mut guard = self.shared.write();
                    let entry = guard.record_local_cwd_updated(
                        update.session_id,
                        &update.cwd,
                        pawsh_core::time::unix_epoch_ms(),
                    );
                    if entry.is_some() {
                        persist_history_locked(&mut guard, &HashSet::new(), false);
                    }
                    entry
                };
                if let Some(entry) = recorded {
                    if !cx.is_test()
                        && let Some(dir) = entry.local_dir_path()
                    {
                        platform::note_recent_local_folder(&dir, cx);
                    }
                    self.schedule_os_menu_sync(false, false, cx);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.write().forget_live_session(*session_id);
                Vec::new()
            }
            HostEvent::CliFlag { flag, value } => {
                let actions = self.process_cli_flag(flag, value.as_deref());
                if !actions.is_empty() {
                    self.schedule_os_menu_sync(false, false, cx);
                }
                actions
            }
            HostEvent::LocaleChanged(_) => {
                self.schedule_os_menu_sync(true, false, cx);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::ConfigSaved { .. } => {
                self.schedule_os_menu_sync(false, false, cx);
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_OPEN_SETTINGS => vec![HostAction::open_settings_tab(TAB_QUICK_LAUNCH)],
            CMD_SYNC_NOW => self.process_message(&QuickLaunchMessage::SyncNow, Some(cx)),
            CMD_CLEAR_HISTORY => self.process_message(&QuickLaunchMessage::ClearHistory, Some(cx)),
            other if other.starts_with(CMD_OPEN_PREFIX) => {
                let entry_id = &other[CMD_OPEN_PREFIX.len()..];
                if let Some((target, behavior)) =
                    resolve_and_mark_entry_for_launch(&self.shared, entry_id)
                {
                    self.schedule_os_menu_sync(false, false, cx);
                    build_open_actions(target, behavior, false)
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<QuickLaunchMessage>() else {
            return Vec::new();
        };
        self.process_message(&action, Some(cx))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_QUICK_LAUNCH.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::QuickLaunchKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::History.asset_path().to_string()),
            priority: 72,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_QUICK_LAUNCH)
            .then(|| i18n::QuickLaunchKey::PluginDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_QUICK_LAUNCH {
            return Vec::new();
        }
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        settings_tab::build_sub_sections(&guard, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_QUICK_LAUNCH {
            return None;
        }
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        Some(settings_tab::render_overview_header(&guard, view, sink))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_QUICK_LAUNCH {
            return None;
        }
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        Some(settings_tab::render_settings_sub_section(
            sub_section_id,
            &guard,
            view,
            sink,
        ))
    }

    fn clear_settings_input_focus(&mut self) {}

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::QuickLaunchKey as K;
        vec![
            SettingsSearchItem::new(TAB_QUICK_LAUNCH, K::SettingsEnabledTitle.key())
                .with_anchor(settings_tab::SUB_BEHAVIOR)
                .with_section(K::SettingsSectionGeneral.key())
                .with_description(K::SettingsEnabledSubtitle.key())
                .with_keywords(["jump list", "dock", "tray", "recent"]),
            SettingsSearchItem::new(TAB_QUICK_LAUNCH, K::SettingsOpenBehaviorTitle.key())
                .with_anchor(settings_tab::SUB_BEHAVIOR)
                .with_section(K::SettingsSectionBehavior.key())
                .with_keywords([
                    K::SettingsOpenBehaviorReuse.key(),
                    K::SettingsOpenBehaviorNewWindow.key(),
                    K::SettingsMaxItemsTitle.key(),
                    K::SettingsQuickTasksTitle.key(),
                ]),
            SettingsSearchItem::new(TAB_QUICK_LAUNCH, K::SettingsSectionSources.key())
                .with_anchor(settings_tab::SUB_BEHAVIOR)
                .with_keywords([
                    K::SettingsTrackLocalTitle.key(),
                    K::SettingsTrackSshTitle.key(),
                    K::SettingsTrackOtherTitle.key(),
                ]),
            SettingsSearchItem::new(TAB_QUICK_LAUNCH, K::SettingsSectionLaunchConfigs.key())
                .with_anchor(settings_tab::SUB_LISTS)
                .with_keywords([
                    K::SettingsLaunchConfigsSaveCurrent.key(),
                    K::SettingsShowLaunchConfigsTitle.key(),
                    "workspace",
                    "layout",
                ]),
            SettingsSearchItem::new(TAB_QUICK_LAUNCH, K::SettingsSectionHistory.key())
                .with_anchor(settings_tab::SUB_LISTS)
                .with_keywords([K::SettingsHistoryClear.key(), K::SettingsSyncNow.key()]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_QUICK_LAUNCH {
            return None;
        }
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        Some(settings_tab::render_settings_tab(&guard, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::MenuItem;
    use pawsh_config::{PluginsConfig, RecentWorkspacesState, RecentWorkspacesStore};
    use pawsh_core::{LocalShellConfig, SessionId};
    use pawsh_plugin_api::{PluginHost, SessionCwdUpdate};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

    fn temp_config_dir(label: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pawsh-quick-launch-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn make_local_target(dir: &str) -> SessionTarget {
        SessionTarget::local(&LocalShellConfig {
            working_dir: Some(PathBuf::from(dir)),
            ..LocalShellConfig::default()
        })
    }

    fn make_ssh_target(name: &str, host: &str, user: &str, port: u16) -> SessionTarget {
        SessionTarget {
            transport_id: "ssh".to_string(),
            label: name.to_string(),
            subtitle: Some(format!("{user}@{host}:{port}")),
            icon_path: None,
            color_tag: None,
            env_tag: None,
            payload: serde_json::json!({
                "id": format!("profile-{name}"),
                "host": host,
                "port": port,
                "username": user,
                "password": "super-secret-password",
                "passphrase": "key-passphrase",
                "nested": {
                    "api_key": "sk-1234",
                    "safe_flag": true
                }
            }),
        }
    }

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        assert_eq!(i18n::BUNDLES.len(), 2);
        let en = &i18n::BUNDLES[0];
        let zh = &i18n::BUNDLES[1];
        let en_keys: HashSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
        let zh_keys: HashSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), en.entries.len());
        assert_eq!(zh_keys.len(), zh.entries.len());
        assert_eq!(en_keys, zh_keys);
        for (_, value) in en.entries.iter().chain(zh.entries.iter()) {
            assert_ne!(value.trim(), "");
        }
    }

    #[test]
    fn config_roundtrips_and_clamps_limits() {
        let def = QuickLaunchConfig::default();
        assert!(def.enabled);
        assert_eq!(def.max_items, DEFAULT_MENU_ITEMS);
        assert_eq!(def.open_behavior, QuickLaunchOpenBehavior::ReuseWindow);
        assert!(def.track_local_dirs);
        assert!(def.track_ssh_hosts);
        assert!(def.track_other_transports);
        assert!(def.show_quick_tasks);

        let custom = QuickLaunchConfig {
            enabled: true,
            max_items: 99,
            open_behavior: QuickLaunchOpenBehavior::NewWindow,
            track_local_dirs: true,
            track_ssh_hosts: false,
            track_other_transports: true,
            show_quick_tasks: false,
            show_launch_configs: false,
        };
        let raw = custom.to_toml();
        let parsed = QuickLaunchConfig::from_toml(Some(&raw));
        assert_eq!(parsed.max_items, MAX_MENU_ITEMS);
        assert_eq!(parsed.open_behavior, QuickLaunchOpenBehavior::NewWindow);
        assert!(!parsed.track_ssh_hosts);
        assert!(!parsed.show_quick_tasks);

        let tiny = toml::toml! { max_items = 1 };
        let parsed_tiny = QuickLaunchConfig::from_toml(Some(&toml::Value::Table(tiny)));
        assert_eq!(parsed_tiny.max_items, MIN_MENU_ITEMS);
    }

    #[test]
    fn sanitization_strips_credentials_recursively_from_targets() {
        let ssh = make_ssh_target("Prod Web", "10.0.1.42", "deploy", 2222);
        let entry = build_entry_from_target(&ssh, 1_000).expect("ssh entry should build");
        let obj = entry.target.payload.as_object().expect("payload object");
        assert!(!obj.contains_key("password"));
        assert!(!obj.contains_key("passphrase"));
        assert_eq!(obj.get("host").and_then(|v| v.as_str()), Some("10.0.1.42"));
        let nested = obj
            .get("nested")
            .and_then(|v| v.as_object())
            .expect("nested object");
        assert!(!nested.contains_key("api_key"));
        assert_eq!(
            nested.get("safe_flag").and_then(serde_json::Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn blank_local_shell_without_cwd_is_ignored_until_cwd_is_known() {
        let mut state = QuickLaunchState::default();
        state.activate_with(None, PathBuf::from("."));

        let blank_local = SessionTarget::local(&LocalShellConfig::default());
        let sid = SessionId::new();
        assert!(
            state
                .record_session_opened(sid, &blank_local, 100)
                .is_none()
        );
        assert_eq!(state.history.entries.len(), 0);

        let cwd_path = if cfg!(windows) {
            r"E:\GitHub\Pawsh"
        } else {
            "/home/dev/pawsh"
        };
        let entry = state
            .record_local_cwd_updated(sid, cwd_path, 200)
            .expect("OSC 7 local cwd should be recorded");
        assert_eq!(entry.title, if cfg!(windows) { "Pawsh" } else { "pawsh" });
        assert_eq!(state.history.entries.len(), 1);
    }

    #[test]
    fn pinned_ordering_dedup_and_dismissals_behave_deterministically() {
        let mut state = QuickLaunchState::default();
        state.activate_with(None, PathBuf::from("."));

        let s1 = make_ssh_target("Alpha", "alpha.example.com", "root", 22);
        let s2 = make_ssh_target("Beta", "beta.example.com", "ops", 22);
        let s3 = make_ssh_target("Gamma", "gamma.example.com", "dev", 22);

        let e1 = state
            .record_session_opened(SessionId::new(), &s1, 100)
            .expect("e1");
        let e2 = state
            .record_session_opened(SessionId::new(), &s2, 200)
            .expect("e2");
        let e3 = state
            .record_session_opened(SessionId::new(), &s3, 300)
            .expect("e3");

        // Newest unpinned first: Gamma, Beta, Alpha.
        assert_eq!(state.history.entries[0].id, e3.id);
        assert_eq!(state.history.entries[1].id, e2.id);
        assert_eq!(state.history.entries[2].id, e1.id);

        // Pin Alpha -> jumps above recent items.
        assert_eq!(state.toggle_pin(&e1.id, 400), Some(true));
        assert_eq!(state.history.entries[0].id, e1.id);
        assert!(state.history.entries[0].pinned);

        // Windows OS dismissal removes Beta and remembers its ID.
        assert!(state.apply_os_dismissals(std::slice::from_ref(&e2.id)));
        assert!(state.find_entry(&e2.id).is_none());
        assert!(state.history.dismissed_ids.contains(&e2.id));

        // Explicitly reopening Beta clears its dismissal and restores it to history.
        let reopened = state
            .record_session_opened(SessionId::new(), &s2, 500)
            .expect("reopened");
        assert_eq!(reopened.id, e2.id);
        assert!(!state.history.dismissed_ids.contains(&e2.id));
    }

    #[test]
    fn store_seeds_from_recent_workspaces_and_merges_concurrent_saves() {
        let dir = temp_config_dir("seed-merge");
        let recent_store = RecentWorkspacesStore::in_config_dir(&dir);
        let mut recent = RecentWorkspacesState::default();
        let seeded_path = if cfg!(windows) {
            r"E:\Work\RepoA"
        } else {
            "/work/repo-a"
        };
        recent.record_opened(seeded_path, 1_000);
        recent.toggle_pin(seeded_path, 1_100);
        recent_store.save(&recent).expect("save recent workspaces");

        let store = QuickLaunchStore::in_config_dir(&dir);
        let seeded = store.load_or_seed();
        assert_eq!(seeded.entries.len(), 1);
        assert!(seeded.entries[0].pinned);

        // Simulate window A saving SSH host 1 while window B saves SSH host 2.
        let mut win_a = seeded.clone();
        let host_a = build_entry_from_target(&make_ssh_target("HostA", "a.local", "u", 22), 2_000)
            .expect("host_a");
        win_a.entries.push(host_a.clone());
        store
            .save_merged(&mut win_a, &HashSet::new(), false)
            .expect("save win_a");

        let mut win_b = seeded;
        let host_b = build_entry_from_target(&make_ssh_target("HostB", "b.local", "u", 22), 3_000)
            .expect("host_b");
        win_b.entries.push(host_b.clone());
        store
            .save_merged(&mut win_b, &HashSet::new(), false)
            .expect("save win_b");

        let reloaded = store.load_raw().expect("reload");
        assert_eq!(reloaded.entries.len(), 3);
        assert!(reloaded.entries.iter().any(|e| e.id == host_a.id));
        assert!(reloaded.entries.iter().any(|e| e.id == host_b.id));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_jump_list_plan_disambiguates_and_parses_removed_args() {
        let dir_a = if cfg!(windows) {
            r"E:\Work\Frontend\app"
        } else {
            "/work/Frontend/app"
        };
        let dir_b = if cfg!(windows) {
            r"E:\Work\Backend\app"
        } else {
            "/work/Backend/app"
        };
        let mut e_a = build_entry_from_target(&make_local_target(dir_a), 200).expect("e_a");
        e_a.pinned = true;
        e_a.pinned_at_epoch_ms = Some(150);
        let e_b = build_entry_from_target(&make_local_target(dir_b), 300).expect("e_b");
        let e_ssh = build_entry_from_target(&make_ssh_target("Prod", "prod.io", "ops", 22), 400)
            .expect("e_ssh");

        let req = OsMenuSyncRequest {
            enabled: true,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            show_quick_tasks: true,
            entries: vec![e_a.clone(), e_b, e_ssh.clone()],
            launch_configs: Vec::new(),
            labels: OsMenuLabels::default(),
            home_dir: None,
        };
        let plan = build_windows_jump_list_plan(&req);
        assert_eq!(plan.categories.len(), 2);
        assert_eq!(plan.categories[0].name, "Pinned");
        assert_eq!(plan.categories[0].items.len(), 1);
        assert_eq!(
            plan.categories[0].items[0].icon,
            WindowsJumpListIcon::Folder
        );
        // Duplicate folder name "app" is disambiguated with its path.
        assert!(plan.categories[0].items[0].title.contains("Frontend"));
        assert!(plan.categories[1].items[0].title.contains("Backend"));
        assert_eq!(plan.categories[1].items[1].icon, WindowsJumpListIcon::App);
        assert_eq!(plan.tasks.len(), 2);

        let parsed = parse_open_history_id_from_args(&plan.categories[0].items[0].arguments);
        assert_eq!(parsed.as_deref(), Some(e_a.id.as_str()));
        assert_eq!(
            parse_open_history_id_from_args(&format!("--open-history={}", e_ssh.id)).as_deref(),
            Some(e_ssh.id.as_str())
        );
        assert!(parse_open_history_id_from_args("--open-history not-a-valid-hex").is_none());
    }

    #[test]
    fn macos_dock_menu_builder_emits_pinned_recent_tasks_and_clear() {
        let mut e_pin =
            build_entry_from_target(&make_ssh_target("Prod", "prod.io", "ops", 22), 200)
                .expect("pin");
        e_pin.pinned = true;
        let e_rec = build_entry_from_target(&make_ssh_target("Staging", "stg.io", "dev", 22), 300)
            .expect("rec");

        let req = OsMenuSyncRequest {
            enabled: true,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            show_quick_tasks: true,
            entries: vec![e_pin, e_rec],
            launch_configs: Vec::new(),
            labels: OsMenuLabels::default(),
            home_dir: None,
        };
        let items = build_dock_menu_items(&req);
        // Expected: [Pinned, Separator, Recent, Separator, New Window, New Tab, Separator, Clear]
        assert_eq!(items.len(), 8);
        assert!(matches!(items[1], MenuItem::Separator));
        assert!(matches!(items[3], MenuItem::Separator));
        assert!(matches!(items[6], MenuItem::Separator));

        let disabled_req = OsMenuSyncRequest {
            enabled: false,
            ..req
        };
        assert!(build_dock_menu_items(&disabled_req).is_empty());
    }

    #[test]
    fn linux_desktop_quicklist_renders_escapes_preserves_and_strips_cleanly() {
        let dir = temp_config_dir("linux-desktop");
        let desktop_path = dir.join("pawsh.desktop");

        assert_eq!(escape_desktop_exec_arg("/usr/bin/pawsh"), "/usr/bin/pawsh");
        assert_eq!(
            escape_desktop_exec_arg("/opt/My Apps/pawsh $100%"),
            "\"/opt/My Apps/pawsh \\$100%%\""
        );

        let base = "\
[Desktop Entry]
Version=1.0
Type=Application
Name=Pawsh
Exec=/usr/bin/pawsh
Actions=new-window;custom-user-action;
StartupWMClass=pawsh

[Desktop Action new-window]
Name=New Window
Exec=/usr/bin/pawsh --new-instance

[Desktop Action custom-user-action]
Name=My Custom Action
Exec=/usr/bin/pawsh --cwd /tmp
";
        let mut pinned =
            build_entry_from_target(&make_ssh_target("Prod", "prod.io", "ops", 22), 500)
                .expect("pinned");
        pinned.pinned = true;
        let req = OsMenuSyncRequest {
            enabled: true,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            show_quick_tasks: true,
            entries: vec![pinned.clone()],
            launch_configs: Vec::new(),
            labels: OsMenuLabels::default(),
            home_dir: None,
        };

        std::fs::write(&desktop_path, base).expect("write base");
        sync_desktop_file_at(&desktop_path, &[], "/opt/My Apps/pawsh", &req).expect("sync");
        let rendered = std::fs::read_to_string(&desktop_path).expect("read rendered");

        // Preserves existing `new-window` without duplicating `quick-launch-new-window`.
        assert!(rendered.contains("custom-user-action"));
        assert!(rendered.contains("new-window;"));
        assert!(!rendered.contains("quick-launch-new-window"));
        assert!(rendered.contains(&format!("quick-launch-{}", pinned.id)));
        assert!(rendered.contains(MANAGED_NEW_TAB_ACTION));
        assert!(rendered.contains(&format!(
            "Exec=\"/opt/My Apps/pawsh\" --reuse-instance --open-history {}",
            pinned.id
        )));

        // Clearing strips only managed actions while keeping user & package actions intact.
        clear_desktop_file_at(&desktop_path).expect("clear");
        let stripped = std::fs::read_to_string(&desktop_path).expect("read stripped");
        assert!(!stripped.contains("quick-launch-"));
        assert!(stripped.contains("Actions=new-window;custom-user-action;"));
        assert!(stripped.contains("[Desktop Action custom-user-action]"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_host_lifecycle_and_cli_open_history_flag_dispatch() {
        let dir = temp_config_dir("plugin-host");
        let shared = Arc::new(RwLock::new(QuickLaunchState::default()));
        let domain: Box<dyn PawshPlugin> = Box::new(QuickLaunchPlugin {
            shared: Arc::clone(&shared),
        });
        let mut ui = QuickLaunchUiPlugin { shared };
        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register quick_launch");
        assert_eq!(id.as_str(), PLUGIN_ID);

        assert!(
            host.cli_flags()
                .iter()
                .any(|f| f.flag == CLI_FLAG_OPEN_HISTORY && f.takes_value)
        );
        host.activate_plugin(&id, &PluginsConfig::default(), &dir)
            .expect("activate");
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_SYNC_NOW))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CLEAR_HISTORY))
                .is_some()
        );

        // Record an entry via shared state and verify `--open-history <id>` emits OpenTab.
        let ssh = make_ssh_target("Prod API", "api.prod.internal", "deploy", 22);
        let entry = ui
            .shared
            .write()
            .record_session_opened(SessionId::new(), &ssh, 5_000)
            .expect("record");

        let actions = ui.process_cli_flag(CLI_FLAG_OPEN_HISTORY, Some(&entry.id));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::OpenTab(t) if t.label == "Prod API"))
        );

        // Switch open_behavior to NewWindow and verify `--open-history <id>` emits OpenNewWindowWithTarget.
        let _ = ui.process_message(
            &QuickLaunchMessage::SetOpenBehavior(QuickLaunchOpenBehavior::NewWindow),
            None,
        );
        let actions_nw = ui.process_cli_flag(CLI_FLAG_OPEN_HISTORY, Some(&entry.id));
        assert!(
            actions_nw.iter().any(
                |a| matches!(a, HostAction::OpenNewWindowWithTarget(t) if t.label == "Prod API")
            )
        );

        // Verify SessionCwdUpdate struct is usable without panicking.
        let cwd_ev = SessionCwdUpdate::parse_osc7(SessionId::new(), None, "file:///tmp/demo");
        assert!(cwd_ev.is_some());

        host.deactivate_plugin(&id).expect("deactivate");
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct TestHostView;
    impl gpui_kit::Render for TestHostView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            gpui_kit::div()
        }
    }

    #[gpui_kit::test]
    fn gpui_ui_plugin_lifecycle_dynamic_open_command_and_settings_render(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{px, size};
        use pawsh_config::{ActiveSessionsDisplay, TerminalSettings};
        use pawsh_core::{I18nRegistry, Locale, TabId, ThemeTone, WindowId};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_ui::{MotionPolicy, ResolvedTheme, host_action_sink};

        let dir = temp_config_dir("gpui-e2e");
        let (_domain, mut ui) = create_plugin();
        let win = cx.open_window(size(px(640.0), px(480.0)), |_, _| TestHostView);

        let i18n_reg = I18nRegistry::with_core_bundles(Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let dark_theme = Arc::new(ResolvedTheme::core_default());
        let light_theme = Arc::new(ResolvedTheme::core_light_default());
        let motion = MotionPolicy::instant();
        let term_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});

        let sid_local = SessionId::new();
        let sid_ssh = SessionId::new();
        let local_path = if cfg!(windows) {
            r"E:\GitHub\Pawsh"
        } else {
            "/home/dev/pawsh"
        };
        let ssh_target = make_ssh_target("Prod Edge", "edge.prod.io", "ops", 22);

        win.update(cx, |_, window, cx| {
            let act_actions = ui.on_activate(None, &dir, window, cx);
            assert!(
                act_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::NotifyPluginUi))
            );

            // Record a local directory and SSH host via HostEvent::SessionOpened.
            let _ = ui.handle_event(
                &HostEvent::SessionOpened {
                    session_id: sid_local,
                    target: make_local_target(local_path),
                },
                window,
                cx,
            );
            let _ = ui.handle_event(
                &HostEvent::SessionOpened {
                    session_id: sid_ssh,
                    target: ssh_target.clone(),
                },
                window,
                cx,
            );

            // Render settings tab in both Dark/Light and En/ZhCn with populated history.
            for (theme, locale) in [(&dark_theme, Locale::En), (&light_theme, Locale::ZhCn)] {
                i18n_reg.set_locale(locale);
                let i18n_snap = i18n_reg.snapshot();
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme,
                    motion: &motion,
                    i18n: &i18n_snap,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_settings,
                    active_sessions_display: ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(640.0), px(480.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(TAB_QUICK_LAUNCH),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                assert!(
                    ui.render_settings_tab(TAB_QUICK_LAUNCH, &view, &sink)
                        .is_some()
                );
                assert!(ui.render_settings_tab("other_tab", &view, &sink).is_none());

                // Dynamic macOS Dock Menu command routes cleanly to OpenTab.
                let ssh_id = build_entry_from_target(&ssh_target, 1)
                    .expect("ssh entry")
                    .id;
                let dock_cmd = CommandId::from(format!("{CMD_OPEN_PREFIX}{ssh_id}"));
                let opened = ui.handle_command(&dock_cmd, &view, window, cx);
                assert!(
                    opened
                        .iter()
                        .any(|a| matches!(a, HostAction::OpenTab(t) if t.label == "Prod Edge"))
                );

                // CLI `--open-history <id>` delivered via UiPlugin::handle_event opens cleanly.
                let cli_opened = ui.handle_event(
                    &HostEvent::CliFlag {
                        flag: CLI_FLAG_OPEN_HISTORY.to_string(),
                        value: Some(ssh_id),
                    },
                    window,
                    cx,
                );
                assert!(
                    cli_opened
                        .iter()
                        .any(|a| matches!(a, HostAction::OpenTab(t) if t.label == "Prod Edge"))
                );
            }

            // Clear command empties history and deactivate resets cleanly.
            let i18n_snap = i18n_reg.snapshot();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &dark_theme,
                motion: &motion,
                i18n: &i18n_snap,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term_settings,
                active_sessions_display: ActiveSessionsDisplay::default(),
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: size(px(640.0), px(480.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_QUICK_LAUNCH),
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: true,
                commands: &commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            let _ = ui.handle_command(&CommandId::from(CMD_CLEAR_HISTORY), &view, window, cx);
            assert!(
                ui.render_settings_tab(TAB_QUICK_LAUNCH, &view, &sink)
                    .is_some()
            );
            let _ = ui.on_deactivate(window, cx);
            assert!(
                ui.render_settings_tab(TAB_QUICK_LAUNCH, &view, &sink)
                    .is_none()
            );
        })
        .expect("gpui window update");

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct StubLaunchConfigService {
        configs: Vec<pawsh_plugin_api::LaunchConfigSummary>,
    }

    impl LaunchConfigService for StubLaunchConfigService {
        fn list_configs(&self) -> Vec<pawsh_plugin_api::LaunchConfigSummary> {
            self.configs.clone()
        }
    }

    #[test]
    fn launch_configs_jump_lists_dock_and_desktop_escape_hostile_names_safely() {
        use pawsh_plugin_api::{LaunchConfigSource, LaunchConfigSummary};

        // Hostile injection names MUST be safely escaped across all OS backends.
        let hostile_names = [
            "$(rm -rf /)",
            "`id`; calc.exe",
            "dev \"quoted\" \\\\",
            "line1\nExec=/bin/evil",
        ];
        assert_eq!(
            format_windows_launch_config_args("dev").as_deref(),
            Some("cli launch -- dev")
        );
        assert_eq!(
            format_windows_launch_config_args("dev \"quoted\" \\").as_deref(),
            Some("cli launch -- \"dev \\\"quoted\\\" \\\\\"")
        );
        assert_eq!(
            format_windows_launch_config_args("$(rm -rf /)").as_deref(),
            Some("cli launch -- \"$(rm -rf /)\"")
        );
        assert_eq!(
            format_windows_launch_config_args("--repo=/evil").as_deref(),
            Some("cli launch -- --repo=/evil")
        );
        assert!(format_windows_launch_config_args("   \r\n\t  ").is_none());

        let summaries: Vec<LaunchConfigSummary> = hostile_names
            .iter()
            .enumerate()
            .map(|(idx, name)| LaunchConfigSummary {
                id: format!("user:{idx}"),
                name: (*name).to_string(),
                description: "Workspace layout".to_string(),
                source: LaunchConfigSource::User,
                tab_count: 2,
                pane_count: 3,
                repo_root: None,
                trusted: true,
                has_startup_commands: false,
            })
            .collect();

        let dir = temp_config_dir("launch-configs-svc");
        let shared = Arc::new(RwLock::new(QuickLaunchState::default()));
        let domain: Box<dyn PawshPlugin> = Box::new(QuickLaunchPlugin {
            shared: Arc::clone(&shared),
        });
        let mut host = PluginHost::new();
        let svc: Arc<dyn LaunchConfigService> =
            Arc::new(StubLaunchConfigService { configs: summaries });
        host.services().register_core(Arc::new(svc));
        let id = host.register(domain).expect("register");
        host.activate_plugin(&id, &PluginsConfig::default(), &dir)
            .expect("activate");

        let menu_configs = shared.read().visible_launch_configs();
        assert_eq!(menu_configs.len(), hostile_names.len());

        let req = OsMenuSyncRequest {
            enabled: true,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            show_quick_tasks: false,
            entries: Vec::new(),
            launch_configs: menu_configs,
            labels: OsMenuLabels::default(),
            home_dir: None,
        };

        // 1. Windows Jump List puts Launch Configs in their own category with safe argv quoting.
        let plan = build_windows_jump_list_plan(&req);
        assert_eq!(plan.categories.len(), 1);
        assert_eq!(plan.categories[0].name, "Launch Configs");
        assert_eq!(plan.categories[0].items.len(), hostile_names.len());
        assert_eq!(
            plan.categories[0].items[0].arguments,
            "cli launch -- \"$(rm -rf /)\""
        );

        // 2. Linux `.desktop` quicklist hashes section IDs, strips newlines from Name, and escapes Exec.
        let rendered = render_desktop_entry_with_quick_launch(None, "/usr/bin/pawsh", &req);
        assert!(rendered.contains(MANAGED_LAUNCH_CONFIG_ACTION_PREFIX));
        assert!(rendered.contains("Exec=/usr/bin/pawsh cli launch -- \"\\$(rm -rf /)\""));
        assert!(rendered.contains("Exec=/usr/bin/pawsh cli launch -- \"\\`id\\`; calc.exe\""));
        assert!(!rendered.contains("\nExec=/bin/evil\n"));
        // Stripping quick-launch actions removes all launch-config actions cleanly.
        let stripped = strip_quick_launch_actions(&rendered);
        assert!(!stripped.contains(MANAGED_LAUNCH_CONFIG_ACTION_PREFIX));

        // 3. macOS Dock menu emits 1 action per launch config.
        let dock_items = build_dock_menu_items(&req);
        assert_eq!(dock_items.len(), hostile_names.len());

        // 4. Repo-scoped launch configs preserve `--repo <escaped_repo> -- <escaped_name>` across
        //    Windows Jump Lists & Linux `.desktop`, stay distinct from same-named user configs,
        //    and reject control-character repo paths.
        let hostile_repo = PathBuf::from("/srv/my repo \"$(id)\"");
        let repo_args = format_windows_launch_config_args_with_repo("dev", Some(&hostile_repo));
        assert_eq!(
            repo_args.as_deref(),
            Some("cli launch --repo \"/srv/my repo \\\"$(id)\\\"\" -- dev")
        );
        assert!(
            format_windows_launch_config_args_with_repo(
                "dev",
                Some(Path::new("/tmp/bad\nExec=/bin/evil"))
            )
            .is_none()
        );

        let user_dev = LaunchConfigSummary {
            id: "user:dev".to_string(),
            name: "dev".to_string(),
            description: String::new(),
            source: LaunchConfigSource::User,
            tab_count: 1,
            pane_count: 2,
            repo_root: None,
            trusted: true,
            has_startup_commands: false,
        };
        let repo_dev = LaunchConfigSummary {
            id: "repo:dev".to_string(),
            name: "dev".to_string(),
            description: "Project layout".to_string(),
            source: LaunchConfigSource::RepoWorkspace,
            tab_count: 2,
            pane_count: 4,
            repo_root: Some(hostile_repo),
            trusted: true,
            has_startup_commands: true,
        };
        let bad_repo_dev = LaunchConfigSummary {
            repo_root: Some(PathBuf::from("/tmp/evil\nExec=/bin/pwn")),
            ..repo_dev.clone()
        };
        assert!(LaunchConfigMenuItem::from_summary(&bad_repo_dev).is_none());

        let i18n_reg = pawsh_core::I18nRegistry::new();
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        i18n_reg.set_locale(pawsh_core::Locale::ZhCn);
        let zh_labels = OsMenuLabels::from_i18n(&i18n_reg.snapshot());
        assert_eq!(zh_labels.category_launch_configs, "启动配置");

        let repo_req = OsMenuSyncRequest {
            enabled: true,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            show_quick_tasks: false,
            entries: Vec::new(),
            launch_configs: vec![
                LaunchConfigMenuItem::from_summary(&user_dev).expect("user_dev"),
                LaunchConfigMenuItem::from_summary(&repo_dev).expect("repo_dev"),
            ],
            labels: zh_labels,
            home_dir: None,
        };
        let win_repo_plan = build_windows_jump_list_plan(&repo_req);
        assert_eq!(win_repo_plan.categories.len(), 1);
        assert_eq!(win_repo_plan.categories[0].name, "启动配置");
        assert_eq!(win_repo_plan.categories[0].items.len(), 2);
        assert_eq!(
            win_repo_plan.categories[0].items[0].arguments,
            "cli launch -- dev"
        );
        assert_eq!(
            win_repo_plan.categories[0].items[0].description,
            "启动 dev（1 个标签页 · 2 个窗格）"
        );
        assert_eq!(
            win_repo_plan.categories[0].items[1].arguments,
            "cli launch --repo \"/srv/my repo \\\"$(id)\\\"\" -- dev"
        );
        assert_eq!(
            win_repo_plan.categories[0].items[1].description,
            "Project layout（2 个标签页 · 4 个窗格）"
        );

        let linux_repo = render_desktop_entry_with_quick_launch(None, "/usr/bin/pawsh", &repo_req);
        let desktop_prefix = format!("[Desktop Action {MANAGED_LAUNCH_CONFIG_ACTION_PREFIX}");
        assert_eq!(linux_repo.matches(&desktop_prefix).count(), 2);
        assert!(linux_repo.contains("Exec=/usr/bin/pawsh cli launch -- dev\n"));
        assert!(linux_repo.contains(
            "Exec=/usr/bin/pawsh cli launch --repo \"/srv/my repo \\\"\\$(id)\\\"\" -- dev\n"
        ));

        let mac_repo_items = build_dock_menu_items(&repo_req);
        assert_eq!(mac_repo_items.len(), 2);

        // 5. Hot-disable clears the service reference cleanly.
        host.deactivate_plugin(&id).expect("deactivate");
        assert!(shared.read().launch_configs_service.is_none());
        assert_eq!(shared.read().visible_launch_configs().len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quick_launch_sub_menus_overview_and_search_anchors() {
        let dir = temp_config_dir("sub-menus");
        let shared = Arc::new(RwLock::new(QuickLaunchState::default()));
        let ui = QuickLaunchUiPlugin { shared };
        ui.shared.write().activate_with(None, dir.clone());

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n_reg = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let i18n = i18n_reg.snapshot();
        let term_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1024.0), gpui_kit::px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_QUICK_LAUNCH),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(
            ui.settings_tab_description(TAB_QUICK_LAUNCH, &view)
                .is_some()
        );
        let subs = ui.settings_sub_sections(TAB_QUICK_LAUNCH, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["behavior", "lists"]);
        assert!(
            ui.render_settings_overview_header(TAB_QUICK_LAUNCH, &view, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_tab(TAB_QUICK_LAUNCH, &view, &sink)
                .is_some()
        );
        for sub_id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_QUICK_LAUNCH, sub_id, &view, &sink)
                    .is_some()
            );
        }
        for item in ui.settings_search_items(&view) {
            let anchor = item.anchor_id.as_deref().expect("search anchor set");
            assert!(ids.contains(&anchor), "unexpected anchor {anchor}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
