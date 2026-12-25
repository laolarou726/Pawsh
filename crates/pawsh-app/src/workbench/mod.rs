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
pub mod input;
pub mod ipc_handler;
pub mod observer_bridge;
pub mod plugin_window;
pub mod quake_hotkey;
pub mod state;
pub mod titlebar;
pub mod window_drag;
pub mod window_modes;
pub mod workspace_persistence;

use crate::bootstrap::create_builtin_plugins;
use crate::cli::CliLaunchOptions;
use crate::core_settings::{
    CoreKeybindingsCallback, CorePluginsCallback, CoreSettingsSearchCallback, CoreTerminalCallback,
    CoreUpdateCallback, CoreWorkspaceCallback, SettingsModalMotion, TAB_ABOUT,
    TerminalAdvancedActionHandler, ordered_settings_tabs, render_core_settings_modal,
    resolve_active_settings_tab,
};
use crate::desktop_pane::toolbar::{DesktopToolbarProps, render_live_settings_drawer};
use crate::desktop_pane::{DesktopOverlaySyncCallback, DesktopPaneView};
use crate::i18n::{AppSettingsKey, WorkbenchKey, init_app_i18n};
use crate::logging_init::LogRuntime;
use crate::oobe::{
    OobeFinishCallback, OobeLaunchConfig, OobeResult, OobeThemeOption, open_oobe_window,
};
use crate::power_monitor::{PowerMonitorGuard, PowerNetEvent, subscribe_power_monitor};
use crate::session_manager::SessionManager;
use crate::terminal_pane::effects::TerminalVisualEffects;
use crate::terminal_pane::{
    A11yEventCallback, FileHoverCallback, OverlaySyncCallback, PaneA11yEvent, TerminalPaneView,
};
use crate::updater::{UpdateManager, UpdateStatus};
use crate::workspace_hub::{
    AppSharedContext, DetachedSessionBundle, DetachedTabEntry, DetachedTabTransfer,
    PendingWindowAdoptRequest, SharedConfigWatchEvent, WindowSessionEntry, WorkspaceHubState,
};
use actions::{
    OpenProfile1, OpenProfile2, OpenProfile3, OpenProfile4, OpenProfile5, OpenProfile6,
    OpenProfile7, OpenProfile8, OpenProfile9, SelectTab1, SelectTab2, SelectTab3, SelectTab4,
    SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9, core_default_keybinding_entries,
    register_core_commands, sync_keybindings, sync_local_profile_commands,
};
use close_confirm::{
    CloseConfirmAction, CloseConfirmCallback, CloseConfirmIntent, render_close_confirm_modal,
};
use command_guard::{
    CommandGuardAction, CommandGuardCallback, PendingCommandGuard, SessionCommandLineTracker,
    render_command_guard_modal,
};
use gpui_kit::{
    AnimationExt, AnyElement, AnyWindowHandle, AppContext, BorrowAppContext, Bounds, ClipboardItem,
    Context, DispatchPhase, DisplayId, DragMoveEvent, ElementId, ElementInputHandler, Entity,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, PathPromptOptions, Pixels, Point, Render, Size,
    Styled, Subscription, Task, Window, canvas, div, point, px, size,
};
use observer_bridge::{ObserverLineQueue, SessionObserverBridge};
use parking_lot::RwLock;
use pawsh_components::{Card, EmptyState, TextEditState, Toast, Tone};
use pawsh_config::{
    AppConfig, ConfigStore, KeybindingConflict, KeybindingPlatform, KeybindingsConfig,
    NewSessionWorkingDirMode, PersistedWindowState, TerminalSettings, WindowCloseBehavior,
    normalize_workspace_folder_path,
};
use pawsh_core::{
    BackdropMode, CONTROL_NETWORK_CHANGED, CONTROL_SYSTEM_WAKE, ConnectionState, DesktopSize,
    EnvironmentVisualStyle, HighlightSpan, I18nSnapshot, LayoutNode, Locale, MinimapSnapshot,
    NoticeLevel, NotificationProtocol, Osc133Marker, PaneId, PluginId, RgbColor, RowHighlighter,
    SearchMatchSnapshot, SearchQuery, SessionControlEvent, SessionId, SessionNotice,
    SessionScrollMetrics, SessionTarget, SpatialDirection, SplitDirection, TabId,
    TerminalInputEvent, TerminalNotificationUrgency, TerminalProgressState as CoreProgressState,
    TerminalProtocolEvent, TerminalSize, ThemeTone, TransportControl, WindowId, global_i18n,
};
use pawsh_motion::system::{detect_os_reduce_motion_cached, refresh_os_reduce_motion_cache};
use pawsh_motion::{
    MotionExt, MotionTokens, PageTransitionController, PrepaintMotionElement, PresenceController,
    PresenceSlot, TransitionDirection, TransitionPreset,
};
use pawsh_plugin_api::{
    AdoptedTabGroupInfo, AdoptedTabOrgMetadata, AsyncRuntimeService, CommandId,
    CommandInterceptDecision, HookFlags, HostAction, HostEvent, KeybindingsSnapshotProvider,
    NotificationUrgency, ObserverInterest, OverlayId, PluginDescriptor, PluginHost, PluginState,
    SearchOverlayStore, SessionCwdUpdate, SettingsSnapshotProvider, TabDragPayload,
    TabDragVisualMode, TabDropIndicator, TabOrganizationProvider, TerminalBarDock,
    TerminalNotificationPayload, TerminalNotificationSource, TerminalProgressState,
    TerminalProgressUpdate, TerminalSessionInspector, WorkspaceHub,
};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::a11y::{A11yBounds, A11yController, A11yNodeId};
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::window_chrome::{
    gpui_background_appearance, pawsh_window_options, pawsh_window_options_on_display,
    render_client_resize_handles,
};
use pawsh_ui::{
    ActiveCursorContext, ActiveSessionSummary, HostActionSink, I18nUiExt, ModifierCancelReason,
    MotionPolicy, PaneOverlayContext, ResolvedTheme, SessionSummary, SystemAccentWatcher,
    TabSummary, UiExtensionRegistry, WhenExt, WorkspaceRenderView, appearance_tone,
    detect_system_accent_cached, host_action_sink, refresh_system_accent_cache, rgb_to_hsla,
    spawn_system_accent_watcher,
};
use plugin_window::PluginWindowView;
use rustc_hash::FxHasher;
use state::{ActiveSessionNotice, CoreSessionMeta, CoreState, WorkspaceTab, layout_leaves};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;
use window_modes::{QuakeWindowController, SystemTrayController};
use workspace_persistence::{
    RestoredPaneSpec, capture_closed_tab_entry, capture_normal_window_size,
    capture_window_snapshot, persisted_bounds_from_window, push_closed_tab_history,
    resolve_cli_initial_cwd, resolve_startup_window_size, restore_workspace_tab, unix_epoch_ms,
};

/// Thread-safe Core implementation of [`TerminalSessionInspector`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.search` and `pawsh.minimap` inspect live
/// terminal engines without coupling `pawsh-plugin-api` or plugins to `pawsh-term`.
struct WorkbenchSessionInspector {
    workers: Arc<RwLock<HashMap<SessionId, SessionWorkerHandle>>>,
    active_highlighter: Arc<RwLock<Option<Arc<dyn RowHighlighter>>>>,
}

impl TerminalSessionInspector for WorkbenchSessionInspector {
    fn scroll_metrics(&self, session_id: SessionId) -> Option<SessionScrollMetrics> {
        let handle = self.workers.read().get(&session_id)?.clone();
        Some(handle.scroll_metrics())
    }

    fn sample_minimap(
        &self,
        session_id: SessionId,
        max_buckets: usize,
    ) -> Option<Arc<MinimapSnapshot>> {
        let handle = self.workers.read().get(&session_id)?.clone();
        let highlighter = self.active_highlighter.read().clone();
        Some(handle.sample_minimap_with_highlighter(max_buckets, highlighter.as_deref()))
    }

    fn search_session(
        &self,
        session_id: SessionId,
        query: &SearchQuery,
        cancel: Arc<AtomicU64>,
        cancel_seq: u64,
    ) -> Option<SearchMatchSnapshot> {
        let handle = self.workers.read().get(&session_id)?.clone();
        handle.search_session(query, &cancel, cancel_seq)
    }

    fn clear_search_cache(&self, session_id: SessionId) {
        let handle = self.workers.read().get(&session_id).cloned();
        if let Some(handle) = handle {
            handle.clear_search_cache();
        }
    }
}

/// Lazily serialized config snapshot backing [`WorkbenchSettingsSnapshotProvider`] so startup
/// and routine local saves pay zero `AppConfig -> toml::Table` serialization cost when cloud sync
/// is inactive.
struct LazySettingsSnapshot {
    revision: u64,
    config: AppConfig,
    cached_table: Option<toml::Table>,
}

impl LazySettingsSnapshot {
    fn new(config: AppConfig) -> Self {
        Self {
            revision: 0,
            config,
            cached_table: None,
        }
    }

    fn update_lazy(&mut self, config: AppConfig) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.config = config;
        self.cached_table = None;
        self.revision
    }

    fn update_with_table(&mut self, config: AppConfig, table: toml::Table) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.config = config;
        self.cached_table = Some(table);
        self.revision
    }
}

/// Thread-safe Core implementation of [`SettingsSnapshotProvider`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.cloud_sync` reads current serialized settings
/// from background Tokio tasks without blocking GPUI or coupling `pawsh-plugin-api` to `pawsh-config`.
struct WorkbenchSettingsSnapshotProvider {
    snapshot: Arc<RwLock<LazySettingsSnapshot>>,
    config_root: PathBuf,
}

impl SettingsSnapshotProvider for WorkbenchSettingsSnapshotProvider {
    fn current_config_table(&self) -> (u64, toml::Table) {
        {
            let guard = self.snapshot.read();
            if let Some(ref table) = guard.cached_table {
                return (guard.revision, table.clone());
            }
        }
        let mut guard = self.snapshot.write();
        let rev = guard.revision;
        if let Some(ref table) = guard.cached_table {
            return (rev, table.clone());
        }
        let table = config_to_toml_table(&guard.config);
        guard.cached_table = Some(table.clone());
        (rev, table)
    }

    fn config_root(&self) -> PathBuf {
        self.config_root.clone()
    }
}

/// Thread-safe Core implementation of [`KeybindingsSnapshotProvider`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.shortcuts_hud` and command palettes
/// reflect live user `[keybindings]` overrides and conflict badges.
struct WorkbenchKeybindingsSnapshotProvider {
    snapshot: Arc<RwLock<(KeybindingsConfig, Vec<KeybindingConflict>)>>,
}

impl KeybindingsSnapshotProvider for WorkbenchKeybindingsSnapshotProvider {
    fn current_overrides(&self) -> KeybindingsConfig {
        self.snapshot.read().0.clone()
    }

    fn active_conflicts(&self) -> Vec<KeybindingConflict> {
        self.snapshot.read().1.clone()
    }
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

fn config_to_toml_table(config: &AppConfig) -> toml::Table {
    match toml::Value::try_from(config.clamped()) {
        Ok(toml::Value::Table(tbl)) => tbl,
        _ => toml::Table::new(),
    }
}

fn hash_toml_value(value: &toml::Value, hasher: &mut FxHasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        toml::Value::String(s) => s.hash(hasher),
        toml::Value::Integer(i) => i.hash(hasher),
        toml::Value::Float(f) => f.to_bits().hash(hasher),
        toml::Value::Boolean(b) => b.hash(hasher),
        toml::Value::Datetime(dt) => dt.to_string().hash(hasher),
        toml::Value::Array(items) => {
            items.len().hash(hasher);
            for item in items {
                hash_toml_value(item, hasher);
            }
        }
        toml::Value::Table(tbl) => {
            tbl.len().hash(hasher);
            for (k, v) in tbl {
                k.hash(hasher);
                hash_toml_value(v, hasher);
            }
        }
    }
}

/// Computes a deterministic hash over sync-relevant `config.toml` sections (excluding machine-local
/// `[logging]`, `[update]`, and `[plugins.settings."pawsh.cloud_sync"]`) so cloud-sync metadata
/// updates and updater timestamp writes never trigger recursive auto-sync loops.
///
/// Walks the existing `toml::Table` directly without cloning or re-serializing to a TOML string.
fn sync_relevant_config_hash(table: &toml::Table) -> u64 {
    let mut hasher = FxHasher::default();
    for (k, v) in table {
        if k == "logging" || k == "update" {
            continue;
        }
        k.hash(&mut hasher);
        if k == "window"
            && let Some(win_tbl) = v.as_table()
        {
            0x7769_6e64_u32.hash(&mut hasher);
            for (wk, wv) in win_tbl {
                if matches!(
                    wk.as_str(),
                    "remembered_width" | "remembered_height" | "remembered_maximized"
                ) {
                    continue;
                }
                wk.hash(&mut hasher);
                hash_toml_value(wv, &mut hasher);
            }
        } else if k == "plugins"
            && let Some(plugins_tbl) = v.as_table()
        {
            0x706c_7567_u32.hash(&mut hasher);
            for (pk, pv) in plugins_tbl {
                pk.hash(&mut hasher);
                if (pk == "settings" || pk == "enabled")
                    && let Some(sub) = pv.as_table()
                {
                    0x7375_6231_u32.hash(&mut hasher);
                    for (sk, sv) in sub {
                        if sk == "pawsh.cloud_sync" {
                            continue;
                        }
                        sk.hash(&mut hasher);
                        hash_toml_value(sv, &mut hasher);
                    }
                } else {
                    hash_toml_value(pv, &mut hasher);
                }
            }
        } else {
            hash_toml_value(v, &mut hasher);
        }
    }
    hasher.finish()
}

fn hash_connection_state(state: &ConnectionState, hasher: &mut FxHasher) {
    std::mem::discriminant(state).hash(hasher);
    match state {
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Connected => {}
        ConnectionState::Reconnecting { attempt } => attempt.hash(hasher),
        ConnectionState::Disconnected { reason } => reason.hash(hasher),
        ConnectionState::Failed { error } => error.hash(hasher),
    }
}

fn hash_json_value(value: &serde_json::Value, hasher: &mut FxHasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        serde_json::Value::Null => {}
        serde_json::Value::Bool(b) => b.hash(hasher),
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                0u8.hash(hasher);
                u.hash(hasher);
            } else if let Some(i) = n.as_i64() {
                1u8.hash(hasher);
                i.hash(hasher);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(hasher);
                f.to_bits().hash(hasher);
            }
        }
        serde_json::Value::String(s) => s.hash(hasher),
        serde_json::Value::Array(items) => {
            items.len().hash(hasher);
            for item in items {
                hash_json_value(item, hasher);
            }
        }
        serde_json::Value::Object(map) => {
            map.len().hash(hasher);
            for (k, v) in map {
                k.hash(hasher);
                hash_json_value(v, hasher);
            }
        }
    }
}

fn hash_layout_leaves(
    node: &LayoutNode,
    sessions: &HashMap<SessionId, CoreSessionMeta>,
    hasher: &mut FxHasher,
) {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => {
            pane_id.hash(hasher);
            session_id.hash(hasher);
            if let Some(meta) = sessions.get(session_id) {
                1u8.hash(hasher);
                meta.title.hash(hasher);
                meta.running_command.hash(hasher);
                hash_connection_state(&meta.connection_state, hasher);
                meta.size.cols.hash(hasher);
                meta.size.rows.hash(hasher);
                meta.target.transport_id.hash(hasher);
                meta.target.icon_path.hash(hasher);
                meta.target.color_tag.hash(hasher);
                meta.target.subtitle.hash(hasher);
            } else {
                0u8.hash(hasher);
            }
        }
        LayoutNode::Split { first, second, .. } => {
            hash_layout_leaves(first, sessions, hasher);
            hash_layout_leaves(second, sessions, hasher);
        }
    }
}

fn compute_active_session_fingerprint(state: &CoreState) -> u64 {
    let mut hasher = FxHasher::default();
    state.active_tab.hash(&mut hasher);
    state
        .config
        .terminal
        .show_running_command_in_title
        .hash(&mut hasher);
    if let Some(meta) = state.active_session_meta() {
        1u8.hash(&mut hasher);
        meta.id.hash(&mut hasher);
        meta.title.hash(&mut hasher);
        meta.running_command.hash(&mut hasher);
        hash_connection_state(&meta.connection_state, &mut hasher);
        meta.size.cols.hash(&mut hasher);
        meta.size.rows.hash(&mut hasher);
        meta.size.cell_width_px.hash(&mut hasher);
        meta.size.cell_height_px.hash(&mut hasher);
        meta.target.transport_id.hash(&mut hasher);
        meta.target.label.hash(&mut hasher);
        meta.target.subtitle.hash(&mut hasher);
        meta.target.icon_path.hash(&mut hasher);
        meta.target.color_tag.hash(&mut hasher);
        meta.target.env_tag.hash(&mut hasher);
        hash_json_value(&meta.target.payload, &mut hasher);
    } else {
        0u8.hash(&mut hasher);
    }
    hasher.finish()
}

fn compute_workspace_summaries_fingerprint(state: &CoreState) -> u64 {
    let mut hasher = FxHasher::default();
    state.active_tab.hash(&mut hasher);
    state
        .config
        .terminal
        .show_running_command_in_title
        .hash(&mut hasher);
    state.tabs.len().hash(&mut hasher);
    for tab in &state.tabs {
        tab.id.hash(&mut hasher);
        tab.title.hash(&mut hasher);
        tab.custom_title.hash(&mut hasher);
        tab.custom_color.hash(&mut hasher);
        tab.focused_pane.hash(&mut hasher);
        if let Some(pv) = &tab.plugin_view {
            1u8.hash(&mut hasher);
            pv.plugin_id.hash(&mut hasher);
            pv.icon_path.hash(&mut hasher);
            pv.bound_session.hash(&mut hasher);
            if let Some(sid) = pv.bound_session
                && let Some(meta) = state.sessions.get(&sid)
            {
                hash_connection_state(&meta.connection_state, &mut hasher);
            }
        } else {
            0u8.hash(&mut hasher);
            tab.layout.pane_count().hash(&mut hasher);
            hash_layout_leaves(&tab.layout, &state.sessions, &mut hasher);
        }
    }
    hasher.finish()
}

/// Snapshot payload kept mounted inside [`PawshWorkbench::notice_slot`] while a session
/// notice toast animates in and smoothly exits.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NoticeToastItem {
    seq: u64,
    message: String,
    level: NoticeLevel,
}

fn resolve_titlebar_update_badge(
    update_snap: &crate::updater::UpdateSnapshot,
    update_settings: &pawsh_config::UpdateSettings,
) -> Option<titlebar::TitlebarUpdateBadge> {
    if !update_snap.is_auto_updater_enabled() {
        return None;
    }
    match &update_snap.status {
        UpdateStatus::Available(rel) if !update_settings.is_version_skipped(&rel.version) => {
            Some(titlebar::TitlebarUpdateBadge {
                label: format!("v{}", rel.version),
                ready_to_install: false,
                downloading: false,
            })
        }
        UpdateStatus::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let pct = total_bytes.filter(|&t| t > 0).map_or(0, |t| {
                let clamped = u128::from((*downloaded_bytes).min(t));
                let denom = u128::from(t);
                u32::try_from((clamped * 100 + denom / 2) / denom).unwrap_or(100)
            });
            Some(titlebar::TitlebarUpdateBadge {
                label: format!("{pct}%"),
                ready_to_install: false,
                downloading: true,
            })
        }
        UpdateStatus::ReadyToInstall(prep) => Some(titlebar::TitlebarUpdateBadge {
            label: format!("v{}", prep.release.version),
            ready_to_install: true,
            downloading: false,
        }),
        _ => None,
    }
}

/// Resolves the runtime [`MotionPolicy`] from active UI plugins, live OS reduced-motion state,
/// and Core's `[ui].reduce_motion` accessibility fallback override.
///
/// - Core `Some(true)` forces [`MotionPolicy::instant()`] regardless of plugin settings.
/// - Core `Some(false)` ignores the OS reduced-motion flag when querying plugins (while still
///   respecting explicit plugin `Off` / `AlwaysReduce` or pure Core `--no-default-features`).
/// - Core `None` forwards `os_reduce_motion` directly to `ui_extensions.resolve_motion_policy_for`.
#[must_use]
pub fn resolve_workbench_motion_policy(
    ui_extensions: &UiExtensionRegistry,
    os_reduce_motion: bool,
    config_reduce_motion: Option<bool>,
) -> MotionPolicy {
    if config_reduce_motion == Some(true) {
        return MotionPolicy::instant();
    }
    let effective_os_reduce = match config_reduce_motion {
        Some(false) => false,
        Some(true) => true,
        None => os_reduce_motion,
    };
    ui_extensions.resolve_motion_policy_for(effective_os_reduce)
}

/// Resolves Core's plugin-free [`TerminalVisualEffects`] from `pawsh.window_effects`'s
/// [`WindowEffectsDescriptorHandle`] in [`ServiceRegistry`] (zero overhead when absent or inactive).
#[cfg(feature = "plugin-window-effects")]
pub(super) fn resolve_visual_effects_from_host(plugin_host: &PluginHost) -> TerminalVisualEffects {
    use crate::terminal_pane::effects::{
        ShaderEffectsSpec, ShaderPresetKind, WallpaperEffectsSpec, WallpaperFitMode,
    };
    use pawsh_plugin_window_effects::{
        BackgroundFitMode, VisualShaderPreset, WindowEffectsDescriptorHandle,
    };

    let Some(handle) = plugin_host
        .services()
        .get::<WindowEffectsDescriptorHandle>()
    else {
        return TerminalVisualEffects::default();
    };
    let desc = handle.snapshot();
    if !desc.active {
        return TerminalVisualEffects::default();
    }

    let wallpaper = if desc.background.enabled
        && desc.background.file_exists
        && let Some(path) = desc.background.path
    {
        let fit = match desc.background.fit {
            BackgroundFitMode::Cover => WallpaperFitMode::Cover,
            BackgroundFitMode::Contain => WallpaperFitMode::Contain,
            BackgroundFitMode::Fill => WallpaperFitMode::Fill,
            BackgroundFitMode::Tile => WallpaperFitMode::Tile,
            BackgroundFitMode::Center => WallpaperFitMode::Center,
        };
        Some(WallpaperEffectsSpec {
            path,
            fit,
            opacity: desc.background.opacity,
            blur_radius: desc.background.blur_radius,
            tint_rgb: desc.background.tint_rgb,
            tint_opacity: desc.background.tint_opacity,
        })
    } else {
        None
    };

    let shader = if desc.shader.enabled {
        let preset = match desc.shader.preset {
            VisualShaderPreset::None => ShaderPresetKind::None,
            VisualShaderPreset::SubtleCrt => ShaderPresetKind::SubtleCrt,
            VisualShaderPreset::SoftBloom => ShaderPresetKind::SoftBloom,
            VisualShaderPreset::CursorTrail => ShaderPresetKind::CursorTrail,
        };
        Some(ShaderEffectsSpec {
            preset,
            intensity: desc.shader.intensity,
            scanline_opacity: desc.shader.scanline_opacity,
            vignette_strength: desc.shader.vignette_strength,
            bloom_radius_px: desc.shader.bloom_radius_px,
            bloom_strength: desc.shader.bloom_strength,
            cursor_trail_decay_ms: desc.shader.cursor_trail_decay_ms,
            cursor_trail_opacity: desc.shader.cursor_trail_opacity,
        })
    } else {
        None
    };

    TerminalVisualEffects { wallpaper, shader }
}

#[cfg(not(feature = "plugin-window-effects"))]
pub(super) fn resolve_visual_effects_from_host(_plugin_host: &PluginHost) -> TerminalVisualEffects {
    TerminalVisualEffects::default()
}

/// Combines built-in `pawsh.highlighter` with active external WASM/Lua plugin highlight rules.
///
/// Only allocated when BOTH highlighters are active; when `<config_dir>/plugins/external/` has
/// no enabled highlight rules, returns the built-in highlighter directly with zero overhead!
#[cfg(feature = "external-plugins")]
struct CompositeRowHighlighter {
    primary: Arc<dyn RowHighlighter>,
    secondary: Arc<dyn RowHighlighter>,
}

#[cfg(feature = "external-plugins")]
impl RowHighlighter for CompositeRowHighlighter {
    fn revision(&self) -> u64 {
        self.primary
            .revision()
            .wrapping_add(self.secondary.revision().rotate_left(17))
    }

    fn is_enabled(&self) -> bool {
        self.primary.is_enabled() || self.secondary.is_enabled()
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        if self.primary.is_enabled() {
            self.primary.highlight_row(row_text, col_map, out);
        }
        if self.secondary.is_enabled() {
            self.secondary.highlight_row(row_text, col_map, out);
        }
    }
}

#[cfg(feature = "external-plugins")]
fn resolve_effective_row_highlighter(
    ui_extensions: &UiExtensionRegistry,
    plugin_host: &PluginHost,
) -> Option<Arc<dyn RowHighlighter>> {
    let builtin = ui_extensions.provide_row_highlighter();
    let external = plugin_host
        .services()
        .get::<pawsh_plugin_runtime::ExternalPluginHost>()
        .map(|h| h.row_highlighter())
        .filter(|hl| hl.is_enabled());

    match (builtin, external) {
        (Some(a), Some(b)) => Some(Arc::new(CompositeRowHighlighter {
            primary: a,
            secondary: b,
        })),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[cfg(not(feature = "external-plugins"))]
fn resolve_effective_row_highlighter(
    ui_extensions: &UiExtensionRegistry,
    _plugin_host: &PluginHost,
) -> Option<Arc<dyn RowHighlighter>> {
    let _ = HighlightSpan::new;
    ui_extensions.provide_row_highlighter()
}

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
    pub settings_motion: PresenceController,
    pub settings_page_transition: PageTransitionController<String>,
    pub(super) close_confirm_open: bool,
    close_confirm_intent: CloseConfirmIntent,
    close_confirm_remember: bool,
    close_confirm_motion: PresenceController,
    pub(super) command_guard_pending: Option<PendingCommandGuard>,
    command_guard_motion: PresenceController,
    pub(super) command_line_tracker: SessionCommandLineTracker,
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
    last_seen_plugin_config_rev: u64,
    last_seen_config_watch_rev: u64,
    last_seen_tab_transfer_rev: u64,
    last_seen_recent_workspaces_rev: u64,
    #[cfg(feature = "external-plugins")]
    last_seen_external_plugins_rev: u64,
    pub(super) fg_cmd_poll_notify: Arc<Notify>,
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
    _update_watch_task: Option<Task<()>>,
}

impl Drop for PawshWorkbench {
    fn drop(&mut self) {
        self.window_alive.store(false, Ordering::Release);
        self.flush_remembered_window_size_sync(None);
        self.flush_recent_workspaces_sync();
        self.observer_bridge.detach_all();
        self.workspace_hub.unregister_window(self.state.window_id);
        self.session_workers_map.write().clear();
        self.search_overlay_store.clear();
    }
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
            sessions,
            mut control_rx,
            workspace_hub,
            log_runtime,
            updater,
            initial_shared_rev,
            initial_locale_rev,
            initial_appearance_rev,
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
                shared.revision,
                shared.locale_revision,
                shared.appearance_revision,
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
            (
                mgr,
                rx,
                Arc::new(WorkspaceHubState::new()),
                LogRuntime::noop(log_dir, config.logging.enabled),
                fallback_updater,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            )
        };
        #[cfg(feature = "external-plugins")]
        let initial_external_plugins_rev = cx
            .try_global::<AppSharedContext>()
            .map_or(0, |shared| shared.external_plugins_revision);

        // Ensure core runtime services (`AsyncRuntimeService`, `Arc<dyn WorkspaceHub>`,
        // `SearchOverlayStore`, `Arc<dyn TerminalSessionInspector>`,
        // `Arc<dyn SettingsSnapshotProvider>`, `Arc<dyn KeybindingsSnapshotProvider>`)
        // are registered BEFORE activating plugins.
        let search_overlay_store = Arc::new(SearchOverlayStore::new());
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
            services.register_core(Arc::clone(&search_overlay_store));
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
        let initial_appearance_ev = HostEvent::SystemAppearanceChanged { tone: system_tone };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_appearance_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_appearance_ev, window, cx));
        let initial_accent_ev = HostEvent::SystemAccentChanged {
            accent: system_accent,
        };
        startup_actions.extend(plugin_host.dispatch_host_event(&initial_accent_ev));
        startup_actions.extend(ui_extensions.handle_event(&initial_accent_ev, window, cx));

        let initial_ui_scale = config.ui.resolved_ui_scale();
        window.set_rem_size(px(pawsh_ui::BASE_UI_REM_PX * initial_ui_scale));
        let theme = Arc::new(
            ui_extensions
                .resolve_appearance_for(system_tone, system_accent)
                .with_ui_scale(initial_ui_scale),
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
            theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            theme.window_bg,
            window,
            cx,
        );
        let active_highlighter = resolve_effective_row_highlighter(&ui_extensions, &plugin_host);
        highlighter_mirror.write().clone_from(&active_highlighter);
        ui_extensions.apply_window_surface(window, theme.palette.is_light);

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
                let local_profiles = pawsh_term::cached_local_profiles()
                    .unwrap_or_else(pawsh_term::discover_local_profiles_fast);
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
            if this.system_tone != next_tone {
                let mut follow = VecDeque::new();
                this.system_tone = next_tone;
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
            this.appearance_probe_task = Some(cx.spawn(async move |weak, cx| {
                let (next_reduce, next_accent) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            refresh_os_reduce_motion_cache(),
                            refresh_system_accent_cache(),
                        )
                    })
                    .await;
                let _ = win_h.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        wb.apply_os_probe_updates(next_reduce, next_accent, window, cx);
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
                let should_hide_quake = this.quake_controller.visor_active
                    && this.state.config.window.quake.enabled
                    && this.state.config.window.quake.hide_on_blur
                    && !this.quake_controller.keep_open_pinned
                    && this.quake_controller.visible
                    && !this.state.settings_open
                    && this.state.active_overlay.is_none()
                    && this.state.active_popover.is_none()
                    && !this.close_confirm_open
                    && this.command_guard_pending.is_none()
                    && !this.quake_controller.is_within_show_grace(Instant::now())
                    && window_modes::is_native_window_blurred_to_external_app(window);
                if should_hide_quake {
                    this.quake_controller.visible = false;
                    this.apply_quake_layout(window, false, cx);
                }
                for pane in this.pane_views.values() {
                    pane.update(cx, |p, cx| p.set_window_active(false, cx));
                }
                for pane in this.desktop_pane_views.values() {
                    pane.update(cx, |p, cx| p.set_window_active(false, cx));
                }
                if !cx.has_active_drag() && this.active_tab_drag.is_some() {
                    this.cancel_active_tab_drag(cx);
                }
                if this.ui_extensions.has_modifier_observers() {
                    let actions = this.ui_extensions.dispatch_modifier_gesture_cancel(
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
            for pane in this.pane_views.values() {
                pane.update(cx, |p, cx| p.set_window_active(true, cx));
            }
            for pane in this.desktop_pane_views.values() {
                pane.update(cx, |p, cx| p.set_window_active(true, cx));
            }
            if this.quake_controller.visor_active && !this.quake_controller.visible {
                this.quake_controller.mark_shown(Instant::now());
            }
            if this.system_tray.in_tray {
                this.system_tray.restore_from_tray(window);
            }
            if this.refresh_a11y_active_hint() {
                this.sync_active_terminal_a11y(cx);
            }
            let win_h = activation_win_handle;
            this.focus_probe_task = Some(cx.spawn(async move |weak, cx| {
                let (next_reduce, next_accent) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            refresh_os_reduce_motion_cache(),
                            refresh_system_accent_cache(),
                        )
                    })
                    .await;
                let _ = win_h.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |wb, cx| {
                        wb.apply_os_probe_updates(next_reduce, next_accent, window, cx);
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
            this.last_window_bounds = window.bounds();
            this.last_viewport_size = window.viewport_size();
            this.native_hwnd = window_drag::resolve_window_native_hwnd(window);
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
                    shared_system_accent,
                    shared_configs,
                ) = {
                    let shared = cx.global::<AppSharedContext>();
                    let appearance_changed =
                        shared.appearance_revision != this.last_seen_appearance_rev;
                    let plugin_cfg_changed =
                        shared.plugin_config_revision != this.last_seen_plugin_config_rev;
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
                        != this.last_seen_config_watch_rev)
                        .then(|| shared.last_config_watch_event.clone())
                        .flatten();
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
                        shared.shared_system_accent,
                        configs,
                    )
                };
                let mut should_notify = false;
                if shared_rev != this.last_seen_shared_rev {
                    this.last_seen_shared_rev = shared_rev;
                    should_notify = true;
                }
                if locale_rev != this.last_seen_locale_rev {
                    this.last_seen_locale_rev = locale_rev;
                    this.refresh_i18n_snapshot();
                    this.ui_extensions.refresh_settings_tabs();
                    let active_locale = this.cached_i18n.locale();
                    this.a11y.set_locale(active_locale);
                    this.sync_root_a11y_focus_scope();
                    let _ = this
                        .plugin_host
                        .dispatch_host_event(&HostEvent::LocaleChanged(active_locale));
                    should_notify = true;
                }
                if appearance_rev != this.last_seen_appearance_rev {
                    this.last_seen_appearance_rev = appearance_rev;
                    this.last_seen_plugin_config_rev = plugin_config_rev;
                    this.apply_cross_window_appearance_sync(
                        shared_motion,
                        shared_ui_reduce,
                        shared_ui_scale,
                        shared_system_accent,
                        shared_configs,
                        cx,
                    );
                    should_notify = true;
                } else if plugin_config_rev != this.last_seen_plugin_config_rev {
                    this.last_seen_plugin_config_rev = plugin_config_rev;
                    for (pid, cfg) in shared_configs {
                        this.state.config.plugins.set_raw(&pid, cfg.clone());
                        this.plugin_host
                            .notify_config_changed(&PluginId::new(pid), &cfg);
                    }
                    should_notify = true;
                }
                if config_watch_rev != this.last_seen_config_watch_rev {
                    this.last_seen_config_watch_rev = config_watch_rev;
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
                if tab_transfer_rev != this.last_seen_tab_transfer_rev {
                    this.last_seen_tab_transfer_rev = tab_transfer_rev;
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
                if recent_workspaces_rev != this.last_seen_recent_workspaces_rev {
                    this.last_seen_recent_workspaces_rev = recent_workspaces_rev;
                    if let Some(shared_recent) = this.workspace_hub.recent_workspaces() {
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
                    if ext_rev != this.last_seen_external_plugins_rev {
                        this.last_seen_external_plugins_rev = ext_rev;
                        if let Some(host) = ext_host {
                            host.sync_into_command_registry(this.plugin_host.commands_mut());
                            this.resync_keybindings(cx);
                            this.refresh_highlighter(cx);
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

        let update_watch_task = updater.is_enabled().then(|| {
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
                                if let Some(ts) = wb.updater.take_pending_last_checked() {
                                    wb.state.config.update.last_checked_epoch_secs = Some(ts);
                                    wb.schedule_debounced_save(cx);
                                }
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

        // Batched 1s foreground-process fallback poller for local shells without OSC 133:
        // sleeps with zero wakeups on `fg_cmd_poll_notify` when no eligible local session exists,
        // and samples all eligible tabs in a single OS process snapshot via `poll_foreground_process_names`.
        let fg_cmd_poll_notify = Arc::new(Notify::new());
        let fg_cmd_poll_notify_loop = Arc::clone(&fg_cmd_poll_notify);
        let fg_window_handle = window.window_handle();
        let fg_cmd_poll_task = cx.spawn(async move |this, cx| {
            loop {
                let mut woken = std::pin::pin!(fg_cmd_poll_notify_loop.notified());
                woken.as_mut().enable();

                let has_targets: Option<bool> = this
                    .update(cx, |wb, _| {
                        wb.should_poll_foreground_process()
                            && wb.state.has_non_osc133_live_local_session()
                    })
                    .ok();
                match has_targets {
                    None => break,
                    Some(false) => {
                        woken.await;
                        continue;
                    }
                    Some(true) => {}
                }

                cx.background_executor().timer(Duration::from_secs(1)).await;
                let targets: Option<Vec<(SessionId, SessionWorkerHandle)>> = this
                    .update(cx, |wb, _| {
                        if !wb.should_poll_foreground_process()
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
                            .filter_map(|(&sid, _)| wb.sessions.get(sid).cloned().map(|w| (sid, w)))
                            .collect()
                    })
                    .ok();
                let Some(targets) = targets else {
                    break;
                };
                if targets.is_empty() {
                    continue;
                }
                let sampled: Vec<(SessionId, Option<String>)> = cx
                    .background_executor()
                    .spawn(async move {
                        let refs: Vec<&SessionWorkerHandle> =
                            targets.iter().map(|(_, w)| w).collect();
                        let names = pawsh_term::poll_foreground_process_names(&refs);
                        targets
                            .into_iter()
                            .zip(names)
                            .map(|((sid, _), name)| (sid, name))
                            .collect()
                    })
                    .await;
                let still_alive = fg_window_handle
                    .update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            let mut changed = false;
                            let mut cmd_events: Vec<(SessionId, Option<String>)> = Vec::new();
                            for (sid, cmd) in sampled {
                                if wb
                                    .state
                                    .set_session_running_command(sid, cmd.as_deref(), false)
                                {
                                    changed = true;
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
                            if !cmd_events.is_empty() {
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
                                if !follow.is_empty() {
                                    wb.dispatch_host_actions(follow.into(), window, cx);
                                }
                            }
                            if changed {
                                wb.sync_window_title(window);
                                cx.notify();
                            }
                        });
                    })
                    .is_ok();
                if !still_alive {
                    break;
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

        let mut wb = Self {
            state,
            sessions,
            plugin_host,
            ui_extensions,
            pane_views: HashMap::new(),
            desktop_pane_views: HashMap::new(),
            theme,
            motion,
            os_reduce_motion,
            system_tone,
            system_accent,
            settings_motion,
            settings_page_transition,
            close_confirm_open: false,
            close_confirm_intent: CloseConfirmIntent::CloseWindow,
            close_confirm_remember: false,
            close_confirm_motion,
            command_guard_pending: None,
            command_guard_motion,
            command_line_tracker: SessionCommandLineTracker::new(),
            quake_controller,
            window_alive,
            system_tray,
            last_window_bounds: initial_window_bounds,
            last_viewport_size: initial_viewport_size,
            last_normal_window_size: initial_startup_size,
            native_hwnd: initial_native_hwnd,
            core_tab_drag_indicator: None,
            active_tab_drag: None,
            force_closing: false,
            ephemeral_exec_window,
            auto_close_sessions: initial_auto_close_sessions,
            popover_slot,
            overlay_slot,
            notice_slot,
            notice_seq: 0,
            initial_reveal_duration,
            focus_handle,
            a11y,
            a11y_window_attached: false,
            a11y_active_hint,
            ime_marked_text: String::new(),
            ime_marked_selected_utf16: 0..0,
            workspace_hub,
            log_runtime,
            updater,
            search_overlay_store,
            session_workers_map,
            settings_snapshot_mirror,
            keybindings_snapshot_mirror,
            cached_keybinding_conflicts,
            last_sync_config_hash: None,
            last_sync_baseline_config,
            suppress_config_saved_event: false,
            active_highlighter,
            highlighter_mirror,
            visual_effects: initial_visual_effects,
            observer_bridge,
            observer_line_queue,
            backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
            cached_i18n,
            cached_i18n_rev,
            last_drawer_animating: false,
            last_has_interactive_overlay: false,
            cached_workspace_summaries_key: None,
            cached_tab_summaries: Vec::new(),
            cached_all_sessions: Vec::new(),
            cached_active_session_key: None,
            cached_active_session: None,
            cached_plugin_descriptors: active_descriptors,
            last_seen_shared_rev: initial_shared_rev,
            last_seen_locale_rev: initial_locale_rev,
            last_seen_appearance_rev: initial_appearance_rev,
            last_seen_plugin_config_rev: initial_plugin_config_rev,
            last_seen_config_watch_rev: initial_config_watch_rev,
            last_seen_tab_transfer_rev: initial_tab_transfer_rev,
            last_seen_recent_workspaces_rev: initial_recent_workspaces_rev,
            #[cfg(feature = "external-plugins")]
            last_seen_external_plugins_rev: initial_external_plugins_rev,
            fg_cmd_poll_notify,
            save_debounce_task: None,
            window_size_save_task: None,
            window_size_dirty: false,
            workspace_save_task: None,
            recent_workspaces_save_task: None,
            recent_workspaces_dirty: false,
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
            _update_watch_task: update_watch_task,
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

        if let Some(ref cli_dir) = resolved_cli_cwd {
            wb.record_recent_workspace_folder(cli_dir, cx);
        }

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
                        .plugin_host
                        .services()
                        .get::<Arc<dyn TabOrganizationProvider>>()
                {
                    provider.apply_adopted_tab_metadata(tab_org_meta);
                }
                wb.sync_all_session_watermarks(cx);
                wb.sync_workspace_hub();
                wb.sync_all_pane_focus_and_visibility(cx);
                wb.sync_window_title(window);
                wb.focus_handle.focus(window, cx);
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

        // Apply any actions emitted during plugin startup or CLI flag dispatch.
        if !startup_actions.is_empty() {
            wb.dispatch_host_actions(startup_actions, window, cx);
        }

        // Apply configured initial window modes (`always_on_top`, Quake visor).
        if wb.state.always_on_top {
            window_modes::apply_always_on_top(window, true, &wb.window_alive, cx);
        }
        if should_own_quake_visor {
            wb.quake_controller.saved_normal_bounds = Some(persisted_bounds_from_window(window));
            wb.sync_quake_global_hotkey(window, cx);
            wb.quake_controller.mark_shown(Instant::now());
            wb.apply_quake_layout(window, true, cx);
        }

        // Optional `--cmd` startup shell command (skip when `-e`/`--execute` ran directly).
        if !wb.ephemeral_exec_window
            && let Some(cmd) = cli_opts.initial_command
            && let Some(target_sid) = primary_cmd_session
        {
            let cmd_bytes = format!("{cmd}\r").into_bytes();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(220))
                    .await;
                let _ = this.update(cx, |wb, _cx| {
                    wb.sessions.write_bytes(target_sid, cmd_bytes);
                });
            })
            .detach();
        }

        // Kick off cached full local profile discovery (vswhere + wsl) off the UI thread.
        wb.discover_local_profiles_in_background(false, cx);
        if wb.should_poll_foreground_process() && wb.state.has_non_osc133_live_local_session() {
            wb.fg_cmd_poll_notify.notify_one();
        }
        tracing::info!(
            window_id = %wb.state.window_id,
            tabs = wb.state.tabs.len(),
            active_plugins = wb.plugin_host.active_count(),
            locale = ?initial_locale,
            theme = %wb.theme.palette.id,
            "workbench window initialized"
        );
        wb.sync_window_title(window);
        wb.sync_root_a11y_focus_scope();
        if wb.state.settings_open {
            a11y::push_settings_modal_scope(&mut wb.a11y, wb.cached_i18n.locale());
        }
        if wb.state.config.workspace.restore_workspace {
            wb.schedule_workspace_state_save(window, cx);
        }

        wb
    }

    fn discover_local_profiles_in_background(
        &mut self,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let rt_handle = self.sessions.runtime().handle().clone();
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
                if wb.state.local_profiles != catalog {
                    wb.state.local_profiles = catalog;
                    sync_local_profile_commands(
                        wb.plugin_host.commands_mut(),
                        &wb.state.local_profiles.profiles,
                    );
                    cx.notify();
                }
            });
        });
        self.profile_refresh_task = Some(task);
    }

    /// Re-scans local terminal profiles (including `vswhere.exe` and `wsl.exe` on Windows)
    /// on a background thread and updates Core state + dynamic Command Palette entries.
    pub fn refresh_local_profiles_async(&mut self, cx: &mut Context<Self>) {
        self.discover_local_profiles_in_background(true, cx);
    }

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
                a11y::push_paste_confirm_modal_scope(&mut self.a11y, global_i18n().locale());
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
    pub(super) fn should_poll_foreground_process(&self) -> bool {
        self.state.config.terminal.show_running_command_in_title
            || self
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_INTELLISENSE)
            || self.ui_extensions.has_env_isolation()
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
        self.a11y.set_locale(resolved);
        self.sync_root_a11y_focus_scope();
        self.ui_extensions.refresh_settings_tabs();
        if broadcast_to_window {
            self.broadcast_host_event(&HostEvent::LocaleChanged(resolved), queue, window, cx);
        }
    }

    /// Applies updated OS reduced-motion and system-accent probe results gathered off the UI thread.
    fn apply_os_probe_updates(
        &mut self,
        next_reduce: bool,
        next_accent: Option<RgbColor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reduce_changed = self.os_reduce_motion != next_reduce;
        let accent_changed = self.system_accent != next_accent;
        if !reduce_changed && !accent_changed {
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
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_appearance_revision(cx);
    }

    /// Computes the effective chrome layout overrides for this window (defaults for normal
    /// windows; active Quake overrides when `quake_controller.visor_active` is `true`).
    pub(crate) fn current_chrome_layout(&self) -> pawsh_ui::ChromeLayoutState {
        pawsh_ui::ChromeLayoutState::resolve(
            self.quake_controller.visor_active,
            self.state.tabs.len(),
            self.quake_controller.keep_open_pinned,
            &self.state.config.window.quake,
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
        let ui_scale = self.state.config.ui.resolved_ui_scale();
        window.set_rem_size(px(pawsh_ui::BASE_UI_REM_PX * ui_scale));
        self.theme = Arc::new(
            self.ui_extensions
                .resolve_appearance_for(self.system_tone, self.system_accent)
                .with_ui_scale(ui_scale),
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
        self.ui_extensions
            .apply_window_surface(window, self.theme.palette.is_light);
        pawsh_ui::sync_gpui_kit_theme(&self.theme, Some(self.motion), cx);
        pawsh_ui::sync_root_backdrop_deferred(
            self.theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            self.theme.window_bg,
            window,
            cx,
        );
        self.visual_effects = resolve_visual_effects_from_host(&self.plugin_host);
        self.push_appearance_to_all_panes(cx);
        cx.notify();
    }

    /// Re-reads wallpaper & visual shader descriptors from `pawsh.window_effects` and pushes
    /// updates to every open terminal pane (no-op when unchanged).
    pub(super) fn refresh_visual_effects(&mut self, cx: &mut Context<Self>) {
        let next = resolve_visual_effects_from_host(&self.plugin_host);
        if self.visual_effects != next {
            self.visual_effects = next.clone();
            for pane in self.pane_views.values() {
                pane.update(cx, |pane, cx| {
                    pane.set_visual_effects(next.clone(), cx);
                });
            }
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
    fn apply_cross_window_appearance_sync(
        &mut self,
        shared_motion: Option<MotionPolicy>,
        shared_ui_reduce: Option<bool>,
        shared_ui_scale: f32,
        shared_system_accent: Option<RgbColor>,
        shared_configs: Vec<(String, toml::Value)>,
        cx: &mut Context<Self>,
    ) {
        self.state.config.ui.reduce_motion = shared_ui_reduce;
        let ui_scale = pawsh_config::UiSettings::clamp_ui_scale(shared_ui_scale);
        self.state.config.ui.ui_scale = ui_scale;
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
        self.os_reduce_motion = detect_os_reduce_motion_cached();
        self.theme = Arc::new(
            self.ui_extensions
                .resolve_appearance_for(self.system_tone, self.system_accent)
                .with_ui_scale(ui_scale),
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

    /// Re-evaluates [`EnvironmentVisualStyle`] across all open panes and titlebar chrome.
    pub fn refresh_environment_styles(&mut self, cx: &mut Context<Self>) {
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                let style = self
                    .state
                    .sessions
                    .get(&sid)
                    .and_then(|m| self.resolve_env_style_for_session(sid, &m.target));
                if let Some(pane) = self.pane_views.get(&pid) {
                    pane.update(cx, |pane, cx| {
                        pane.set_env_style(style, cx);
                    });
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
        self.open_new_workbench_window_with_cwd(inherited_cwd, source_window, cx);
    }

    /// Restores the window if it is currently minimized to the OS system tray.
    pub fn restore_from_tray_if_needed(&mut self, window: &Window) {
        if self.system_tray.in_tray {
            self.system_tray.restore_from_tray(window);
        }
    }

    /// Opens an additional independent `PawshWorkbench` window optionally rooted in `initial_cwd`,
    /// cascaded relative to `source_window` when available.
    pub fn open_new_workbench_window_with_cwd(
        &mut self,
        initial_cwd: Option<PathBuf>,
        source_window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        self.open_new_workbench_window_with_target(None, initial_cwd, source_window, cx);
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

    pub fn push_appearance_to_all_panes(&mut self, cx: &mut Context<Self>) {
        let theme = Arc::clone(&self.theme);
        let motion = self.motion;
        let term = self.state.config.terminal.clone();
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let visual_effects = self.visual_effects.clone();
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.update_appearance(
                    Arc::clone(&theme),
                    motion,
                    term.clone(),
                    bold_as_bright,
                    cx,
                );
                pane.set_visual_effects(visual_effects.clone(), cx);
            });
        }
        for pane in self.desktop_pane_views.values() {
            pane.update(cx, |pane, cx| {
                pane.set_appearance(Arc::clone(&theme), motion, cx);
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

    #[allow(
        clippy::too_many_arguments,
        reason = "pane factory threads pane/session IDs, target, size, visibility flags, and GPUI context"
    )]
    fn create_and_start_pane(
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

        let theme = Arc::clone(&self.theme);
        let terminal_settings = self.state.config.terminal.clone();
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let motion = self.motion;
        let highlighter = self.active_highlighter.clone();
        let visual_effects = self.visual_effects.clone();
        let env_style = self.resolve_env_style_for_session(session_id, target);
        let tab_id = self
            .tab_id_for_pane(pane_id)
            .unwrap_or(self.state.active_tab);
        let session_watermark = self
            .ui_extensions
            .resolve_session_watermark(tab_id, session_id);
        let search_store = Arc::clone(&self.search_overlay_store);
        let search_available = self.is_search_plugin_active();
        let custom_sb_active = self.ui_extensions.has_pane_scrollbar();
        let custom_sb_inset = self.ui_extensions.pane_scrollbar_inset_px();
        let has_pane_overlays = self.ui_extensions.has_pane_overlays();
        let is_local = target.is_local();

        let on_file_hover: Option<FileHoverCallback> =
            (!is_local).then(|| Self::make_file_hover_callback(cx));

        let on_overlay_sync: Option<OverlaySyncCallback> =
            Some(Self::make_overlay_sync_callback(cx));
        let on_a11y_event: Option<A11yEventCallback> = Some(Self::make_a11y_event_callback(cx));
        let a11y_active_hint = Arc::clone(&self.a11y_active_hint);
        let window_active = window.is_window_active();
        let drawer_animating = self.last_drawer_animating;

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
            if custom_sb_active || custom_sb_inset > 0.0 {
                pane.set_custom_scrollbar(custom_sb_active, custom_sb_inset, cx);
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

        self.pane_views.insert(pane_id, pane_entity);
        self.start_session_worker(pane_id, session_id, target, initial_size, window, cx);
    }

    fn initial_desktop_viewport(window: &Window) -> DesktopSize {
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
    fn create_and_start_desktop_pane(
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
        let theme = Arc::clone(&self.theme);
        let motion = self.motion;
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

        self.desktop_pane_views.insert(pane_id, desktop_entity);
        self.start_desktop_session(pane_id, session_id, target, window, cx);
    }

    fn start_desktop_session(
        &mut self,
        pane_id: PaneId,
        session_id: SessionId,
        target: &SessionTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let frame_notify = Arc::new(Notify::new());
        let initial_viewport = Self::initial_desktop_viewport(window);
        match self.sessions.spawn_desktop_session(
            session_id,
            target,
            initial_viewport,
            &self.plugin_host,
            Arc::clone(&frame_notify),
        ) {
            Ok((session, framebuffer)) => {
                if let Some(desktop) = self.desktop_pane_views.get(&pane_id).cloned() {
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
                if let Some(desktop) = self.desktop_pane_views.get(&pane_id).cloned() {
                    desktop.update(cx, |pane, cx| pane.set_connection_state(failed, cx));
                }
                cx.notify();
            }
        }
    }

    fn start_session_worker(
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
        match self.sessions.spawn_session(
            session_id,
            target,
            initial_size,
            scrollback,
            &self.plugin_host,
            Arc::clone(&dirty_notify),
        ) {
            Ok(handle) => {
                self.session_workers_map
                    .write()
                    .insert(session_id, handle.clone());
                let hook_only = self.plugin_host.wants_line_output()
                    && !self
                        .plugin_host
                        .output_observers()
                        .has_interest(ObserverInterest::LINE);
                self.observer_bridge.set_hook_line_subscribers(hook_only);
                self.observer_bridge
                    .attach_session(session_id, Some(pane_id), &handle);
                if target.is_local() && self.should_poll_foreground_process() {
                    self.fg_cmd_poll_notify.notify_one();
                }
                if let Some(pane) = self.pane_views.get(&pane_id).cloned() {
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
                if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                    meta.connection_state = ConnectionState::Failed {
                        error: err.to_string(),
                    };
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
    fn mount_adopted_pane(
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
        let theme = Arc::clone(&self.theme);
        let terminal_settings = self.state.config.terminal.clone();
        let bold_as_bright = self.state.terminal_ui.bold_as_bright;
        let motion = self.motion;
        let highlighter = self.active_highlighter.clone();
        let visual_effects = self.visual_effects.clone();
        let env_style = self.resolve_env_style_for_session(session_id, &bundle.meta.target);
        let session_watermark = self
            .ui_extensions
            .resolve_session_watermark(tab_id, session_id);
        let search_store = Arc::clone(&self.search_overlay_store);
        let search_available = self.is_search_plugin_active();
        let custom_sb_active = self.ui_extensions.has_pane_scrollbar();
        let custom_sb_inset = self.ui_extensions.pane_scrollbar_inset_px();
        let has_pane_overlays = self.ui_extensions.has_pane_overlays();
        let is_local = bundle.meta.target.is_local();
        let initial_size = bundle.meta.size;

        let on_file_hover: Option<FileHoverCallback> =
            (!is_local).then(|| Self::make_file_hover_callback(cx));
        let on_overlay_sync: Option<OverlaySyncCallback> =
            Some(Self::make_overlay_sync_callback(cx));
        let on_a11y_event: Option<A11yEventCallback> = Some(Self::make_a11y_event_callback(cx));
        let a11y_active_hint = Arc::clone(&self.a11y_active_hint);
        let window_active = window.is_window_active();
        let drawer_animating = self.last_drawer_animating;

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
            if custom_sb_active || custom_sb_inset > 0.0 {
                pane.set_custom_scrollbar(custom_sb_active, custom_sb_inset, cx);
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

        let dirty_notify = Arc::new(Notify::new());
        let worker_for_pane = bundle.worker.clone();
        self.sessions.adopt_session(
            session_id,
            bundle.worker,
            bundle.dirty_slot,
            Arc::clone(&dirty_notify),
        );
        self.session_workers_map
            .write()
            .insert(session_id, worker_for_pane.clone());
        let hook_only = self.plugin_host.wants_line_output()
            && !self
                .plugin_host
                .output_observers()
                .has_interest(ObserverInterest::LINE);
        self.observer_bridge.set_hook_line_subscribers(hook_only);
        self.observer_bridge
            .attach_session(session_id, Some(pane_id), &worker_for_pane);
        if is_local && self.should_poll_foreground_process() {
            self.fg_cmd_poll_notify.notify_one();
        }
        pane_entity.update(cx, |pane, cx| {
            pane.bind_worker(worker_for_pane, Arc::clone(&dirty_notify), cx);
            pane.refresh_snapshot_from_worker(cx);
        });
        dirty_notify.notify_one();
        self.pane_views.insert(pane_id, pane_entity);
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
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();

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

        self.pane_views.remove(&pane_id);
        if let Some(desktop) = self.desktop_pane_views.remove(&pane_id) {
            desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
        }
        a11y::remove_pane_a11y_node(&mut self.a11y, pane_id);
        if self.state.zoomed_pane == Some(pane_id) {
            self.state.zoomed_pane = None;
        }
        if let Some(sid) = removed_session {
            tracing::info!(%pane_id, session_id = %sid, "closing pane");
            self.observer_bridge.cleanup_session(sid);
            self.session_workers_map.write().remove(&sid);
            self.search_overlay_store.remove(sid);
            self.sessions.close_session(sid);
            self.state.sessions.remove(&sid);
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
        cx.notify();
    }

    pub fn close_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.state.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };

        // Snapshot closed terminal tab into closed-tab history BEFORE removing sessions (`P0.6`).
        let tab_org = self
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
            self.observer_bridge.cleanup_session(sid);
            self.pane_views.remove(&pid);
            if let Some(desktop) = self.desktop_pane_views.remove(&pid) {
                desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
            }
            a11y::remove_pane_a11y_node(&mut self.a11y, pid);
            self.session_workers_map.write().remove(&sid);
            self.search_overlay_store.remove(sid);
            self.command_line_tracker.remove_session(sid);
            self.sessions.close_session(sid);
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
            if self.workspace_hub.window_count() > 1 {
                self.force_closing = true;
                self.system_tray.remove_tray_icon();
                self.window_alive.store(false, Ordering::Release);
                self.workspace_hub.unregister_window(self.state.window_id);
                self.workspace_hub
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
            self.state.active_tab = next_id;
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(next_id),
                &mut follow,
                window,
                cx,
            );
        }

        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.schedule_workspace_state_save(window, cx);
        cx.notify();
    }

    pub fn select_tab_by_id(&mut self, tab_id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_tab == tab_id || !self.state.tabs.iter().any(|t| t.id == tab_id) {
            return;
        }
        self.state.active_tab = tab_id;
        self.state.zoomed_pane = None;
        self.state.settings_search_ui.clear_input_focus();
        self.state.terminal_ui.clear_input_focus();
        self.state.plugins_ui.clear_input_focus();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);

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
        self.focus_handle.focus(window, cx);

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
        for tab in &mut self.state.tabs {
            if !tab.is_plugin_view() && tab.layout.session_for_pane(pane_id).is_some() {
                if self.state.active_tab != tab.id {
                    self.state.active_tab = tab.id;
                    changed = true;
                }
                if tab.focused_pane != pane_id {
                    tab.focused_pane = pane_id;
                    changed = true;
                }
                break;
            }
        }
        if changed {
            self.sync_all_pane_focus_and_visibility(cx);
            self.sync_window_title(window);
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
        let Some((target, size)) = self
            .state
            .sessions
            .get(&session_id)
            .map(|m| (m.target.clone(), m.size))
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
        tracing::info!(
            %session_id,
            %pane_id,
            transport = %target.transport_id,
            "reconnecting session"
        );

        if let Some(meta) = self.state.sessions.get_mut(&session_id) {
            meta.connection_state = if target.is_local() {
                ConnectionState::Connected
            } else {
                ConnectionState::Connecting
            };
        }

        if self.desktop_pane_views.contains_key(&pane_id)
            || self.sessions.is_desktop_session(session_id)
        {
            self.sessions.close_session(session_id);
            self.start_desktop_session(pane_id, session_id, &target, window, cx);
        } else if self
            .sessions
            .replace_transport(session_id, &target, &self.plugin_host)
            .is_err()
        {
            self.observer_bridge.detach_session(session_id);
            self.sessions.close_session(session_id);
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
                if let Some(pane) = self.pane_views.get(&pid) {
                    pane.update(cx, |pane, cx| {
                        pane.set_focus_and_visibility(is_focused, is_visible, cx);
                    });
                } else if let Some(desktop) = self.desktop_pane_views.get(&pid) {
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
            || self.close_confirm_open
            || self.command_guard_pending.is_some();
        for pane in self.pane_views.values() {
            pane.update(cx, |pane, _cx| {
                pane.set_suppress_scroll(suppress);
            });
        }
        for pane in self.desktop_pane_views.values() {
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
        };
        let can_execute = pending.can_execute();
        self.command_guard_pending = Some(pending);

        let i18n = self.i18n_snapshot();
        let modal_title = if blocked {
            i18n.msg(WorkbenchKey::CmdGuardTitleBlocked)
        } else {
            i18n.msg(WorkbenchKey::CmdGuardTitle)
        };
        a11y::push_command_guard_modal_scope(
            &mut self.a11y,
            &modal_title,
            wants_typed,
            blocked,
            can_execute,
            i18n.locale(),
        );
        if self.refresh_a11y_active_hint() {
            let _ = self
                .a11y
                .terminal_mut()
                .announce_danger_confirmation(&danger_summary, unix_epoch_ms());
            let _ = self.a11y.flush_announcements();
        }

        if self.ui_extensions.has_modifier_observers() {
            let actions = self.ui_extensions.dispatch_modifier_gesture_cancel(
                ModifierCancelReason::WindowBlur,
                window,
                cx,
            );
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
        let now = cx.background_executor().now();
        self.command_guard_motion.sync_overlay_policy(&self.motion);
        self.command_guard_motion.set_open_at(true, now);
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
                if let Some(pending) = self.command_guard_pending.as_mut() {
                    pending.typed_input.set_selection(anchor, cursor);
                    cx.notify();
                }
            }
            CommandGuardAction::Cancel => {
                self.command_guard_pending = None;
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            CommandGuardAction::CancelAndClearLine => {
                if let Some(pending) = self.command_guard_pending.take() {
                    self.command_line_tracker.clear(pending.session_id);
                    // Send Ctrl+U (0x15) to clear the unexecuted shell command line safely.
                    self.sessions.write_bytes(pending.session_id, vec![0x15]);
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
            }
            CommandGuardAction::Execute => {
                let can_exec = self
                    .command_guard_pending
                    .as_ref()
                    .is_some_and(PendingCommandGuard::can_execute);
                if !can_exec {
                    return;
                }
                if let Some(pending) = self.command_guard_pending.take() {
                    self.command_line_tracker.clear(pending.session_id);
                    if let Some(pane) = self.pane_views.get(&pending.pane_id).cloned() {
                        pane.update(cx, |pane, cx| {
                            pane.send_input(&pending.pending_enter_event, cx);
                        });
                    } else {
                        self.sessions.write_bytes(pending.session_id, vec![b'\r']);
                    }
                }
                a11y::pop_modal_scope_with_nodes(
                    &mut self.a11y,
                    a11y::FOCUS_SCOPE_COMMAND_GUARD,
                    a11y::A11Y_NODE_COMMAND_GUARD_DIALOG,
                );
                let now = cx.background_executor().now();
                self.command_guard_motion.set_open_at(false, now);
                self.sync_pane_scroll_suppression(cx);
                cx.notify();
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
        self.state.active_tab = tab_id;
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

    /// Resolves the ordered transferable (non-plugin-view) `TabId`s represented by `payload`.
    pub(super) fn transferable_tabs_for_payload(&self, payload: &TabDragPayload) -> Vec<TabId> {
        match payload {
            TabDragPayload::Tab { tab_id, .. } => self
                .state
                .tabs
                .iter()
                .find(|t| t.id == *tab_id && !t.is_plugin_view())
                .map_or_else(Vec::new, |t| vec![t.id]),
            TabDragPayload::Group { group_id, .. } => {
                let Some(provider) = self
                    .plugin_host
                    .services()
                    .get::<Arc<dyn TabOrganizationProvider>>()
                else {
                    return Vec::new();
                };
                let snap = provider.snapshot();
                let Some(group) = snap.groups.iter().find(|g| g.id == *group_id) else {
                    return Vec::new();
                };
                self.state
                    .tabs
                    .iter()
                    .filter(|t| !t.is_plugin_view() && group.tab_ids.contains(&t.id))
                    .map(|t| t.id)
                    .collect()
            }
        }
    }

    /// Returns `true` if `payload` can be torn off into a brand-new window (leaves >= 1 tab open).
    pub(super) fn can_detach_payload_to_new_window(&self, payload: &TabDragPayload) -> bool {
        let moving = self.transferable_tabs_for_payload(payload);
        !moving.is_empty() && moving.len() < self.state.tabs.len()
    }

    fn resolve_drag_preview_label_and_count(
        payload: &TabDragPayload,
        moving_ids: &[TabId],
    ) -> (String, usize, bool) {
        match payload {
            TabDragPayload::Tab { title, .. } => (title.clone(), moving_ids.len().max(1), false),
            TabDragPayload::Group { name, .. } => (name.clone(), moving_ids.len().max(1), true),
        }
    }

    fn defer_notify_window_by_id(target_window_id: WindowId, cx: &mut Context<Self>) {
        cx.defer(move |cx| {
            for (handle, wb_entity) in all_workbench_windows(cx) {
                if wb_entity.read(cx).state.window_id == target_window_id {
                    let _ = handle.update(cx, |_, _, cx| {
                        wb_entity.update(cx, |_, cx| cx.notify());
                    });
                    break;
                }
            }
        });
    }

    fn clear_local_tab_drag_indicator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.core_tab_drag_indicator.take().is_some() {
            cx.notify();
        }
        if let Some(provider) = self
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            && provider.drag_indicator().is_some()
        {
            let actions = provider.set_drag_indicator(None);
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
    }

    pub(super) fn cancel_active_tab_drag(&mut self, cx: &mut Context<Self>) {
        self.active_tab_drag = None;
        self.core_tab_drag_indicator = None;
        self.workspace_hub
            .set_tab_drag_visual_mode(TabDragVisualMode::InWindow);
        let (changed, prev_target, _) = self.workspace_hub.set_cross_window_drag_preview(None);
        if changed && let Some(prev) = prev_target {
            Self::defer_notify_window_by_id(prev, cx);
        }
        cx.notify();
    }

    /// Root-level `DispatchPhase::Capture` tracker for active tab/group drags.
    ///
    /// Runs continuously even when the pointer leaves the originating window (thanks to OS
    /// mouse capture), enabling real-time cross-window drop-target previews and live drag badges.
    pub(super) fn on_root_tab_drag_move(
        &mut self,
        ev: &DragMoveEvent<TabDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let payload = ev.drag(cx).clone();
        if payload.source_window_id() != self.state.window_id {
            return;
        }
        let moving_ids = self.transferable_tabs_for_payload(&payload);
        if moving_ids.is_empty() {
            return;
        }
        let pos = ev.event.position;
        let origin_pos = self
            .active_tab_drag
            .as_ref()
            .filter(|s| s.payload == payload)
            .map_or(pos, |s| s.origin_pos);

        let hit =
            window_drag::hit_test_other_workbench_window(self.state.window_id, pos, window, cx);

        let (resolved_slot, visual_mode, next_preview) = if let Some(ref target_hit) = hit {
            let slots = self
                .workspace_hub
                .window_tab_slots(target_hit.target_window_id);
            let (target_bottom, target_tb_h) = workbench_from_window(target_hit.target_handle, cx)
                .map_or((false, pawsh_ui::TITLEBAR_HEIGHT), |wb| {
                    let cl = wb.read(cx).current_chrome_layout();
                    (cl.titlebar_at_bottom(), cl.titlebar_height())
                });
            let slot = window_drag::resolve_tab_drop_slot_for_bar(
                target_hit.target_local_pos,
                target_hit.target_viewport_size,
                &slots,
                target_bottom,
                target_tb_h,
            );
            let (label, tab_count, is_group) =
                Self::resolve_drag_preview_label_and_count(&payload, &moving_ids);
            let preview = crate::workspace_hub::CrossWindowDragPreview {
                source_window_id: self.state.window_id,
                target_window_id: target_hit.target_window_id,
                label,
                tab_count,
                is_group,
                target_tab_id: slot.target_tab_id,
                place_after: slot.place_after,
                insertion_x: slot.insertion_x,
                over_titlebar: slot.over_titlebar,
            };
            (Some(slot), TabDragVisualMode::DockIntoWindow, Some(preview))
        } else {
            let src_chrome = self.current_chrome_layout();
            let mode = if self.can_detach_payload_to_new_window(&payload)
                && window_drag::should_tear_off_tab_drag_for_bar(
                    origin_pos,
                    pos,
                    window.viewport_size(),
                    src_chrome.titlebar_at_bottom(),
                    src_chrome.titlebar_height(),
                ) {
                TabDragVisualMode::DetachNewWindow
            } else {
                TabDragVisualMode::InWindow
            };
            (None, mode, None)
        };

        self.workspace_hub.set_tab_drag_visual_mode(visual_mode);
        let (preview_changed, prev_target, next_target) = self
            .workspace_hub
            .set_cross_window_drag_preview(next_preview);
        if hit.is_some() {
            self.clear_local_tab_drag_indicator(window, cx);
        }
        if preview_changed {
            if let Some(prev) = prev_target {
                Self::defer_notify_window_by_id(prev, cx);
            }
            if let Some(next) = next_target
                && Some(next) != prev_target
            {
                Self::defer_notify_window_by_id(next, cx);
            }
        }

        self.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload,
            origin_pos,
            last_pos: pos,
            last_target: hit,
            last_slot: resolved_slot,
        });
    }

    /// Completes an active tab/group drag on pointer release when no child `on_drop` consumed it.
    pub(super) fn complete_tab_drag_on_mouse_up(
        &mut self,
        release_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.active_tab_drag.take() else {
            return;
        };
        self.core_tab_drag_indicator = None;
        self.workspace_hub
            .set_tab_drag_visual_mode(TabDragVisualMode::InWindow);
        let (preview_changed, prev_target, _) =
            self.workspace_hub.set_cross_window_drag_preview(None);
        if preview_changed && let Some(prev) = prev_target {
            Self::defer_notify_window_by_id(prev, cx);
        }
        let _ = cx.stop_active_drag(window);

        let hit = window_drag::hit_test_other_workbench_window(
            self.state.window_id,
            release_pos,
            window,
            cx,
        );

        if let Some(target_hit) = hit {
            let slots = self
                .workspace_hub
                .window_tab_slots(target_hit.target_window_id);
            let (target_bottom, target_tb_h) = workbench_from_window(target_hit.target_handle, cx)
                .map_or((false, pawsh_ui::TITLEBAR_HEIGHT), |wb| {
                    let cl = wb.read(cx).current_chrome_layout();
                    (cl.titlebar_at_bottom(), cl.titlebar_height())
                });
            let slot = window_drag::resolve_tab_drop_slot_for_bar(
                target_hit.target_local_pos,
                target_hit.target_viewport_size,
                &slots,
                target_bottom,
                target_tb_h,
            );
            self.transfer_payload_to_window(
                &session.payload,
                target_hit.target_window_id,
                Some(target_hit.target_handle),
                slot.target_tab_id,
                slot.place_after,
                window,
                cx,
            );
            return;
        }

        let src_chrome = self.current_chrome_layout();
        if self.can_detach_payload_to_new_window(&session.payload)
            && window_drag::should_tear_off_tab_drag_for_bar(
                session.origin_pos,
                release_pos,
                window.viewport_size(),
                src_chrome.titlebar_at_bottom(),
                src_chrome.titlebar_height(),
            )
        {
            let default_win_size = resolve_startup_window_size(&self.state.config.window);
            let placement = window_drag::resolve_tear_off_window_placement_with_default_size(
                window,
                release_pos,
                default_win_size,
                cx,
            );
            self.detach_payload_to_new_window(&session.payload, Some(placement), window, cx);
            return;
        }

        cx.notify();
    }

    /// Extracts one or more live terminal tabs (preserving split panes, live workers, pins,
    /// optional group info, watermarks, and OSC 9;4 progress) WITHOUT closing any PTY/SSH session.
    fn extract_live_tabs_transfer(
        &mut self,
        tab_ids: &[TabId],
        dragged_group_id: Option<u64>,
        target_tab_id: Option<TabId>,
        place_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DetachedTabTransfer> {
        let moving_ids: Vec<TabId> = self
            .state
            .tabs
            .iter()
            .filter(|t| !t.is_plugin_view() && tab_ids.contains(&t.id))
            .map(|t| t.id)
            .collect();
        if moving_ids.is_empty() {
            return None;
        }

        let org_provider = self
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>();
        let tab_org_meta = org_provider.as_ref().map(|provider| {
            let snap = provider.snapshot();
            let pinned_tabs: Vec<TabId> = moving_ids
                .iter()
                .copied()
                .filter(|id| snap.pinned_tabs.contains(id))
                .collect();
            let (group, group_tabs) = if let Some(gid) = dragged_group_id
                && let Some(g) = snap.groups.iter().find(|g| g.id == gid)
            {
                (
                    Some(AdoptedTabGroupInfo {
                        name: g.name.clone(),
                        color: g.color.clone(),
                        collapsed: g.collapsed,
                    }),
                    moving_ids
                        .iter()
                        .copied()
                        .filter(|id| g.tab_ids.contains(id))
                        .collect(),
                )
            } else {
                (None, Vec::new())
            };
            let tab_watermarks: Vec<_> = moving_ids
                .iter()
                .copied()
                .filter_map(|id| provider.resolve_tab_watermark(id).map(|wm| (id, wm)))
                .collect();
            AdoptedTabOrgMetadata {
                pinned_tabs,
                group,
                group_tabs,
                tab_watermarks,
            }
        });

        let previous_active = self.state.active_tab;
        let first_removed_idx = self
            .state
            .tabs
            .iter()
            .position(|t| moving_ids.contains(&t.id))
            .unwrap_or(0);

        let mut extracted_tabs: Vec<DetachedTabEntry> = Vec::with_capacity(moving_ids.len());
        let mut sessions = HashMap::new();
        let mut closed_tab_ids = Vec::with_capacity(moving_ids.len());
        let mut remaining_tabs = Vec::with_capacity(self.state.tabs.len());

        for tab in self.state.tabs.drain(..) {
            if !moving_ids.contains(&tab.id) {
                remaining_tabs.push(tab);
                continue;
            }
            let tab_id = tab.id;
            closed_tab_ids.push(tab_id);
            let progress = self.state.tab_progress.remove(&tab_id);
            for (pid, sid) in tab.terminal_leaves() {
                self.observer_bridge.detach_session(sid);
                self.pane_views.remove(&pid);
                if let Some(desktop) = self.desktop_pane_views.remove(&pid) {
                    desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
                }
                self.session_workers_map.write().remove(&sid);
                self.search_overlay_store.remove(sid);
                self.command_line_tracker.remove_session(sid);
                if self.state.zoomed_pane == Some(pid) {
                    self.state.zoomed_pane = None;
                }
                if let (Some(meta), Some((worker, dirty_slot))) = (
                    self.state.sessions.remove(&sid),
                    self.sessions.detach_session(sid),
                ) {
                    sessions.insert(
                        sid,
                        DetachedSessionBundle {
                            meta,
                            worker,
                            dirty_slot,
                        },
                    );
                }
            }
            extracted_tabs.push(DetachedTabEntry { tab, progress });
        }
        self.state.tabs = remaining_tabs;

        let active_tab_id = if extracted_tabs.iter().any(|e| e.tab.id == previous_active) {
            previous_active
        } else {
            extracted_tabs[0].tab.id
        };

        if !self.state.tabs.is_empty() && closed_tab_ids.contains(&self.state.active_tab) {
            let next_idx = first_removed_idx.min(self.state.tabs.len() - 1);
            self.state.active_tab = self.state.tabs[next_idx].id;
        }
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);

        let mut follow = VecDeque::new();
        for tab_id in closed_tab_ids {
            self.broadcast_host_event(&HostEvent::TabClosed { tab_id }, &mut follow, window, cx);
        }
        if !self.state.tabs.is_empty() {
            let active = self.state.active_tab;
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(active),
                &mut follow,
                window,
                cx,
            );
        }
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_ui_revision(cx);
        cx.notify();

        Some(DetachedTabTransfer {
            source_window_id: self.state.window_id,
            tabs: extracted_tabs,
            active_tab_id,
            sessions,
            tab_org: tab_org_meta,
            target_tab_id,
            place_after,
        })
    }

    /// Tears off a single tab or tab group into a newly spawned `PawshWorkbench` window owning
    /// the live sessions, optionally anchored at `placement`.
    pub(super) fn detach_payload_to_new_window(
        &mut self,
        payload: &TabDragPayload,
        placement: Option<(Bounds<Pixels>, Option<DisplayId>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moving_ids = self.transferable_tabs_for_payload(payload);
        if moving_ids.is_empty() || moving_ids.len() >= self.state.tabs.len() {
            return;
        }
        let dragged_group_id = match payload {
            TabDragPayload::Group { group_id, .. } => Some(*group_id),
            TabDragPayload::Tab { .. } => None,
        };
        let Some(transfer) =
            self.extract_live_tabs_transfer(&moving_ids, dragged_group_id, None, true, window, cx)
        else {
            return;
        };
        self.spawn_window_for_transfer(transfer, placement, window, cx);
    }

    /// Tears off `tab_id` into a newly spawned `PawshWorkbench` window owning the live sessions.
    pub(super) fn detach_tab_to_new_window(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.tabs.len() <= 1 {
            return;
        }
        let Some(transfer) =
            self.extract_live_tabs_transfer(&[tab_id], None, None, true, window, cx)
        else {
            return;
        };
        self.spawn_window_for_transfer(transfer, None, window, cx);
    }

    fn spawn_window_for_transfer(
        &mut self,
        transfer: DetachedTabTransfer,
        placement: Option<(Bounds<Pixels>, Option<DisplayId>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config_store = self.state.config_store.clone();
        let config = self.state.config.clone();
        let cli_opts = if cx.has_global::<AppSharedContext>() {
            cx.global::<AppSharedContext>()
                .cli_opts
                .for_secondary_window()
        } else {
            CliLaunchOptions::default()
        };

        let mut plugin_host = PluginHost::with_global_i18n();
        let mut ui_extensions = UiExtensionRegistry::new();
        let (domain_plugins, ui_plugins) = create_builtin_plugins(config_store.root_dir());
        for res in plugin_host.register_batch(domain_plugins) {
            if let Err(err) = res {
                tracing::warn!(%err, "failed to register domain plugin in torn-off window");
            }
        }
        #[cfg(feature = "external-plugins")]
        if let Some(ext_host) = cx
            .try_global::<AppSharedContext>()
            .and_then(|s| s.external_plugin_host.clone())
            && let Err(err) =
                crate::bootstrap::register_external_plugin_host(&mut plugin_host, &ext_host)
        {
            tracing::warn!(%err, "failed to register external plugin runtime in torn-off window");
        }
        ui_extensions.register_batch(ui_plugins);

        let default_win_size = resolve_startup_window_size(&self.state.config.window);
        let (bounds, display_id) = placement.unwrap_or_else(|| {
            window_drag::resolve_cascaded_window_placement_with_default_size(
                Some(window),
                default_win_size,
                cx,
            )
        });
        let bg_appearance = gpui_background_appearance(self.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options_on_display(bounds, display_id, bg_appearance);
        let token = self.workspace_hub.stage_detached_tab(transfer);
        let hub_for_spawn = Arc::clone(&self.workspace_hub);

        let opening = gpui_kit::open_window(options, cx, move |new_window, cx| {
            let mode = hub_for_spawn.take_staged_tab(token).map_or(
                WorkbenchStartupMode::Default,
                WorkbenchStartupMode::AdoptedTab,
            );
            cx.new(|cx| {
                PawshWorkbench::new_with_startup(
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                    mode,
                    new_window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_this, cx| {
            if let Ok((handle, _)) = opening.await {
                let _ = handle.update(cx, |_, new_win, _| {
                    new_win.activate_window();
                });
            }
        })
        .detach();
        self.schedule_workspace_state_save(window, cx);
    }

    /// Moves a tab or tab group live from THIS window directly into `target_window_id`.
    #[allow(
        clippy::too_many_arguments,
        reason = "cross-window tab transfer threads drag payload, target window/tab, placement, and GPUI context"
    )]
    pub(super) fn transfer_payload_to_window(
        &mut self,
        payload: &TabDragPayload,
        target_window_id: WindowId,
        target_handle: Option<AnyWindowHandle>,
        target_tab_id: Option<TabId>,
        place_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target_window_id == self.state.window_id {
            return;
        }
        let moving_ids = self.transferable_tabs_for_payload(payload);
        if moving_ids.is_empty() {
            return;
        }
        let dragged_group_id = match payload {
            TabDragPayload::Group { group_id, .. } => Some(*group_id),
            TabDragPayload::Tab { .. } => None,
        };
        let Some(transfer) = self.extract_live_tabs_transfer(
            &moving_ids,
            dragged_group_id,
            target_tab_id,
            place_after,
            window,
            cx,
        ) else {
            return;
        };

        self.workspace_hub
            .queue_incoming_tab(target_window_id, transfer);

        let self_window = window.window_handle();
        let resolved_handle = target_handle.or_else(|| {
            other_workbench_windows(self_window, cx)
                .into_iter()
                .find_map(|(h, wb)| (wb.read(cx).state.window_id == target_window_id).then_some(h))
        });
        if let Some(handle) = resolved_handle {
            cx.defer(move |cx| {
                if let Some(wb_entity) = workbench_from_window(handle, cx) {
                    let _ = handle.update(cx, |_, target_win, cx| {
                        wb_entity.update(cx, |wb, cx| {
                            wb.process_pending_cross_window_tab_transfers(target_win, cx);
                        });
                    });
                }
            });
        }
        if cx.has_global::<AppSharedContext>() {
            let mut next_transfer_rev = self.last_seen_tab_transfer_rev;
            let mut next_shared_rev = self.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_tab_transfer_revision();
                next_transfer_rev = shared.tab_transfer_revision;
                next_shared_rev = shared.revision;
            });
            self.last_seen_tab_transfer_rev = next_transfer_rev;
            self.last_seen_shared_rev = next_shared_rev;
        }

        // If we handed away our last live tab to another existing window, close this shell cleanly.
        if self.state.tabs.is_empty() {
            self.force_closing = true;
            tracing::info!(
                window_id = %self.state.window_id,
                open_tabs = self.state.tabs.len(),
                "closing Pawsh window after transferring last tab"
            );
            self.window_alive.store(false, Ordering::Release);
            self.system_tray.remove_tray_icon();
            self.workspace_hub.unregister_window(self.state.window_id);
            self.workspace_hub
                .remove_window_snapshot(self.state.window_id);
            self.flush_workspace_state_sync_excluding(self.state.window_id, window);
            backdrop_blur::remove_window_backdrop_blur(window, cx);
            window.remove_window();
            return;
        }
        self.schedule_workspace_state_save(window, cx);
    }

    /// Requests `source_window_id` to detach `tab_id` and transfer it live into THIS window.
    pub(super) fn request_cross_window_tab_adopt(
        &mut self,
        source_window_id: WindowId,
        tab_id: TabId,
        target_tab_id: Option<TabId>,
        place_after: bool,
        cx: &mut Context<Self>,
    ) {
        if source_window_id == self.state.window_id {
            return;
        }
        self.workspace_hub
            .queue_adopt_request(PendingWindowAdoptRequest {
                source_window_id,
                tab_id,
                target_window_id: self.state.window_id,
                target_tab_id,
                place_after,
            });
        if cx.has_global::<AppSharedContext>() {
            let mut next_transfer_rev = self.last_seen_tab_transfer_rev;
            let mut next_shared_rev = self.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_tab_transfer_revision();
                next_transfer_rev = shared.tab_transfer_revision;
                next_shared_rev = shared.revision;
            });
            self.last_seen_tab_transfer_rev = next_transfer_rev;
            self.last_seen_shared_rev = next_shared_rev;
        }
    }

    /// Processes outgoing cross-window adopt requests and incoming live tab merges.
    pub(super) fn process_pending_cross_window_tab_transfers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 1. Outgoing requests where another window asked us to hand over one of our tabs.
        let outgoing = self.workspace_hub.take_adopt_requests(self.state.window_id);
        let mut sent_any = false;
        for req in outgoing {
            if let Some(transfer) = self.extract_live_tabs_transfer(
                &[req.tab_id],
                None,
                req.target_tab_id,
                req.place_after,
                window,
                cx,
            ) {
                self.workspace_hub
                    .queue_incoming_tab(req.target_window_id, transfer);
                sent_any = true;
            }
        }
        if sent_any {
            if cx.has_global::<AppSharedContext>() {
                let mut next_transfer_rev = self.last_seen_tab_transfer_rev;
                let mut next_shared_rev = self.last_seen_shared_rev;
                cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                    shared.bump_tab_transfer_revision();
                    next_transfer_rev = shared.tab_transfer_revision;
                    next_shared_rev = shared.revision;
                });
                self.last_seen_tab_transfer_rev = next_transfer_rev;
                self.last_seen_shared_rev = next_shared_rev;
            }
            // If we handed away our last live tab to another window, close this empty shell window cleanly!
            if self.state.tabs.is_empty() {
                self.force_closing = true;
                self.window_alive.store(false, Ordering::Release);
                self.system_tray.remove_tray_icon();
                self.workspace_hub.unregister_window(self.state.window_id);
                self.workspace_hub
                    .remove_window_snapshot(self.state.window_id);
                self.flush_workspace_state_sync_excluding(self.state.window_id, window);
                backdrop_blur::remove_window_backdrop_blur(window, cx);
                window.remove_window();
                return;
            }
        }

        // 2. Incoming detached live tabs routed to this window.
        let incoming = self.workspace_hub.take_incoming_tabs(self.state.window_id);
        for transfer in incoming {
            self.adopt_detached_tab(transfer, window, cx);
        }
    }

    fn adopt_detached_tab(
        &mut self,
        transfer: DetachedTabTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if transfer.tabs.is_empty() {
            return;
        }
        let insert_base = transfer
            .target_tab_id
            .and_then(|tid| self.state.tabs.iter().position(|t| t.id == tid))
            .map_or(self.state.tabs.len(), |idx| {
                if transfer.place_after {
                    (idx + 1).min(self.state.tabs.len())
                } else {
                    idx
                }
            });

        let mut bundles = transfer.sessions;
        for (sid, bundle) in &bundles {
            self.state.sessions.insert(*sid, bundle.meta.clone());
        }

        let target_active_id = transfer.active_tab_id;
        let mut opened_events = Vec::with_capacity(transfer.tabs.len());

        for (insert_idx, entry) in (insert_base..).zip(transfer.tabs) {
            let tab = entry.tab;
            let tab_id = tab.id;
            let is_active_tab = tab_id == target_active_id;
            let focused_pane = tab.focused_pane;
            let leaves = tab.terminal_leaves();
            if let Some(prog) = entry.progress {
                self.state.tab_progress.insert(tab_id, prog);
            }
            self.state
                .tabs
                .insert(insert_idx.min(self.state.tabs.len()), tab);

            let mut first_sid = None;
            for (pid, sid) in leaves {
                if let Some(bundle) = bundles.remove(&sid) {
                    if first_sid.is_none() {
                        first_sid = Some(sid);
                    }
                    self.mount_adopted_pane(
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

        self.state.active_tab = target_active_id;
        self.state.zoomed_pane = None;

        if let Some(tab_org_meta) = transfer.tab_org
            && let Some(provider) = self
                .plugin_host
                .services()
                .get::<Arc<dyn TabOrganizationProvider>>()
        {
            provider.apply_adopted_tab_metadata(tab_org_meta);
        }

        self.sync_all_session_watermarks(cx);
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.focus_handle.focus(window, cx);

        let mut follow = VecDeque::new();
        for (tab_id, sid) in opened_events {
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
            &HostEvent::ActiveTabChanged(target_active_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        window.activate_window();
        self.schedule_workspace_state_save(window, cx);
        self.bump_shared_ui_revision(cx);
        cx.notify();
    }

    /// Captures and debounced-persists workspace state (`workspace.json`) when enabled (`P0.6`).
    pub(super) fn schedule_workspace_state_save(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.config.workspace.restore_workspace || self.ephemeral_exec_window {
            return;
        }
        let bounds = self.state.config.workspace.restore_window_bounds.then(|| {
            if self.quake_controller.visor_active
                && let Some(saved) = self.quake_controller.saved_normal_bounds
            {
                saved
            } else {
                persisted_bounds_from_window(window)
            }
        });
        let tab_org = self
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|p| p.snapshot());
        let snap = capture_window_snapshot(&self.state, bounds, tab_org.as_ref());
        self.workspace_hub
            .update_window_snapshot(self.state.window_id, snap);

        let ws = self
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        let store = self.state.config_store.clone();
        self.workspace_save_task = Some(cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = store.save_workspace_state(&ws) {
                        tracing::warn!(%err, "failed to persist workspace.json");
                    }
                })
                .await;
        }));
    }

    fn flush_workspace_state_sync(&mut self, window: &Window) {
        self.flush_remembered_window_size_sync(Some(window));
        self.flush_recent_workspaces_sync();
        if !self.state.config.workspace.restore_workspace {
            return;
        }
        let bounds = self.state.config.workspace.restore_window_bounds.then(|| {
            if self.quake_controller.visor_active
                && let Some(saved) = self.quake_controller.saved_normal_bounds
            {
                saved
            } else {
                persisted_bounds_from_window(window)
            }
        });
        let tab_org = self
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|p| p.snapshot());
        let snap = capture_window_snapshot(&self.state, bounds, tab_org.as_ref());
        self.workspace_hub
            .update_window_snapshot(self.state.window_id, snap);
        let ws = self
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        if let Err(err) = self.state.config_store.save_workspace_state(&ws) {
            tracing::warn!(%err, "failed to flush workspace.json before close");
        }
    }

    /// Records a local workspace folder as opened with Pawsh, keeping pinned folders anchored
    /// and retaining the last 6 unpinned workspace folders, synced across all open windows.
    pub fn record_recent_workspace_folder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let raw = resolved.to_string_lossy();
        if self
            .state
            .recent_workspaces
            .record_opened(&raw, unix_epoch_ms())
        {
            self.publish_and_save_recent_workspaces(cx);
        }
    }

    /// Toggles the starred (pinned) state for a saved workspace folder without closing the menu.
    pub fn toggle_workspace_folder_pin(&mut self, raw_path: &str, cx: &mut Context<Self>) {
        if self
            .state
            .recent_workspaces
            .toggle_pin(raw_path, unix_epoch_ms())
            .is_some()
        {
            self.publish_and_save_recent_workspaces(cx);
            cx.notify();
        }
    }

    /// Resolves the active local terminal pane's current working directory if it exists on disk.
    pub fn active_local_working_dir(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let (pane_id, session_id) = self.state.active_pane_and_session()?;
        let meta = self.state.sessions.get(&session_id)?;
        if !meta.target.is_local() {
            return None;
        }

        if let Some(pane) = self.pane_views.get(&pane_id) {
            let pane_ref = pane.read(cx);
            if let Some(osc_cwd) = pane_ref.snapshot().cwd.as_deref()
                && let Some(clean) =
                    workspace_persistence::resolve_existing_cwd_dir(Path::new(osc_cwd))
            {
                return Some(clean);
            }
            if let Some(os_cwd) = pane_ref.cached_working_directory()
                && let Some(clean) =
                    workspace_persistence::resolve_existing_cwd_dir(Path::new(os_cwd.as_ref()))
            {
                return Some(clean);
            }
        }

        if let Some(meta_cwd) = meta.cwd.as_deref()
            && let Some(clean) =
                workspace_persistence::resolve_existing_cwd_dir(Path::new(meta_cwd))
        {
            return Some(clean);
        }

        meta.target
            .as_local_config()
            .and_then(|cfg| cfg.working_dir)
            .and_then(|dir| workspace_persistence::resolve_existing_cwd_dir(&dir))
    }

    fn launch_local_target(
        &mut self,
        target: &SessionTarget,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(direction) = split
            && let Some((pane_id, _)) = self.state.active_pane_and_session()
        {
            self.split_pane_with_target(pane_id, direction, target, window, cx);
        } else {
            self.open_new_tab(target, window, cx);
        }
    }

    /// Opens a local terminal target (default profile when `base_target` is `None`) rooted at
    /// `path` in a new tab or split pane, recording the folder in Recent Workspaces.
    pub fn open_local_target_in_folder(
        &mut self,
        base_target: Option<SessionTarget>,
        path: &Path,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        let Some(clean_dir) = workspace_persistence::resolve_existing_cwd_dir(path) else {
            let i18n = self.i18n_snapshot();
            let display = path.to_string_lossy();
            let msg = i18n.fmt(WorkbenchKey::workspace_folders_missing(display.as_ref()));
            let notice_sid = self
                .state
                .active_pane_and_session()
                .map_or_else(SessionId::new, |(_, sid)| sid);
            self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5000), cx);
            return;
        };

        self.record_recent_workspace_folder(&clean_dir, cx);

        let base = base_target.unwrap_or_else(|| self.state.default_local_target());
        let target = workspace_persistence::apply_cwd_to_local_target(&base, &clean_dir, true);
        self.launch_local_target(&target, split, window, cx);
    }

    /// Opens a saved or picked local workspace folder in a new tab (or horizontal split pane),
    /// refreshing its recency timestamp and showing a warning toast if the folder no longer exists.
    pub fn open_workspace_folder(
        &mut self,
        path: &Path,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_local_target_in_folder(
            None,
            path,
            split.then_some(SplitDirection::Horizontal),
            window,
            cx,
        );
    }

    /// Creates a new local terminal tab or split pane honoring Preferences'
    /// [`NewSessionWorkingDirMode`] policy (`ProfileDefault`, `ReuseCurrent`, `Custom`, or
    /// `AskEveryTime`).
    pub fn open_local_session_with_policy(
        &mut self,
        base_target: Option<SessionTarget>,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        let base = base_target.unwrap_or_else(|| self.state.default_local_target());
        match self.state.config.terminal.new_session_working_dir_mode {
            NewSessionWorkingDirMode::ProfileDefault => {
                self.launch_local_target(&base, split, window, cx);
            }
            NewSessionWorkingDirMode::ReuseCurrent => {
                let target = if let Some(cwd) = self.active_local_working_dir(cx) {
                    workspace_persistence::apply_cwd_to_local_target(&base, &cwd, true)
                } else {
                    base
                };
                self.launch_local_target(&target, split, window, cx);
            }
            NewSessionWorkingDirMode::Custom => {
                let target = if let Some(custom_dir) =
                    self.state.config.terminal.resolve_custom_working_dir()
                {
                    if let Some(clean_dir) =
                        workspace_persistence::resolve_existing_cwd_dir(&custom_dir)
                    {
                        workspace_persistence::apply_cwd_to_local_target(&base, &clean_dir, true)
                    } else {
                        let i18n = self.i18n_snapshot();
                        let display = custom_dir.to_string_lossy();
                        let msg = i18n.fmt(WorkbenchKey::working_folder_custom_missing(
                            display.as_ref(),
                        ));
                        let notice_sid = self
                            .state
                            .active_pane_and_session()
                            .map_or_else(SessionId::new, |(_, sid)| sid);
                        self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5000), cx);
                        base
                    }
                } else {
                    base
                };
                self.launch_local_target(&target, split, window, cx);
            }
            NewSessionWorkingDirMode::AskEveryTime => {
                self.open_workspace_folder_picker_for_target(Some(base), split, window, cx);
            }
        }
    }

    /// Launches a local profile selected inside the `+ ▾` popover while applying the popover's
    /// active [`state::PopoverWorkingDirSelection`] override (`Default`, `CurrentTab`, or `Custom`).
    pub fn launch_local_profile_from_popover(
        &mut self,
        profile_index: usize,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.state.local_profiles.profiles.get(profile_index) else {
            return;
        };
        let target = profile.to_session_target();
        let selection = std::mem::take(&mut self.state.popover_working_dir);
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        match selection {
            state::PopoverWorkingDirSelection::Default => {
                self.open_local_session_with_policy(Some(target), split, window, cx);
            }
            state::PopoverWorkingDirSelection::CurrentTab => {
                let effective = if let Some(cwd) = self.active_local_working_dir(cx) {
                    workspace_persistence::apply_cwd_to_local_target(&target, &cwd, true)
                } else {
                    target
                };
                self.launch_local_target(&effective, split, window, cx);
            }
            state::PopoverWorkingDirSelection::Custom(dir) => {
                self.open_local_target_in_folder(Some(target), &dir, split, window, cx);
            }
        }
    }

    /// Opens a new local terminal tab in the active local tab's current working folder (falling
    /// back to the default profile directory when the active session has no local CWD).
    pub fn open_local_tab_in_current_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base = self.state.default_local_target();
        let target = if let Some(cwd) = self.active_local_working_dir(cx) {
            workspace_persistence::apply_cwd_to_local_target(&base, &cwd, true)
        } else {
            base
        };
        self.open_new_tab(&target, window, cx);
    }

    /// Launches the native OS directory picker so users can open any local folder directly in Pawsh.
    pub fn open_workspace_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_workspace_folder_picker_for_target(None, None, window, cx);
    }

    /// Launches the native OS directory picker for an optional specific local `base_target` and
    /// tab/split destination.
    pub fn open_workspace_folder_picker_for_target(
        &mut self,
        base_target: Option<SessionTarget>,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }
        let i18n = self.i18n_snapshot();
        let prompt = match base_target.as_ref() {
            Some(target) if !target.label.trim().is_empty() => i18n.fmt_shared(
                WorkbenchKey::working_folder_picker_for_profile(target.label.trim()),
            ),
            _ if split.is_some() => i18n.msg_shared(WorkbenchKey::WorkingFolderOpenSplitPicker),
            _ => i18n.msg_shared(WorkbenchKey::WorkspaceFoldersOpenPicker),
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().find(|p| p.is_dir())
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.open_local_target_in_folder(base_target, &dir, split, window, cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Launches the native OS folder picker to populate the `+ ▾` popover's target working folder,
    /// keeping the popover open so the user can launch any listed profile in that folder.
    pub fn open_popover_working_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(WorkbenchKey::TooltipChooseWorkingFolder);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().find(|p| p.is_dir())
            {
                let clean = workspace_persistence::resolve_existing_cwd_dir(&dir).unwrap_or(dir);
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.set_active_popover(
                            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
                            cx,
                        );
                        wb.state.popover_working_dir =
                            state::PopoverWorkingDirSelection::Custom(clean);
                        window.activate_window();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    /// Launches the native OS folder picker for Preferences -> Terminal custom working folder.
    pub fn open_default_working_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(AppSettingsKey::WorkingDirPickerPrompt);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.apply_default_working_dir_setting(Some(dir), cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Validates and persists the Preferences -> Terminal custom default working folder.
    pub fn apply_default_working_dir_setting(
        &mut self,
        next_dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let i18n = self.i18n_snapshot();
        match next_dir.and_then(|p| TerminalSettings::normalize_working_dir(&p.to_string_lossy())) {
            None => {
                let changed = self.state.config.terminal.default_working_dir.is_some();
                self.state.config.terminal.default_working_dir = None;
                self.state.terminal_ui.working_dir_focused = false;
                self.state.terminal_ui.working_dir_dirty = false;
                self.state.terminal_ui.working_dir_error = None;
                self.state
                    .terminal_ui
                    .sync_inputs_from_terminal(&self.state.config.terminal);
                self.state.terminal_ui.working_dir_status =
                    Some(i18n.msg(AppSettingsKey::WorkingDirCleared).into_owned());
                if changed {
                    self.schedule_debounced_save(cx);
                }
            }
            Some(raw_path) => {
                let expanded = TerminalSettings::expand_working_dir_with_home(
                    &raw_path,
                    dirs::home_dir().as_deref(),
                );
                if workspace_persistence::resolve_existing_cwd_dir(&expanded).is_some() {
                    // Preserve `~` shorthand when entered manually; otherwise normalize separators / verbatim prefixes.
                    let stored = if raw_path.to_string_lossy().starts_with('~') {
                        raw_path
                    } else {
                        normalize_workspace_folder_path(&raw_path.to_string_lossy())
                            .map_or(raw_path, PathBuf::from)
                    };
                    let changed =
                        self.state.config.terminal.default_working_dir.as_ref() != Some(&stored);
                    self.state.config.terminal.default_working_dir = Some(stored);
                    self.state.terminal_ui.working_dir_focused = false;
                    self.state.terminal_ui.working_dir_dirty = false;
                    self.state.terminal_ui.working_dir_error = None;
                    self.state
                        .terminal_ui
                        .sync_inputs_from_terminal(&self.state.config.terminal);
                    self.state.terminal_ui.working_dir_status =
                        Some(i18n.msg(AppSettingsKey::WorkingDirSaved).into_owned());
                    if changed {
                        self.schedule_debounced_save(cx);
                    }
                } else {
                    let display = raw_path.to_string_lossy().into_owned();
                    self.state.terminal_ui.working_dir_input = TextEditState::new(display.clone());
                    self.state.terminal_ui.working_dir_dirty = true;
                    self.state.terminal_ui.working_dir_status = None;
                    self.state.terminal_ui.working_dir_error =
                        Some(i18n.fmt(AppSettingsKey::working_dir_invalid(display.as_str())));
                }
            }
        }
        cx.notify();
    }

    pub(super) fn format_log_dir_fallback_warning(&mut self) -> Option<String> {
        let (failed_dir, err_msg) = self.log_runtime.fallback_warning()?;
        let i18n = self.i18n_snapshot();
        let path_display = failed_dir.display().to_string();
        Some(i18n.fmt(AppSettingsKey::logging_dir_fallback_warning(
            path_display.as_str(),
            err_msg.as_str(),
        )))
    }

    /// Launches the native OS folder picker so users can choose a custom log directory.
    pub fn open_log_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(AppSettingsKey::LoggingDirPickerPrompt);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.apply_log_dir_setting(Some(dir), cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Validates, live-switches, and persists the custom application log directory.
    pub fn apply_log_dir_setting(&mut self, next_dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let mut candidate = self.state.config.logging.clone();
        candidate.log_dir = next_dir;
        let candidate = candidate.clamped();

        let i18n = self.i18n_snapshot();
        match self
            .log_runtime
            .set_log_dir(&candidate, self.state.config_store.root_dir())
        {
            Ok(_) => {
                let changed = self.state.config.logging.log_dir != candidate.log_dir;
                self.state
                    .config
                    .logging
                    .log_dir
                    .clone_from(&candidate.log_dir);
                self.state.terminal_ui.log_dir_focused = false;
                self.state.terminal_ui.log_dir_dirty = false;
                self.state.terminal_ui.log_dir_error = None;
                self.state
                    .terminal_ui
                    .sync_inputs_from_logging(&self.state.config.logging);
                self.state.terminal_ui.log_dir_status = Some(
                    i18n.msg(if self.state.config.logging.is_custom_log_dir() {
                        AppSettingsKey::LoggingDirSwitchedLive
                    } else {
                        AppSettingsKey::LoggingDirResetLive
                    })
                    .into_owned(),
                );
                if changed {
                    self.schedule_debounced_save(cx);
                }
            }
            Err(err) => {
                tracing::warn!(%err, "failed to switch application log directory");
                if let Some(ref attempted) = candidate.log_dir {
                    self.state.terminal_ui.log_dir_input =
                        TextEditState::new(attempted.to_string_lossy().into_owned());
                }
                self.state.terminal_ui.log_dir_dirty = true;
                self.state.terminal_ui.log_dir_status = None;
                let err_msg = err.to_string();
                self.state.terminal_ui.log_dir_error =
                    Some(i18n.fmt(AppSettingsKey::logging_dir_invalid(err_msg.as_str())));
            }
        }
        cx.notify();
    }

    fn publish_and_save_recent_workspaces(&mut self, cx: &mut Context<Self>) {
        self.workspace_hub
            .set_recent_workspaces(self.state.recent_workspaces.clone());
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.last_seen_recent_workspaces_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_recent_workspaces_revision();
                next_rev = shared.recent_workspaces_revision;
            });
            self.last_seen_recent_workspaces_rev = next_rev;
        }
        self.schedule_recent_workspaces_save(cx);
    }

    fn schedule_recent_workspaces_save(&mut self, cx: &mut Context<Self>) {
        self.recent_workspaces_dirty = true;
        let store = self.state.config_store.clone();
        let snapshot = self.state.recent_workspaces.clone();
        self.recent_workspaces_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let saved = cx
                .background_executor()
                .spawn(async move { store.save_recent_workspaces(&snapshot) })
                .await;
            match saved {
                Ok(()) => {
                    let _ = this.update(cx, |wb, _| {
                        wb.recent_workspaces_dirty = false;
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to save Pawsh recent_workspaces.json");
                }
            }
        }));
    }

    /// Tracks normal window dimensions & maximized state on live bounds changes, persisting
    /// memorized startup dimensions with a 600ms debounce when `RememberLast` mode is active.
    pub(crate) fn on_window_bounds_observed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.force_closing || self.quake_controller.visor_active {
            return;
        }
        let Some((w, h, maximized)) =
            capture_normal_window_size(window, self.last_normal_window_size)
        else {
            return;
        };
        self.last_normal_window_size = (w, h);
        if self.state.config.window.startup_size_mode
            != pawsh_config::WindowStartupSizeMode::RememberLast
        {
            return;
        }
        if !self
            .state
            .config
            .window
            .record_remembered_size(w, h, maximized)
        {
            return;
        }
        self.window_size_dirty = true;
        self.schedule_remembered_window_size_save(cx);
        if self.state.settings_open
            && self.state.active_settings_tab == crate::core_settings::TAB_WORKSPACE
        {
            cx.notify();
        }
    }

    fn schedule_remembered_window_size_save(&mut self, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();
        self.window_size_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            let save_res = cx
                .background_executor()
                .spawn(async move { store.save_config(&config) })
                .await;
            match save_res {
                Ok(()) => {
                    let _ = this.update(cx, |wb, _| {
                        wb.window_size_dirty = false;
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to persist memorized window size to config.toml");
                }
            }
        }));
    }

    /// Synchronously captures and flushes any memorized starting window size to `config.toml`
    /// before the window closes or drops.
    pub fn flush_remembered_window_size_sync(&mut self, window: Option<&Window>) {
        if self.state.config.window.startup_size_mode
            == pawsh_config::WindowStartupSizeMode::RememberLast
            && !self.quake_controller.visor_active
            && let Some(win) = window
            && let Some((w, h, maximized)) =
                capture_normal_window_size(win, self.last_normal_window_size)
        {
            self.last_normal_window_size = (w, h);
            if self
                .state
                .config
                .window
                .record_remembered_size(w, h, maximized)
            {
                self.window_size_dirty = true;
            }
        }

        if !self.window_size_dirty {
            return;
        }
        self.window_size_save_task = None;
        if let Err(err) = self.state.config_store.save_config(&self.state.config) {
            tracing::warn!(%err, "failed to flush memorized window size before close");
        } else {
            self.window_size_dirty = false;
        }
    }

    /// Applies the configured starting window size immediately to the live window.
    pub(crate) fn apply_startup_size_to_window(&mut self, window: &mut Window) {
        if self.quake_controller.visor_active {
            return;
        }
        let (w, h, want_maximized) = self.state.config.window.resolved_startup_size();
        let target = size(px(f32::from(w)), px(f32::from(h)));
        if want_maximized {
            if !window.is_maximized() {
                pawsh_ui::window_chrome::toggle_window_maximize(window);
            }
        } else {
            if window.is_maximized() {
                pawsh_ui::window_chrome::toggle_window_maximize(window);
            }
            window.resize(target);
            self.last_normal_window_size = (w, h);
        }
    }

    /// Synchronously flushes any pending recent/pinned workspace folders to disk before exit.
    pub fn flush_recent_workspaces_sync(&mut self) {
        if !self.recent_workspaces_dirty {
            return;
        }
        self.recent_workspaces_save_task = None;
        if let Err(err) = self
            .state
            .config_store
            .save_recent_workspaces(&self.state.recent_workspaces)
        {
            tracing::warn!(%err, "failed to flush recent_workspaces.json before close");
        } else {
            self.recent_workspaces_dirty = false;
        }
    }

    fn flush_workspace_state_sync_excluding(
        &mut self,
        excluded_window_id: WindowId,
        window: &Window,
    ) {
        self.flush_remembered_window_size_sync(Some(window));
        self.flush_recent_workspaces_sync();
        if !self.state.config.workspace.restore_workspace {
            return;
        }
        self.workspace_hub
            .remove_window_snapshot(excluded_window_id);
        let ws = self
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        if let Err(err) = self.state.config_store.save_workspace_state(&ws) {
            tracing::warn!(%err, "failed to flush workspace.json after removing closed window");
        }
    }

    fn collect_sessions_for_close_confirm(
        &self,
        intent: CloseConfirmIntent,
        self_window: AnyWindowHandle,
        cx: &gpui_kit::App,
    ) -> Vec<close_confirm::CloseConfirmSessionItem> {
        match intent {
            CloseConfirmIntent::CloseWindow => self.state.active_sessions_for_close_confirm(),
            CloseConfirmIntent::QuitApp => {
                let mut out = self.state.active_sessions_for_close_confirm();
                for (_, wb_entity) in other_workbench_windows(self_window, cx) {
                    let wb = wb_entity.read(cx);
                    out.extend(wb.state.active_sessions_for_close_confirm());
                }
                out
            }
        }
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
        let Some(tab_idx) = self.state.tabs.iter().position(|t| t.id == active_id) else {
            return;
        };
        if self.state.tabs[tab_idx].is_plugin_view()
            || self.state.tabs[tab_idx].layout.pane_count() <= 1
        {
            return;
        }

        let focused = self.state.tabs[tab_idx].focused_pane;
        let placeholder = LayoutNode::leaf(focused, SessionId::new());
        let old_layout = std::mem::replace(&mut self.state.tabs[tab_idx].layout, placeholder);
        let Some((extracted, Some(remaining))) = old_layout.remove_and_extract(focused) else {
            return;
        };
        self.state.tabs[tab_idx].layout = remaining;
        if let Some((next_focus, _)) = layout_leaves(&self.state.tabs[tab_idx].layout)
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
        self.state.tabs.insert(tab_idx + 1, new_tab);
        self.state.active_tab = new_tab_id;
        self.state.zoomed_pane = None;

        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_workspace_hub();
        self.sync_window_title(window);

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
    }

    // --- P2.6 Window Modes (Always on Top & Quake Visor) ---

    pub(super) fn toggle_always_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.state.always_on_top;
        self.state.always_on_top = next;
        self.state.config.window.always_on_top = next;
        window_modes::apply_always_on_top(window, next, &self.window_alive, cx);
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
        let can_hide = Self::quake_can_hide_completely(cx);
        window_modes::apply_quake_window_geometry(
            window,
            &self.state.config.window.quake,
            visible,
            can_hide,
            Some(&self.quake_controller.saved_macos_collection_behavior),
            &self.window_alive,
            cx,
        );
    }

    /// Enables or disables Quake visor mode on this window, saving/restoring normal window
    /// bounds, synchronizing the OS global hotkey, and updating window level & geometry.
    pub(crate) fn set_quake_enabled(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if enabled {
            if !self.quake_controller.visor_active
                && self.quake_controller.saved_normal_bounds.is_none()
            {
                self.quake_controller.saved_normal_bounds =
                    Some(persisted_bounds_from_window(window));
            }
            self.state.config.window.quake.enabled = true;
            self.quake_controller.visor_active = true;
            self.quake_controller.mark_shown(Instant::now());
            self.sync_quake_global_hotkey(window, cx);
            self.apply_quake_layout(window, true, cx);
        } else {
            let was_visor = self.quake_controller.visor_active;
            self.state.config.window.quake.enabled = false;
            self.quake_controller.visor_active = false;
            self.quake_controller.visible = true;
            self.quake_controller.keep_open_pinned = false;
            self.quake_controller.saved_pre_zen_layout = None;
            self.sync_quake_global_hotkey(window, cx);
            if was_visor {
                let saved = self.quake_controller.saved_normal_bounds.take();
                window_modes::restore_normal_window_geometry(
                    window,
                    saved,
                    self.state.always_on_top,
                    Some(&self.quake_controller.saved_macos_collection_behavior),
                    &self.window_alive,
                    cx,
                );
            } else {
                // If Quake mode was disabled from a secondary window, also exit visor mode on
                // whichever sibling window currently owns the Quake visor.
                let other_visors: Vec<(AnyWindowHandle, Entity<Self>)> =
                    other_workbench_windows(window.window_handle(), cx)
                        .into_iter()
                        .filter(|(_, wb)| wb.read(cx).quake_controller.visor_active)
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
        if self.quake_controller.should_debounce_toggle(now) {
            return self.quake_controller.visible;
        }
        if !self.state.config.window.quake.enabled || !self.quake_controller.visor_active {
            self.set_quake_enabled(true, window, cx);
            self.schedule_debounced_save(cx);
            cx.notify();
            return true;
        }
        let _ = self.sync_quake_global_hotkey(window, cx);
        let currently_hidden = !self.quake_controller.visible
            || window_modes::is_native_window_hidden_or_minimized(window);
        let next_visible = currently_hidden;
        if next_visible {
            self.quake_controller.mark_shown(now);
            self.apply_quake_layout(window, true, cx);
        } else {
            self.quake_controller.visible = false;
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
        if self.quake_controller.visor_active
            && (!self.quake_controller.visible
                || window_modes::is_native_window_hidden_or_minimized(window))
        {
            self.quake_controller.mark_shown(Instant::now());
            self.apply_quake_layout(window, true, cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    // --- P0.7 External Configuration Hot-Reload ---

    pub(super) fn apply_external_config_watch_event(
        &mut self,
        event: &SharedConfigWatchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SharedConfigWatchEvent::ConfigReloaded { revision, config } => {
                let next_cfg = config.clamped();
                let prev_locale = self.state.config.ui.locale;
                let prev_plugins = self.state.config.plugins.clone();
                let prev_always_on_top = self.state.config.window.always_on_top;
                let prev_quake = self.state.config.window.quake.clone();

                self.suppress_config_saved_event = true;
                self.state.config = next_cfg;
                self.state.base_font_size = self.state.config.terminal.font_size;
                self.state.terminal_ui.bold_as_bright = self.state.config.terminal.bold_as_bright;
                self.state
                    .terminal_ui
                    .sync_inputs_from_terminal(&self.state.config.terminal);
                self.state.always_on_top = self.state.config.window.always_on_top;

                self.last_sync_config_hash = None;
                self.last_sync_baseline_config = Some(self.state.config.clone());
                let _ = self
                    .settings_snapshot_mirror
                    .write()
                    .update_lazy(self.state.config.clone());

                // Live-apply logging & updater preferences.
                self.log_runtime
                    .set_enabled(self.state.config.logging.enabled);
                self.log_runtime.set_level(self.state.config.logging.level);
                self.log_runtime.update_rotation(&self.state.config.logging);
                match self.log_runtime.set_log_dir(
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
                self.updater.update_settings(&self.state.config.update);

                let mut follow = VecDeque::new();
                if self.state.config.ui.locale != prev_locale {
                    let resolved = self.state.config.ui.resolved_locale();
                    self.sync_active_locale(resolved, true, &mut follow, window, cx);
                }
                if self.should_poll_foreground_process() {
                    self.fg_cmd_poll_notify.notify_one();
                }

                // Apply plugin enable/disable diffs and per-plugin config updates.
                let descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
                for desc in descriptors {
                    let pid_str = desc.manifest.id.as_str();
                    let was_enabled =
                        prev_plugins.is_enabled(pid_str, desc.manifest.enabled_by_default);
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
                        self.plugin_host
                            .notify_config_changed(&PluginId::from(pid_str.as_str()), &val);
                    }
                }

                self.state
                    .workspace_ui
                    .sync_inputs_from_window(&self.state.config.window);
                if self.state.always_on_top != prev_always_on_top {
                    window_modes::apply_always_on_top(
                        window,
                        self.state.always_on_top,
                        &self.window_alive,
                        cx,
                    );
                }
                if self.state.config.window.quake != prev_quake {
                    let now_enabled = self.state.config.window.quake.enabled;
                    if now_enabled != prev_quake.enabled {
                        if now_enabled {
                            if self.quake_controller.visor_active
                                || !any_other_workbench_visor_active(window.window_handle(), cx)
                            {
                                self.set_quake_enabled(true, window, cx);
                            }
                        } else {
                            self.set_quake_enabled(false, window, cx);
                        }
                    } else if self.quake_controller.visor_active {
                        self.sync_quake_global_hotkey(window, cx);
                        let geom_changed = self.state.config.window.quake.edge != prev_quake.edge
                            || self.state.config.window.quake.height_percent
                                != prev_quake.height_percent
                            || self.state.config.window.quake.width_percent
                                != prev_quake.width_percent
                            || self.state.config.window.quake.edge_margin_px
                                != prev_quake.edge_margin_px
                            || self.state.config.window.quake.monitor != prev_quake.monitor;
                        if geom_changed && self.quake_controller.visible {
                            self.quake_controller.mark_shown(Instant::now());
                            self.apply_quake_layout(window, true, cx);
                        }
                    }
                } else if self.quake_controller.visor_active {
                    self.sync_quake_global_hotkey(window, cx);
                }
                self.sessions
                    .set_scrollback_all(self.state.config.terminal.scrollback_lines);
                self.resync_keybindings(cx);
                self.refresh_appearance(window, cx);
                self.refresh_highlighter(cx);
                self.refresh_environment_styles(cx);
                self.sync_all_session_watermarks(cx);
                self.sync_all_pane_scrollbars(cx);
                self.sync_window_title(window);
                self.broadcast_host_event(
                    &HostEvent::ConfigReloadedExternally {
                        revision: *revision,
                    },
                    &mut follow,
                    window,
                    cx,
                );
                self.broadcast_host_event(&HostEvent::AppearanceChanged, &mut follow, window, cx);
                self.broadcast_host_event(
                    &HostEvent::TerminalConfigChanged,
                    &mut follow,
                    window,
                    cx,
                );
                if !follow.is_empty() {
                    self.dispatch_host_actions(follow.into(), window, cx);
                }
                self.suppress_config_saved_event = false;
                tracing::info!(
                    revision = *revision,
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
                self.plugin_host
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
            SharedConfigWatchEvent::ReloadFailed { path, error } => {
                tracing::error!(
                    path = %path.display(),
                    %error,
                    "external configuration hot-reload failed; keeping active settings"
                );
                let i18n = self.i18n_snapshot();
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("config.toml");
                let msg = i18n.fmt(WorkbenchKey::config_reload_failed(
                    file_name,
                    error.as_str(),
                ));
                let notice_sid = self
                    .state
                    .active_pane_and_session()
                    .map_or_else(SessionId::new, |(_, sid)| sid);
                self.show_session_notice(notice_sid, SessionNotice::warning(msg, 6500), cx);
            }
        }
    }

    fn tab_id_for_pane(&self, pane_id: PaneId) -> Option<TabId> {
        self.state
            .tabs
            .iter()
            .find(|t| !t.is_plugin_view() && t.layout.session_for_pane(pane_id).is_some())
            .map(|t| t.id)
    }

    fn tab_and_pane_for_session(&self, session_id: SessionId) -> Option<(TabId, PaneId)> {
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
        self.pane_views.get(&pane_id).cloned()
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
            if let Some(pane) = self.pane_views.get(&pane_id) {
                let wm = self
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
        let active = self.ui_extensions.has_pane_scrollbar();
        let inset = self.ui_extensions.pane_scrollbar_inset_px();
        let has_overlays = self.ui_extensions.has_pane_overlays();
        let search_available = self.is_search_plugin_active();
        for pane in self.pane_views.values() {
            pane.update(cx, |p, cx| {
                p.set_custom_scrollbar(active, inset, cx);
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

    /// Synchronizes the native OS window title with the active tab and optional running command.
    pub(super) fn sync_window_title(&mut self, window: &mut Window) {
        let title = self.state.active_window_title();
        window.set_window_title(&title);
        a11y::sync_window_root_title(&mut self.a11y, &title);
    }

    fn handle_window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.force_closing {
            return true;
        }
        if self.close_confirm_open {
            return false;
        }
        if self.state.config.ui.window_close_behavior == WindowCloseBehavior::ExitImmediately
            || self.state.active_sessions_for_close_confirm().is_empty()
        {
            let has_other_windows = self.workspace_hub.window_count() > 1;
            if has_other_windows {
                self.workspace_hub.unregister_window(self.state.window_id);
                self.flush_workspace_state_sync_excluding(self.state.window_id, window);
            } else {
                self.flush_workspace_state_sync(window);
                self.workspace_hub.unregister_window(self.state.window_id);
            }
            self.force_closing = true;
            tracing::info!(
                window_id = %self.state.window_id,
                open_tabs = self.state.tabs.len(),
                has_other_windows,
                "closing Pawsh window"
            );
            self.window_alive.store(false, Ordering::Release);
            self.system_tray.remove_tray_icon();
            self.bump_shared_ui_revision(cx);
            backdrop_blur::remove_window_backdrop_blur(window, cx);
            self.observer_bridge.detach_all();
            self.sessions.close_all();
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
        if self.force_closing
            || self.state.config.ui.window_close_behavior == WindowCloseBehavior::ExitImmediately
            || self
                .collect_sessions_for_close_confirm(intent, window.window_handle(), cx)
                .is_empty()
        {
            self.perform_window_close(intent, window, cx);
            return;
        }
        if self.close_confirm_open {
            return;
        }
        self.open_close_confirm(intent, window, cx);
    }

    fn open_close_confirm(
        &mut self,
        intent: CloseConfirmIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_confirm_intent = intent;
        self.close_confirm_remember = false;
        self.close_confirm_open = true;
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
            &mut self.a11y,
            &i18n.msg(title_key),
            &i18n.msg(WorkbenchKey::CloseConfirmDontAskAgain),
            &i18n.msg(WorkbenchKey::CloseConfirmCancel),
            &i18n.msg(confirm_key),
        );
        if self.ui_extensions.has_modifier_observers() {
            let actions = self.ui_extensions.dispatch_modifier_gesture_cancel(
                ModifierCancelReason::WindowBlur,
                window,
                cx,
            );
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
        let now = cx.background_executor().now();
        self.close_confirm_motion.sync_overlay_policy(&self.motion);
        self.close_confirm_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Dismisses the close-window confirmation modal without closing the window.
    pub(super) fn cancel_close_confirm(&mut self, cx: &mut Context<Self>) {
        if !self.close_confirm_open {
            return;
        }
        self.close_confirm_open = false;
        self.close_confirm_remember = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.a11y,
            a11y::FOCUS_SCOPE_CLOSE_CONFIRM,
            a11y::A11Y_NODE_CLOSE_CONFIRM_DIALOG,
        );
        let now = cx.background_executor().now();
        self.close_confirm_motion.set_open_at(false, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    /// Confirms window close (or app quit), synchronously flushing any "Don't ask again"
    /// preference before closing sessions and removing the window.
    pub(super) fn confirm_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_confirm_remember {
            self.state.config.ui.window_close_behavior = WindowCloseBehavior::ExitImmediately;
            if let Err(err) = self.state.config_store.save_config(&self.state.config) {
                tracing::warn!(%err, "failed to flush ExitImmediately close behavior before exit");
            }
        }
        self.close_confirm_open = false;
        self.close_confirm_remember = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.a11y,
            a11y::FOCUS_SCOPE_CLOSE_CONFIRM,
            a11y::A11Y_NODE_CLOSE_CONFIRM_DIALOG,
        );
        let intent = self.close_confirm_intent;
        self.perform_window_close(intent, window, cx);
    }

    fn perform_window_close(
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
        self.force_closing = true;
        self.system_tray.remove_tray_icon();
        backdrop_blur::remove_window_backdrop_blur(window, cx);
        match intent {
            CloseConfirmIntent::CloseWindow => {
                let has_other_windows = self.workspace_hub.window_count() > 1;
                if has_other_windows {
                    self.workspace_hub.unregister_window(self.state.window_id);
                    self.workspace_hub
                        .remove_window_snapshot(self.state.window_id);
                    self.flush_workspace_state_sync_excluding(self.state.window_id, window);
                } else {
                    self.flush_workspace_state_sync(window);
                    self.workspace_hub.unregister_window(self.state.window_id);
                }
                self.window_alive.store(false, Ordering::Release);
                self.bump_shared_ui_revision(cx);
                self.sessions.close_all();
                window.remove_window();
            }
            CloseConfirmIntent::QuitApp => {
                let self_window: AnyWindowHandle = window.window_handle();
                if self.state.config.workspace.restore_workspace {
                    for (_, wb_entity) in other_workbench_windows(self_window, cx) {
                        let wb = wb_entity.read(cx);
                        if wb.state.window_id != self.state.window_id {
                            let tab_org = wb
                                .plugin_host
                                .services()
                                .get::<Arc<dyn TabOrganizationProvider>>()
                                .map(|p| p.snapshot());
                            let bounds =
                                wb.state.config.workspace.restore_window_bounds.then(|| {
                                    pawsh_config::WindowBoundsState {
                                        x: f32::from(wb.last_window_bounds.origin.x),
                                        y: f32::from(wb.last_window_bounds.origin.y),
                                        width: f32::from(wb.last_window_bounds.size.width)
                                            .max(720.0),
                                        height: f32::from(wb.last_window_bounds.size.height)
                                            .max(480.0),
                                        maximized: false,
                                        fullscreen: false,
                                        display_id: None,
                                    }
                                });
                            let snap = capture_window_snapshot(&wb.state, bounds, tab_org.as_ref());
                            self.workspace_hub
                                .update_window_snapshot(wb.state.window_id, snap);
                        }
                    }
                }
                self.flush_workspace_state_sync(window);
                self.workspace_hub.unregister_window(self.state.window_id);
                self.bump_shared_ui_revision(cx);
                self.plugin_host.shutdown_all();
                self.sessions.close_all();
                self.log_runtime.flush();
                cx.quit();
            }
        }
    }

    fn make_close_confirm_callback(cx: &mut Context<Self>) -> CloseConfirmCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, app| {
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                let _ = weak.update(app, |wb, cx| match action {
                    CloseConfirmAction::Cancel => wb.cancel_close_confirm(cx),
                    CloseConfirmAction::ToggleRemember => {
                        wb.close_confirm_remember = !wb.close_confirm_remember;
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

        if let Err(err) = self.state.config_store.save_config(&next_cfg) {
            tracing::warn!(%err, "failed to persist synced config.toml");
        }

        self.suppress_config_saved_event = true;
        self.state.config = next_cfg;
        self.state.base_font_size = self.state.config.terminal.font_size;
        self.state.terminal_ui.bold_as_bright = self.state.config.terminal.bold_as_bright;
        self.state
            .terminal_ui
            .sync_inputs_from_terminal(&self.state.config.terminal);

        self.last_sync_config_hash = None;
        self.last_sync_baseline_config = Some(self.state.config.clone());
        let _ = self
            .settings_snapshot_mirror
            .write()
            .update_lazy(self.state.config.clone());
        if self.should_poll_foreground_process() {
            self.fg_cmd_poll_notify.notify_one();
        }

        let mut follow = VecDeque::new();
        if self.state.config.ui.locale != prev_locale {
            self.apply_locale_setting(self.state.config.ui.locale, &mut follow, window, cx);
        }

        // Apply plugin enable/disable diffs (never disabling `pawsh.cloud_sync` mid-pull).
        let descriptors = self.plugin_host.descriptors(&self.state.config.plugins);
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
                self.plugin_host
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
            self.plugin_host
                .notify_config_changed(&PluginId::from("pawsh.themes"), &empty);
        }

        self.sessions
            .set_scrollback_all(self.state.config.terminal.scrollback_lines);
        self.refresh_appearance(window, cx);
        self.refresh_highlighter(cx);
        self.refresh_environment_styles(cx);
        self.sync_all_session_watermarks(cx);
        self.sync_all_pane_scrollbars(cx);
        self.sync_window_title(window);
        self.broadcast_host_event(&HostEvent::AppearanceChanged, &mut follow, window, cx);
        self.broadcast_host_event(&HostEvent::TerminalConfigChanged, &mut follow, window, cx);
        self.bump_shared_appearance_revision(cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.suppress_config_saved_event = false;
        cx.notify();
    }

    fn handle_control_event_batch(
        &mut self,
        batch: Vec<(SessionId, SessionControlEvent)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut needs_notify = false;
        let mut hub_dirty = false;
        let mut title_dirty = false;
        let mut follow = VecDeque::new();

        for (session_id, ev) in batch {
            match ev {
                SessionControlEvent::StateChanged(new_state) => {
                    let mut cleared_running_cmd = false;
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
                            meta.last_submitted_remote_command = None;
                            if meta.last_broadcast_running_command.take().is_some() {
                                cleared_running_cmd = true;
                            }
                            if meta.running_command.take().is_some() {
                                title_dirty = true;
                            }
                        }
                        meta.connection_state = new_state.clone();
                        if matches!(new_state, ConnectionState::Connected)
                            && meta.target.is_local()
                            && !meta.has_osc133
                            && self.should_poll_foreground_process()
                        {
                            self.fg_cmd_poll_notify.notify_one();
                        }
                        needs_notify = true;
                        hub_dirty = true;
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
                    for desktop in self.desktop_pane_views.values() {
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
                            .plugin_host
                            .hook_mask()
                            .is_active(HookFlags::ON_COMMAND_FINISHED);
                        if a11y_active || plugin_wants {
                            let tab_pane = self.tab_and_pane_for_session(session_id);
                            if plugin_wants && tab_pane.is_some() {
                                // Flush any completed output lines into observers (e.g. `pawsh.ai`) BEFORE
                                // broadcasting `CommandFinished` so failed command diagnosis captures the full tail.
                                self.drain_observer_lines(window, cx);
                            }
                            let (command, duration_ms, cwd) = match self.sessions.get(session_id) {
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
                                    let dur = block.and_then(|b| b.duration_ms).unwrap_or(0);
                                    let cwd = block
                                        .and_then(|b| b.cwd.clone())
                                        .or_else(|| engine.cwd().map(ToOwned::to_owned));
                                    (cmd, dur, cwd)
                                }),
                                None => (prev_running_cmd.unwrap_or_default(), 0, None),
                            };
                            if a11y_active {
                                let cmd_opt =
                                    (!command.trim().is_empty()).then_some(command.as_str());
                                let _ = self.a11y.terminal_mut().announce_command_finished(
                                    cmd_opt,
                                    exit_code,
                                    unix_epoch_ms(),
                                );
                                let _ = self.a11y.flush_announcements();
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
                                        duration_ms,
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
                    if self.ui_extensions.has_pane_overlays() {
                        needs_notify = true;
                    }
                }
                SessionControlEvent::BackgroundActivity => {
                    if self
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
                    self.show_session_notice(session_id, notice, cx);
                    needs_notify = true;
                }
                SessionControlEvent::Bell => {
                    window_modes::play_audio_bell(&self.state.config.terminal.audio_bell);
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
                            let update = TerminalProgressUpdate {
                                state: api_state,
                                progress: prog.progress,
                            }
                            .clamped();
                            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                                meta.progress = (update.state != TerminalProgressState::Hidden)
                                    .then_some(update);
                            }
                            let tab_pane = self.tab_and_pane_for_session(session_id);
                            if let Some((tid, _)) = tab_pane {
                                if update.state == TerminalProgressState::Hidden {
                                    self.state.tab_progress.remove(&tid);
                                } else {
                                    self.state.tab_progress.insert(tid, update);
                                }
                                if tid == self.state.active_tab {
                                    window_modes::apply_taskbar_progress(window, update);
                                }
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
                                    .a11y
                                    .terminal_mut()
                                    .announce_notification(&notif, unix_epoch_ms());
                                let _ = self.a11y.flush_announcements();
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
                        None => {
                            self.broadcast_host_event(
                                &HostEvent::SessionTransportEvent(plugin_ev),
                                &mut follow,
                                window,
                                cx,
                            );
                            needs_notify = true;
                        }
                    }
                }
                SessionControlEvent::Exited { code } => {
                    let should_auto_close =
                        self.auto_close_sessions.remove(&session_id) && code == Some(0);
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
                                self.observer_bridge.cleanup_session(session_id);
                                self.session_workers_map.write().remove(&session_id);
                                self.search_overlay_store.remove(session_id);
                                self.command_line_tracker.remove_session(session_id);
                                self.sessions.close_session(session_id);
                                self.state.sessions.remove(&session_id);
                                self.force_closing = true;
                                self.system_tray.remove_tray_icon();
                                self.window_alive.store(false, Ordering::Release);
                                self.workspace_hub.unregister_window(self.state.window_id);
                                self.workspace_hub
                                    .remove_window_snapshot(self.state.window_id);
                                if !self.ephemeral_exec_window {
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
                    }
                    for desktop in self.desktop_pane_views.values() {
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
                    if let Some(meta) = self.state.sessions.get_mut(&session_id)
                        && !matches!(meta.connection_state, ConnectionState::Connected)
                    {
                        meta.connection_state = next.clone();
                        if meta.running_command.take().is_some() {
                            title_dirty = true;
                        }
                        needs_notify = true;
                        hub_dirty = true;
                    }
                    for desktop in self.desktop_pane_views.values() {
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

impl Focusable for PawshWorkbench {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PawshWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target_rem = px(pawsh_ui::BASE_UI_REM_PX * self.state.config.ui.resolved_ui_scale());
        if window.rem_size() != target_rem {
            window.set_rem_size(target_rem);
        }
        if !self.a11y_window_attached {
            self.a11y.attach_gpui_window(window);
            self.a11y_window_attached = true;
        }
        self.ensure_workbench_focus(window, cx);
        self.last_window_bounds = window.bounds();
        self.last_viewport_size = window.viewport_size();
        self.native_hwnd = window_drag::resolve_window_native_hwnd(window);
        if self.refresh_a11y_active_hint() {
            self.sync_active_terminal_a11y(cx);
        }
        let sink = Self::make_action_sink(cx);
        let search_cb = Self::make_settings_search_callback(cx);
        let term_cb = Self::make_terminal_settings_callback(cx);
        let kb_cb = Self::make_keybindings_settings_callback(cx);
        let plugins_cb = Self::make_plugins_settings_callback(cx);
        let ws_cb = Self::make_workspace_settings_callback(cx);
        let update_cb = Self::make_update_settings_callback(cx);
        let update_snap = self.updater.snapshot();
        let reduce_motion = cx.reduce_motion();

        // Advance presence & page-transition controllers for this frame (0 frames when settled or Off).
        let settings_progress = self
            .settings_motion
            .tick_with_cx(window, cx, &self.motion, true);
        let settings_phase = self.settings_motion.phase();
        let close_confirm_progress =
            self.close_confirm_motion
                .tick_with_cx(window, cx, &self.motion, true);
        let close_confirm_phase = self.close_confirm_motion.phase();
        let command_guard_progress =
            self.command_guard_motion
                .tick_with_cx(window, cx, &self.motion, true);
        let command_guard_phase = self.command_guard_motion.phase();
        let popover_progress = self.popover_slot.tick_with_cx(window, cx, &self.motion);
        let overlay_progress = self.overlay_slot.tick_with_cx(window, cx, &self.motion);
        let notice_progress = self.notice_slot.tick_with_cx(window, cx, &self.motion);

        // Advance smooth-scroll on animating visible panes BEFORE building overlays or
        // WorkspaceRenderView so Command Blocks, Minimap, and TerminalCanvas read the exact
        // same frame snapshot & sub-pixel offset (0-frame lag).
        let has_pane_overlays = self.ui_extensions.has_pane_overlays();
        let has_custom_scrollbar = self.ui_extensions.has_pane_scrollbar();
        if has_pane_overlays || has_custom_scrollbar {
            let active_leaf_panes: Vec<PaneId> =
                self.state.active_tab_ref().map_or_default(|tab| {
                    tab.terminal_leaves()
                        .into_iter()
                        .map(|(pid, _)| pid)
                        .collect()
                });
            for pid in active_leaf_panes {
                if let Some(pane_entity) = self.pane_views.get(&pid).cloned()
                    && pane_entity.read(cx).is_scroll_animating()
                {
                    pane_entity.update(cx, |p, cx| {
                        let _ = p.advance_scroll_for_frame(window, cx);
                    });
                }
            }
        }

        // Build lightweight read-only workspace view once per workbench chrome render,
        // reusing cached i18n snapshot, tab/session summaries, and keybinding conflicts.
        self.refresh_i18n_snapshot();
        self.ensure_active_session_cached();
        self.ensure_workspace_summaries_cached();
        let active_cursor = self.build_active_cursor_context(cx);
        let active_env_style = self.resolve_active_env_style();
        let active_settings_tab =
            resolve_active_settings_tab(&self.state.active_settings_tab, &self.ui_extensions)
                .to_string();

        if settings_phase.is_mounted() {
            if self.settings_page_transition.current().as_str() != active_settings_tab.as_str() {
                self.settings_page_transition
                    .snap_to(active_settings_tab.clone());
            }
            self.settings_page_transition
                .tick_with_cx(window, cx, &self.motion);
        }

        let i18n: &Arc<I18nSnapshot> = &self.cached_i18n;
        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.theme,
            motion: &self.motion,
            i18n,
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
            reduce_motion,
            commands: self.plugin_host.commands(),
            quick_connect: self.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.cached_plugin_descriptors,
            services: self.plugin_host.services(),
        };

        // 1. Core Titlebar (38px normal / 30px compact) + Plugin Slots + Environment Isolation tint/badge
        let chrome_layout = self.current_chrome_layout();
        let local_profiles_open = self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES);
        let titlebar_update_badge =
            resolve_titlebar_update_badge(&update_snap, &self.state.config.update);
        let titlebar = if chrome_layout.show_tab_bar {
            Some(titlebar::render_core_titlebar_with_drag(
                &view,
                &mut self.ui_extensions,
                window,
                local_profiles_open,
                window.is_maximized(),
                self.state.always_on_top,
                self.quake_controller.visor_active,
                &self.state.tab_progress,
                titlebar_update_badge.as_ref(),
                self.core_tab_drag_indicator,
                &sink,
            ))
        } else {
            self.workspace_hub
                .update_window_tab_slots(self.state.window_id, Vec::new());
            None
        };

        // 2. Active Plugin Left Sidebars & Right Drawers (0 work when none active or hidden in Quake mode)
        let (sidebars, right_drawers) = if chrome_layout.hide_sidebars {
            (Vec::new(), Vec::new())
        } else {
            (
                self.ui_extensions.render_sidebars(&view, window, &sink),
                self.ui_extensions
                    .render_right_drawers(&view, window, &sink),
            )
        };
        let drawer_animating =
            sidebars.iter().any(|s| s.is_animating) || right_drawers.iter().any(|d| d.is_animating);
        if drawer_animating != self.last_drawer_animating {
            self.last_drawer_animating = drawer_animating;
            for pane in self.pane_views.values() {
                pane.update(cx, |p, cx| p.set_sidebar_animating(drawer_animating, cx));
            }
        }

        // 3. Top & Bottom Terminal Accessory Bars (e.g. Telemetry, Multi-Window Broadcast)
        let (top_terminal_bars, bottom_terminal_bars) = if chrome_layout.hide_accessory_bars {
            (Vec::new(), Vec::new())
        } else {
            (
                self.ui_extensions
                    .render_terminal_bar(TerminalBarDock::Top, &view, &sink),
                self.ui_extensions
                    .render_terminal_bar(TerminalBarDock::Bottom, &view, &sink),
            )
        };

        // 4. Workspace Content Area: Plugin View Tab OR Terminal Layout with Per-Pane Overlays & Minimap
        let padding = self.theme.surface_style.terminal_padding;
        let term_bg = self.theme.term_bg;

        // Pre-build decorated leaf elements for the active tab before `render_workspace_layout`
        // so `render_pane_scrollbar(&mut self, ...)` can borrow `&mut self.ui_extensions` cleanly.
        let scrollbar_visual_inset = if has_custom_scrollbar {
            self.ui_extensions.pane_scrollbar_visual_width_px()
        } else {
            0.0
        };
        let mut prebuilt_leaves: HashMap<PaneId, AnyElement> = HashMap::new();
        if let Some(active_tab) = self.state.active_tab_ref()
            && active_tab.plugin_view.is_none()
        {
            let focused_pane = active_tab.focused_pane;
            for (pane_id, session_id) in active_tab.terminal_leaves() {
                if let Some(desktop_entity) = self.desktop_pane_views.get(&pane_id) {
                    let drawer_open = desktop_entity.read(cx).is_settings_drawer_open();
                    if !drawer_open {
                        prebuilt_leaves.insert(pane_id, desktop_entity.clone().into_any_element());
                        continue;
                    }
                    let (target, conn_state, live, caps, telemetry, fb_dims, tb_collapsed) = {
                        let d = desktop_entity.read(cx);
                        (
                            d.target().clone(),
                            d.connection_state().clone(),
                            d.live_settings().clone(),
                            d.capabilities(),
                            d.telemetry(),
                            d.framebuffer_dimensions(),
                            d.is_toolbar_collapsed(),
                        )
                    };
                    let protocol_controls = self.ui_extensions.render_desktop_session_controls(
                        session_id, &target, &live, &telemetry, &view, &sink,
                    );
                    let drawer_props = DesktopToolbarProps {
                        session_id,
                        target: &target,
                        state: &conn_state,
                        live: &live,
                        caps,
                        telemetry: &telemetry,
                        fb_dims,
                        toolbar_collapsed: tb_collapsed,
                        settings_open: true,
                        special_keys_open: false,
                        theme: &self.theme,
                        motion: self.motion,
                        i18n: &self.cached_i18n,
                    };
                    let weak_desktop = desktop_entity.downgrade();
                    let drawer_el = render_live_settings_drawer(
                        &drawer_props,
                        protocol_controls,
                        &sink,
                        move |_, cx| {
                            let _ = weak_desktop
                                .update(cx, |p, cx| p.set_settings_drawer_open(false, cx));
                        },
                    );
                    let wrapped = div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(desktop_entity.clone())
                        .child(drawer_el)
                        .into_any_element();
                    prebuilt_leaves.insert(pane_id, wrapped);
                    continue;
                }
                let Some(pane_entity) = self.pane_views.get(&pane_id).cloned() else {
                    continue;
                };
                let pane_context_menu = if pane_entity.read(cx).has_visible_context_menu() {
                    pane_entity.update(cx, |pane, cx| pane.render_hosted_context_menu(window, cx))
                } else {
                    None
                };
                if !has_pane_overlays && !has_custom_scrollbar && pane_context_menu.is_none() {
                    prebuilt_leaves.insert(pane_id, pane_entity.into_any_element());
                    continue;
                }

                let pane_ref = pane_entity.read(cx);
                let snap = pane_ref.snapshot().clone();
                let bounds = pane_ref.bounds();
                let cursor_rect = pane_ref.cursor_rect();
                let metrics = pane_ref.cell_metrics();
                let scroll_offset_y = pane_ref.scroll_offset_y();
                let scroll_pos_lines = pane_ref.scroll_pos_lines();
                let is_file_drag_over = pane_ref.is_file_drag_over();
                let focused = pane_id == focused_pane;

                let (overlays, custom_scrollbar) = if let Some(meta) =
                    self.state.sessions.get(&session_id)
                {
                    let pane_env = self
                        .ui_extensions
                        .resolve_environment_style_for_session(session_id, &meta.target)
                        .map(|s| s.clamped());
                    let overlay_ctx = PaneOverlayContext {
                        pane_id,
                        session_id,
                        target: &meta.target,
                        pane_bounds: bounds,
                        cursor_rect,
                        cell_width: metrics.cell_width,
                        line_height: metrics.line_height,
                        padding,
                        scroll_offset_y,
                        display_offset: snap.display_offset,
                        history_size: snap.history_size,
                        rows: snap.size.rows as usize,
                        abs_top_line: snap.abs_top_line,
                        scroll_pos_lines,
                        scrollbar_inset_px: scrollbar_visual_inset,
                        visible_blocks: &snap.visible_blocks,
                        is_focused: focused,
                        is_file_drag_over,
                        active_env_style: pane_env.as_ref(),
                    };
                    let ov = if has_pane_overlays {
                        self.ui_extensions
                            .render_pane_overlay(&overlay_ctx, &view, &sink)
                    } else {
                        Vec::new()
                    };
                    let sb = if has_custom_scrollbar {
                        self.ui_extensions
                            .render_pane_scrollbar(&overlay_ctx, &view, window, &sink)
                    } else {
                        None
                    };
                    (ov, sb)
                } else {
                    (Vec::new(), None)
                };

                let el = if overlays.is_empty()
                    && custom_scrollbar.is_none()
                    && pane_context_menu.is_none()
                {
                    pane_entity.into_any_element()
                } else {
                    let mut wrapper = div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(pane_entity)
                        .children(overlays);
                    if let Some(sb) = custom_scrollbar {
                        wrapper = wrapper.child(sb);
                    }
                    if let Some(ctx_menu) = pane_context_menu {
                        wrapper = wrapper.child(ctx_menu);
                    }
                    wrapper.into_any_element()
                };
                prebuilt_leaves.insert(pane_id, el);
            }
        }

        let ui_ext_ref = &self.ui_extensions;
        let mut render_leaf_with_overlays =
            |pane_id: PaneId, _session_id: SessionId, _focused: bool| -> AnyElement {
                prebuilt_leaves
                    .remove(&pane_id)
                    .unwrap_or_else(|| div().size_full().bg(term_bg).into_any_element())
            };

        let workspace_area: AnyElement = if let Some(active_tab) = self.state.active_tab_ref() {
            if let Some(pv) = &active_tab.plugin_view {
                let active_tab_id = active_tab.id;
                let close_tab_sink = sink.clone();
                let plugin_el = ui_ext_ref
                    .render_workspace_view_for_plugin(
                        &pv.plugin_id,
                        &pv.view_id,
                        pv.bound_session,
                        &view,
                        &sink,
                    )
                    .unwrap_or_else(|| {
                        div()
                            .size_full()
                            .bg(self.theme.window_bg)
                            .p(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div().w_full().max_w(ui_rem(360.0)).child(
                                    Card::new(&self.theme.components)
                                        .padding(16.0)
                                        .motion(self.motion)
                                        .child(
                                            EmptyState::new(
                                                i18n.msg_shared(
                                                    WorkbenchKey::PluginViewUnavailable,
                                                ),
                                                &self.theme.components,
                                            )
                                            .icon(IconName::Puzzle)
                                            .motion(self.motion)
                                            .action(
                                                i18n.msg_shared(WorkbenchKey::TooltipCloseTab),
                                                move |window, cx| {
                                                    close_tab_sink(
                                                        HostAction::CloseTab(active_tab_id),
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        ),
                                ),
                            )
                            .into_any_element()
                    });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(plugin_el)
                    .motion_enter(
                        ElementId::from(("plugin-tab-reveal", active_tab.id.as_u64())),
                        &self.motion,
                        TransitionPreset::Fade,
                    )
            } else {
                let layout_el = ui_ext_ref.render_workspace_layout(
                    &active_tab.layout,
                    active_tab.focused_pane,
                    &view,
                    &sink,
                    &mut render_leaf_with_overlays,
                );

                if let Some(el) = layout_el {
                    el
                } else if let Some(sid) =
                    active_tab.layout.session_for_pane(active_tab.focused_pane)
                {
                    div()
                        .size_full()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex()
                        .flex_col()
                        .child(render_leaf_with_overlays(
                            active_tab.focused_pane,
                            sid,
                            true,
                        ))
                        .into_any_element()
                } else {
                    div().size_full().bg(self.theme.term_bg).into_any_element()
                }
            }
        } else {
            div().size_full().bg(self.theme.term_bg).into_any_element()
        };

        // 5. Core Preferences Floating Centered Modal (presence-driven enter & click-through exit!)
        let keybinding_conflicts: &[KeybindingConflict] = if settings_phase.is_mounted() {
            &self.cached_keybinding_conflicts
        } else {
            &[]
        };
        let settings_modal = settings_phase.is_mounted().then(|| {
            let modal_motion = SettingsModalMotion {
                presence_phase: settings_phase,
                presence_progress: settings_progress,
                page_transition: &self.settings_page_transition,
            };
            render_core_settings_modal(
                &active_settings_tab,
                &modal_motion,
                &self.state.settings_search_ui,
                &self.state.terminal_ui,
                &self.state.keybindings_ui,
                &self.state.plugins_ui,
                &self.state.workspace_ui,
                self.last_normal_window_size,
                &self.state.config.keybindings,
                keybinding_conflicts,
                &self.state.config.workspace,
                &self.state.config.window,
                &self.state.config.ui,
                &self.state.config.logging,
                &self.log_runtime.log_dir(),
                &self.state.local_profiles,
                &update_snap,
                &self.state.config.update,
                &view,
                &self.ui_extensions,
                &sink,
                &search_cb,
                &term_cb,
                &kb_cb,
                &plugins_cb,
                &ws_cb,
                &update_cb,
            )
        });

        // 6. Optional Bottom Status Bar (completely omitted when `pawsh.status_bar` is disabled!)
        let bottom_bar = self.ui_extensions.render_bottom_bar(&view, &sink);

        // Publish downsampled blurred workspace snapshot before painting floating modals/popovers/toasts.
        let has_pane_context_menu = self
            .pane_views
            .values()
            .any(|p| p.read(cx).has_context_menu());
        let has_visible_pane_context_menu = self
            .pane_views
            .values()
            .any(|p| p.read(cx).has_visible_context_menu());
        let has_active_overlay = settings_phase.is_mounted()
            || self.popover_slot.rendered().is_some()
            || self.overlay_slot.rendered().is_some()
            || close_confirm_phase.is_mounted()
            || (command_guard_phase.is_mounted() && self.command_guard_pending.is_some())
            || self.notice_slot.rendered().is_some()
            || update_snap
                .should_show_toast(&self.state.config.update)
                .is_some()
            || has_visible_pane_context_menu;
        backdrop_blur::sync_window_backdrop_blur(
            &mut self.backdrop_blur_cache,
            &self.theme,
            self.state.active_tab_ref(),
            &self.pane_views,
            !sidebars.is_empty(),
            !right_drawers.is_empty(),
            bottom_bar.is_some(),
            chrome_layout,
            has_active_overlay,
            window,
            cx,
        );

        let has_interactive_overlay = (settings_phase.is_mounted() && !settings_phase.is_exiting())
            || (self.popover_slot.rendered().is_some() && !self.popover_slot.is_exiting())
            || (self.overlay_slot.rendered().is_some() && !self.overlay_slot.is_exiting())
            || (close_confirm_phase.is_mounted() && !close_confirm_phase.is_exiting())
            || (command_guard_phase.is_mounted()
                && !command_guard_phase.is_exiting()
                && self.command_guard_pending.is_some())
            || has_pane_context_menu;
        if has_interactive_overlay != self.last_has_interactive_overlay {
            self.last_has_interactive_overlay = has_interactive_overlay;
            let hwnd = self.native_hwnd;
            window.defer(cx, move |window, _cx| {
                window_modes::refresh_native_cursor_if_hovered(hwnd, window);
            });
        }

        // 7. Floating Popover & Modal Overlays via PresenceSlot (smooth click-through exits!)
        let popover_phase = self.popover_slot.phase();
        let popover_exiting = self.popover_slot.is_exiting();
        let popover_el = self.popover_slot.rendered().and_then(|rendered_id| {
            if rendered_id.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES {
                let active_local_cwd = self.active_local_working_dir(cx);
                Some(titlebar::render_local_profiles_popover(
                    &self.state.local_profiles,
                    self.state.effective_default_profile_id(),
                    &self.state.recent_workspaces,
                    &self.state.popover_working_dir,
                    active_local_cwd.as_deref(),
                    (popover_phase, popover_progress),
                    &view,
                    &sink,
                ))
            } else {
                self.ui_extensions
                    .render_overlay(rendered_id, &view, &sink)
                    .map(|el| {
                        if popover_exiting {
                            let p = popover_progress.clamp(0.0, 1.0);
                            let exit_dy = if self.motion.should_animate_overlay()
                                && self.motion.page_slide_motion
                            {
                                MotionTokens::DEFAULT.slide_sm * (1.0 - p)
                            } else {
                                0.0
                            };
                            PrepaintMotionElement::new(
                                div().absolute().inset_0().opacity(p).child(el),
                                point(px(0.0), px(exit_dy)),
                                false,
                            )
                            .into_any_element()
                        } else {
                            el
                        }
                    })
            }
        });

        let overlay_exiting = self.overlay_slot.is_exiting();
        let overlay_el = self.overlay_slot.rendered().and_then(|rendered_id| {
            self.ui_extensions
                .render_overlay(rendered_id, &view, &sink)
                .map(|el| {
                    if overlay_exiting {
                        let p = overlay_progress.clamp(0.0, 1.0);
                        let exit_dy = if self.motion.should_animate_overlay()
                            && self.motion.page_slide_motion
                        {
                            MotionTokens::DEFAULT.slide_sm * (1.0 - p)
                        } else {
                            0.0
                        };
                        PrepaintMotionElement::new(
                            div().absolute().inset_0().opacity(p).child(el),
                            point(px(0.0), px(exit_dy)),
                            false,
                        )
                        .into_any_element()
                    } else {
                        el
                    }
                })
        });

        let focused_a11y_node = self.a11y.focus_manager().focused();
        // Match CSS `:focus-visible` for button/checkbox confirmation dialogs so opening the modal
        // via mouse click does not immediately draw a keyboard focus ring on the first control.
        let close_confirm_focused_node = window
            .last_input_was_keyboard()
            .then_some(focused_a11y_node)
            .flatten();

        let close_confirm_modal = close_confirm_phase.is_mounted().then(|| {
            let active_sessions = self.collect_sessions_for_close_confirm(
                self.close_confirm_intent,
                window.window_handle(),
                cx,
            );
            let cb = Self::make_close_confirm_callback(cx);
            render_close_confirm_modal(
                self.close_confirm_intent,
                &active_sessions,
                self.close_confirm_remember,
                close_confirm_focused_node,
                (close_confirm_phase, close_confirm_progress),
                i18n,
                &self.theme,
                self.motion,
                &cb,
            )
        });

        let command_guard_modal = self
            .command_guard_pending
            .as_ref()
            .filter(|_| command_guard_phase.is_mounted())
            .map(|pending| {
                let cb = Self::make_command_guard_callback(cx);
                render_command_guard_modal(
                    pending,
                    focused_a11y_node,
                    (command_guard_phase, command_guard_progress),
                    i18n,
                    &self.theme,
                    self.motion,
                    &cb,
                )
            });

        // 8. Responsive Simultaneous Panel Clamping: guarantee the terminal viewport never
        //    crushes below `min_center_w` even when SSH sidebar + SFTP right drawer are both open.
        let vp_w: f32 = view.viewport_size.width.into();
        let vp_h: f32 = view.viewport_size.height.into();
        let min_center_w = if vp_w >= 560.0 {
            240.0
        } else {
            (vp_w * 0.45).max(160.0)
        };
        let panel_budget = (vp_w - min_center_w).max(0.0);
        let (max_left_panel_w, max_right_panel_w) =
            match (!sidebars.is_empty(), !right_drawers.is_empty()) {
                (true, true) => {
                    let left_cap = (panel_budget * 0.38).clamp(160.0, 320.0).min(panel_budget);
                    let right_cap = (panel_budget - left_cap).max(0.0);
                    (left_cap, right_cap)
                }
                (true, false) => (panel_budget.min(360.0), 0.0),
                (false, true) => (0.0, panel_budget.min(540.0)),
                (false, false) => (0.0, 0.0),
            };

        // 9. Center column: bounded top bars + workspace viewport (+ top-right toast) + bounded bottom bars
        let mut center_col = div()
            .flex_1()
            .min_w(px(min_center_w))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .relative();

        for bar in top_terminal_bars {
            center_col =
                center_col.child(div().w_full().flex_shrink_0().overflow_hidden().child(bar));
        }

        let mut viewport_box = div()
            .flex_1()
            .min_h(px(120.0))
            .min_w(px(0.0))
            .w_full()
            .overflow_hidden()
            .relative()
            .child(workspace_area);

        // Subtle non-blocking seamless reconnect / session notice toast (Feature 13).
        // Anchored top-right inside the workspace viewport (clear of Telemetry top bar,
        // Broadcast bottom bar, bottom-right Env/SCP badges, and right scrollbar).
        let center_budget_w = (vp_w - max_left_panel_w - max_right_panel_w).max(min_center_w);
        let ui_scale = (f32::from(window.rem_size()) / 16.0).clamp(0.75, 2.0);
        let toast_max_w = (center_budget_w - 30.0).clamp(180.0, 360.0 * ui_scale);
        let toast_full_w = true;
        if let Some(notice_item) = self.notice_slot.rendered().cloned() {
            let notice_phase = self.notice_slot.phase();
            let notice_exiting = self.notice_slot.is_exiting();
            let (tone, icon) = match notice_item.level {
                NoticeLevel::Info => (Tone::Accent, IconName::Info),
                NoticeLevel::Success => (Tone::Success, IconName::Check),
                NoticeLevel::Warning => (Tone::Warning, IconName::AlertTriangle),
                NoticeLevel::Error => (Tone::Danger, IconName::AlertCircle),
            };
            let weak_dismiss = cx.weak_entity();
            let mut toast = Toast::new(
                ElementId::from(("pawsh-session-notice-toast", notice_item.seq)),
                notice_item.message,
                &self.theme.components,
            )
            .tone(tone)
            .full_width(toast_full_w)
            .icon(icon)
            .close_icon(IconName::Close)
            .dismiss_tooltip(i18n.msg_shared(WorkbenchKey::TooltipDismiss))
            .presence(notice_phase, notice_progress)
            .motion(self.motion);
            if !notice_exiting {
                toast = toast.on_dismiss(move |_window, cx| {
                    let _ = weak_dismiss.update(cx, |wb, cx| {
                        wb.dismiss_active_notice(cx);
                    });
                });
            }
            let mut toast_anchor = div()
                .absolute()
                .top(px(12.0))
                .right(px(18.0))
                .max_w(px(toast_max_w))
                .when(toast_full_w, |d| d.w(px(toast_max_w)))
                .child(toast);
            if !notice_exiting {
                toast_anchor =
                    toast_anchor.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
            viewport_box = viewport_box.child(toast_anchor);
        } else if let Some(release) = update_snap.should_show_toast(&self.state.config.update) {
            let open_sink = sink.clone();
            let weak_dismiss = cx.weak_entity();
            let dismiss_ver = release.version.clone();
            let toast_msg =
                i18n.fmt_shared(AppSettingsKey::updates_toast_message(&release.version));
            let update_btn_label = i18n.msg_shared(AppSettingsKey::UpdatesToastAction);
            let update_toast = Toast::new("pawsh-update-toast", toast_msg, &self.theme.components)
                .tone(Tone::Accent)
                .full_width(toast_full_w)
                .icon(IconName::Download)
                .action(update_btn_label, move |window, cx| {
                    open_sink(
                        HostAction::OpenSettingsTab(TAB_ABOUT.to_string()),
                        window,
                        cx,
                    );
                })
                .close_icon(IconName::Close)
                .dismiss_tooltip(i18n.msg_shared(WorkbenchKey::TooltipDismiss))
                .motion(self.motion)
                .on_dismiss(move |_window, cx| {
                    let _ = weak_dismiss.update(cx, |wb, cx| {
                        wb.updater.dismiss_banner_for(&dismiss_ver);
                        cx.notify();
                    });
                });
            viewport_box = viewport_box.child(
                div()
                    .absolute()
                    .top(px(12.0))
                    .right(px(18.0))
                    .max_w(px(toast_max_w))
                    .when(toast_full_w, |d| d.w(px(toast_max_w)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(update_toast),
            );
        }

        center_col = center_col.child(viewport_box);

        if !bottom_terminal_bars.is_empty() {
            let max_bottom_h = (vp_h * 0.32).clamp(96.0, 180.0);
            let mut bottom_wrap = div()
                .w_full()
                .flex_shrink_0()
                .max_h(px(max_bottom_h))
                .overflow_hidden()
                .flex()
                .flex_col();
            for bar in bottom_terminal_bars {
                bottom_wrap = bottom_wrap.child(bar);
            }
            center_col = center_col.child(bottom_wrap);
        }

        // Assemble main workspace row: clamped left sidebars + center column + clamped right drawers
        let mut workspace_row = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .overflow_hidden()
            .relative();

        for sb in sidebars {
            workspace_row = workspace_row.child(
                div()
                    .h_full()
                    .max_w(px(max_left_panel_w))
                    .flex_shrink(1.0)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(sb.element),
            );
        }

        workspace_row = workspace_row.child(center_col);

        for rd in right_drawers {
            workspace_row = workspace_row.child(
                div()
                    .h_full()
                    .max_w(px(max_right_panel_w))
                    .flex_shrink(1.0)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(rd.element),
            );
        }

        // Root window container with Core + dynamic plugin GPUI action bindings
        let opaque_mode = self.theme.surface_style.backdrop_mode == BackdropMode::Opaque;
        let drag_release_wb = cx.weak_entity();
        let drag_release_bridge = canvas(
            |_, _, _| {},
            move |_bounds, (), window, _cx| {
                let wb_bubble = drag_release_wb.clone();
                let wb_capture = drag_release_wb;
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| match phase {
                    DispatchPhase::Capture => {
                        let wb_cleanup = wb_capture.clone();
                        window.defer(cx, move |_window, cx| {
                            let _ = wb_cleanup.update(cx, |wb, cx| {
                                if wb.active_tab_drag.is_some() && !cx.has_active_drag() {
                                    wb.cancel_active_tab_drag(cx);
                                }
                            });
                        });
                    }
                    DispatchPhase::Bubble => {
                        if ev.button == MouseButton::Left && cx.has_active_drag() {
                            let pos = ev.position;
                            let wb_fin = wb_bubble.clone();
                            let _ = wb_fin.update(cx, |wb, cx| {
                                if wb.active_tab_drag.is_some() {
                                    wb.complete_tab_drag_on_mouse_up(pos, window, cx);
                                }
                            });
                        }
                    }
                });
            },
        )
        .absolute()
        .w(px(0.0))
        .h(px(0.0));

        let mut root = div()
            .id("pawsh-root")
            .key_context("PawshWorkbench")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(opaque_mode, |d| d.bg(self.theme.window_bg))
            .text_color(self.theme.text)
            .when_some(
                pawsh_ui::resolve_ui_font(window.text_system()),
                Styled::font,
            )
            .on_drag_move::<TabDragPayload>(cx.listener(Self::on_root_tab_drag_move))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::act_quit))
            .on_action(cx.listener(Self::act_new_local_tab))
            .on_action(cx.listener(Self::act_open_folder_tab))
            .on_action(cx.listener(Self::act_toggle_local_profiles))
            .on_action(
                cx.listener(|this, _: &OpenProfile1, w, cx| this.act_open_profile_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile2, w, cx| this.act_open_profile_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile3, w, cx| this.act_open_profile_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile4, w, cx| this.act_open_profile_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile5, w, cx| this.act_open_profile_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile6, w, cx| this.act_open_profile_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile7, w, cx| this.act_open_profile_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile8, w, cx| this.act_open_profile_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile9, w, cx| this.act_open_profile_index(8, w, cx)),
            )
            .on_action(cx.listener(Self::act_new_window))
            .on_action(cx.listener(Self::act_close_tab))
            .on_action(cx.listener(Self::act_reopen_closed_tab))
            .on_action(cx.listener(Self::act_toggle_always_on_top))
            .on_action(cx.listener(Self::act_toggle_quake_window))
            .on_action(cx.listener(Self::act_next_tab))
            .on_action(cx.listener(Self::act_prev_tab))
            .on_action(
                cx.listener(|this, _: &SelectTab1, w, cx| this.act_select_tab_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab2, w, cx| this.act_select_tab_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab3, w, cx| this.act_select_tab_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab4, w, cx| this.act_select_tab_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab5, w, cx| this.act_select_tab_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab6, w, cx| this.act_select_tab_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab7, w, cx| this.act_select_tab_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab8, w, cx| this.act_select_tab_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab9, w, cx| this.act_select_tab_index(8, w, cx)),
            )
            .on_action(cx.listener(Self::act_toggle_settings))
            .on_action(cx.listener(Self::act_font_zoom_in))
            .on_action(cx.listener(Self::act_font_zoom_out))
            .on_action(cx.listener(Self::act_font_zoom_reset))
            .on_action(cx.listener(Self::act_copy))
            .on_action(cx.listener(Self::act_paste))
            .on_action(cx.listener(Self::act_select_all))
            .on_action(cx.listener(Self::act_clear_scrollback))
            .on_action(cx.listener(Self::act_scroll_page_up))
            .on_action(cx.listener(Self::act_scroll_page_down))
            .on_action(cx.listener(Self::act_scroll_to_bottom))
            .on_action(cx.listener(Self::act_dispatch_plugin_command))
            .child(drag_release_bridge);

        if chrome_layout.swap_bars {
            if let Some(bar) = bottom_bar {
                root = root.child(bar);
            }
            root = root.child(workspace_row);
            if let Some(tb) = titlebar {
                root = root.child(tb);
            }
        } else {
            if let Some(tb) = titlebar {
                root = root.child(tb);
            }
            root = root.child(workspace_row);
            if let Some(bar) = bottom_bar {
                root = root.child(bar);
            }
        }

        let has_modifier_observers = self.ui_extensions.has_modifier_observers();
        if has_modifier_observers || !self.desktop_pane_views.is_empty() {
            root = root.on_modifiers_changed(cx.listener(
                move |this, ev: &ModifiersChangedEvent, window, cx| {
                    if this.close_confirm_open {
                        return;
                    }
                    if !this.state.settings_open
                        && this.state.active_overlay.is_none()
                        && this.state.active_popover.is_none()
                        && let Some((pane_id, _)) = this.state.active_pane_and_session()
                        && let Some(desktop) = this.desktop_pane_views.get(&pane_id).cloned()
                    {
                        desktop.update(cx, |p, _| p.send_modifiers_changed(ev));
                    }
                    if has_modifier_observers {
                        let sink = Self::make_action_sink(cx);
                        let actions =
                            this.with_render_view(window, cx, |ui_ext, view, window, cx| {
                                ui_ext.dispatch_modifiers_changed(
                                    ev.modifiers,
                                    view,
                                    window,
                                    &sink,
                                    cx,
                                )
                            });
                        if !actions.is_empty() {
                            this.dispatch_host_actions(actions, window, cx);
                        }
                    }
                },
            ));
        }
        if has_modifier_observers {
            root = root.capture_any_mouse_down(cx.listener(
                |this, _ev: &MouseDownEvent, window, cx| {
                    let actions = this.ui_extensions.dispatch_modifier_gesture_cancel(
                        ModifierCancelReason::MouseDown,
                        window,
                        cx,
                    );
                    if !actions.is_empty() {
                        this.dispatch_host_actions(actions, window, cx);
                    }
                },
            ));
        }

        // Non-layout Visual Environment Isolation perimeter border strips (Feature 15):
        // painted absolutely so switching environments causes zero layout shift / SIGWINCH
        // and preserves edge-flush OS window controls.
        if let Some(env_style) = &active_env_style
            && let Some(border_rgb) = env_style.border_color
            && env_style.border_width_px > 0.1
        {
            let bw = px(env_style.border_width_px);
            let border_color = rgb_to_hsla(border_rgb, 0.78);
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(bw)
                        .bg(border_color),
                );
        }

        if let Some(modal) = settings_modal {
            root = root.child(modal);
        }

        if let Some(pop) = popover_el {
            let mut pop_layer = div()
                .id("pawsh-popover-layer")
                .absolute()
                .inset_0()
                .child(pop);
            if !popover_exiting {
                let dismiss_left_sink = sink.clone();
                let dismiss_right_sink = sink.clone();
                pop_layer = pop_layer
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        dismiss_left_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        cx.stop_propagation();
                        dismiss_right_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_scroll(|_, _, cx| cx.stop_propagation());
            }
            root = root.child(pop_layer);
        }

        if let Some(modal) = overlay_el {
            let mut overlay_layer = div()
                .id("pawsh-overlay-layer")
                .absolute()
                .inset_0()
                .child(modal);
            if !overlay_exiting {
                overlay_layer = overlay_layer.occlude().cursor_default();
            }
            root = root.child(overlay_layer);
        }

        if let Some(modal) = close_confirm_modal {
            root = root.child(modal);
        }

        if let Some(modal) = command_guard_modal {
            root = root.child(modal);
        }

        if !self.ime_marked_text.is_empty() {
            let anchor = (!self.state.settings_open && self.state.active_overlay.is_none())
                .then(|| {
                    self.state
                        .active_pane_and_session()
                        .and_then(|(pane_id, _)| self.pane_views.get(&pane_id))
                        .map(|pane| pane.read(cx).cursor_rect())
                })
                .flatten()
                .filter(|r| r.size.height > px(0.0));
            root = root.child(input::render_ime_preedit_overlay(
                &self.ime_marked_text,
                anchor,
                window.viewport_size(),
                &self.theme,
            ));
        }

        let ime_entity = cx.entity();
        let ime_focus = self.focus_handle.clone();
        let ime_bridge = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
            },
        )
        .absolute()
        .inset_0();
        root = root.child(ime_bridge);

        if let Some(preview) = self
            .workspace_hub
            .cross_window_drag_preview_for(self.state.window_id)
        {
            root = root.child(window_drag::render_cross_window_drop_overlay(
                &preview, &view,
            ));
        }

        let assembled = root.children(render_client_resize_handles(window));
        if let Some(reveal_dur) = self.initial_reveal_duration {
            let anim = self
                .motion
                .build_animation(reveal_dur, self.motion.panel_easing);
            assembled
                .with_animation("pawsh-workbench-initial-reveal", anim, |el, t| {
                    el.opacity(t.clamp(0.0, 1.0))
                })
                .into_any_element()
        } else {
            assembled.into_any_element()
        }
    }
}

#[inline]
fn is_posix_cwd(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with('/')
}

fn is_wsl_shell_program(program: Option<&str>, subtitle: Option<&str>) -> bool {
    if let Some(sub) = subtitle {
        let lower = sub.trim().to_ascii_lowercase();
        if lower == "wsl"
            || lower.starts_with("wsl ")
            || lower.starts_with("wsl·")
            || lower.starts_with("wsl:")
            || lower.starts_with("wsl-")
            || lower.starts_with("wsl2")
        {
            return true;
        }
    }
    let Some(prog) = program else {
        return false;
    };
    let trimmed = prog.trim().trim_matches('"');
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    basename.eq_ignore_ascii_case("wsl") || basename.eq_ignore_ascii_case("wsl.exe")
}

fn local_target_program(target: &SessionTarget) -> Option<Arc<str>> {
    if !target.is_local() {
        return None;
    }
    target
        .payload
        .get("program")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Arc::from)
}

fn default_local_home_cwd() -> Option<Arc<str>> {
    static LOCAL_HOME_CWD: std::sync::OnceLock<Option<Arc<str>>> = std::sync::OnceLock::new();
    LOCAL_HOME_CWD
        .get_or_init(|| {
            dirs::home_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .map(Arc::from)
        })
        .clone()
}

struct CursorCwdInputs<'a> {
    is_local: bool,
    is_wsl_profile: bool,
    in_nested_remote_command: bool,
    osc_cwd: Option<&'a Arc<str>>,
    os_cwd: Option<Arc<str>>,
    prompt_cwd_hint: Option<Arc<str>>,
    meta_cwd: Option<&'a str>,
    home_cwd: Option<Arc<str>>,
}

fn resolve_active_cursor_cwd(inputs: CursorCwdInputs<'_>) -> Option<Arc<str>> {
    let remote_posix_hint = inputs
        .prompt_cwd_hint
        .as_ref()
        .filter(|h| is_posix_cwd(h))
        .cloned();
    if inputs.is_local {
        inputs
            .osc_cwd
            .cloned()
            .or(inputs.os_cwd)
            .or(inputs.prompt_cwd_hint)
            .or_else(|| {
                inputs
                    .meta_cwd
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Arc::from)
            })
            .or(inputs.home_cwd)
    } else if inputs.in_nested_remote_command {
        // Never leak the outer local (or WSL) shell's CWD into an interactive
        // `ssh`/`wsl`/`docker exec`/`kubectl exec` session.
        remote_posix_hint
    } else if inputs.is_wsl_profile {
        // WSL profile running Linux inside Windows: accept POSIX OSC CWD or POSIX prompt hint,
        // never leaking Windows host paths (`C:\...`) or Windows home dir.
        inputs
            .osc_cwd
            .filter(|c| is_posix_cwd(c))
            .cloned()
            .or(remote_posix_hint)
    } else {
        // Native remote transport (SSH/mosh/etc.): prefer OSC 7/9;9/1337 CWD, falling back to
        // a validated POSIX prompt CWD hint when OSC CWD is absent.
        inputs.osc_cwd.cloned().or(remote_posix_hint)
    }
}

#[cfg(test)]
mod cursor_context_helper_tests {
    use super::*;

    #[test]
    fn wsl_detection_matches_program_and_subtitle() {
        assert!(is_wsl_shell_program(Some("wsl.exe"), None));
        assert!(is_wsl_shell_program(
            Some(r"C:\Windows\System32\wsl.exe"),
            None
        ));
        assert!(is_wsl_shell_program(Some("/usr/bin/wsl"), None));
        assert!(is_wsl_shell_program(None, Some("WSL · Ubuntu")));
        assert!(is_wsl_shell_program(Some("bash"), Some("WSL")));
        assert!(!is_wsl_shell_program(Some("pwsh.exe"), Some("PowerShell")));
        assert!(!is_wsl_shell_program(Some("/bin/zsh"), Some("Shell · zsh")));
    }

    #[test]
    fn resolve_active_cursor_cwd_fallback_and_remote_isolation() {
        let osc: Arc<str> = Arc::from("/osc/dir");
        let os: Arc<str> = Arc::from("/os/dir");
        let hint: Arc<str> = Arc::from("/hint/dir");
        let home: Arc<str> = Arc::from("/home/user");
        let win_osc: Arc<str> = Arc::from(r"C:\Users\dev");
        let win_hint: Arc<str> = Arc::from(r"C:\Projects");

        // 1. Local fallback order: OSC -> OS -> prompt hint -> meta.cwd -> home
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: true,
                is_wsl_profile: false,
                in_nested_remote_command: false,
                osc_cwd: Some(&osc),
                os_cwd: Some(Arc::clone(&os)),
                prompt_cwd_hint: Some(Arc::clone(&hint)),
                meta_cwd: Some("/meta/dir"),
                home_cwd: Some(Arc::clone(&home)),
            })
            .as_deref(),
            Some("/osc/dir")
        );
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: true,
                is_wsl_profile: false,
                in_nested_remote_command: false,
                osc_cwd: None,
                os_cwd: Some(Arc::clone(&os)),
                prompt_cwd_hint: Some(Arc::clone(&hint)),
                meta_cwd: Some("/meta/dir"),
                home_cwd: Some(Arc::clone(&home)),
            })
            .as_deref(),
            Some("/os/dir")
        );
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: true,
                is_wsl_profile: false,
                in_nested_remote_command: false,
                osc_cwd: None,
                os_cwd: None,
                prompt_cwd_hint: None,
                meta_cwd: Some("/meta/dir"),
                home_cwd: Some(Arc::clone(&home)),
            })
            .as_deref(),
            Some("/meta/dir")
        );
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: true,
                is_wsl_profile: false,
                in_nested_remote_command: false,
                osc_cwd: None,
                os_cwd: None,
                prompt_cwd_hint: None,
                meta_cwd: None,
                home_cwd: Some(Arc::clone(&home)),
            })
            .as_deref(),
            Some("/home/user")
        );

        // 2. Local nested ssh/wsl subshell NEVER leaks host OSC/OS/meta/home CWD.
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: false,
                is_wsl_profile: false,
                in_nested_remote_command: true,
                osc_cwd: Some(&win_osc),
                os_cwd: Some(Arc::clone(&os)),
                prompt_cwd_hint: Some(Arc::clone(&win_hint)),
                meta_cwd: Some(r"C:\Users\dev"),
                home_cwd: Some(Arc::clone(&home)),
            }),
            None
        );
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: false,
                is_wsl_profile: false,
                in_nested_remote_command: true,
                osc_cwd: Some(&win_osc),
                os_cwd: None,
                prompt_cwd_hint: Some(Arc::clone(&hint)),
                meta_cwd: Some(r"C:\Users\dev"),
                home_cwd: None,
            })
            .as_deref(),
            Some("/hint/dir")
        );

        // 3. WSL profile accepts POSIX OSC CWD / POSIX hint but rejects Windows host CWD.
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: false,
                is_wsl_profile: true,
                in_nested_remote_command: false,
                osc_cwd: Some(&win_osc),
                os_cwd: None,
                prompt_cwd_hint: None,
                meta_cwd: Some(r"C:\Users\dev"),
                home_cwd: Some(Arc::clone(&home)),
            }),
            None
        );
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: false,
                is_wsl_profile: true,
                in_nested_remote_command: false,
                osc_cwd: Some(&osc),
                os_cwd: None,
                prompt_cwd_hint: None,
                meta_cwd: None,
                home_cwd: None,
            })
            .as_deref(),
            Some("/osc/dir")
        );

        // 4. Native remote SSH transport prefers OSC CWD, falling back to POSIX hint.
        assert_eq!(
            resolve_active_cursor_cwd(CursorCwdInputs {
                is_local: false,
                is_wsl_profile: false,
                in_nested_remote_command: false,
                osc_cwd: Some(&osc),
                os_cwd: None,
                prompt_cwd_hint: Some(Arc::clone(&hint)),
                meta_cwd: None,
                home_cwd: None,
            })
            .as_deref(),
            Some("/osc/dir")
        );
    }
}

#[cfg(test)]
mod motion_policy_tests {
    use super::*;
    use pawsh_plugin_api::PluginCapabilities;
    use pawsh_ui::UiPlugin;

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
            let settings_progress =
                self.settings_motion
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
                titlebar::render_core_titlebar(
                    &view,
                    &mut self.ui_ext,
                    window,
                    self.popover_slot.target().is_some(),
                    false,
                    false,
                    false,
                    &empty_progress,
                    None,
                    &sink,
                ),
            );

            if settings_phase.is_mounted() {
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
            let split_ok = state.tabs[0].layout.split_pane(
                pane_1,
                SplitDirection::Horizontal,
                pane_2,
                session_2,
            );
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

            let mut wb = Self {
                state,
                sessions,
                plugin_host,
                ui_extensions,
                pane_views: HashMap::new(),
                desktop_pane_views: HashMap::new(),
                theme: Arc::clone(&theme),
                motion,
                os_reduce_motion: true,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                settings_motion,
                settings_page_transition,
                close_confirm_open: false,
                close_confirm_intent: CloseConfirmIntent::CloseWindow,
                close_confirm_remember: false,
                close_confirm_motion,
                command_guard_pending: None,
                command_guard_motion: PresenceController::for_overlay(false, &motion),
                command_line_tracker: SessionCommandLineTracker::new(),
                quake_controller: QuakeWindowController::new(false),
                window_alive: Arc::new(AtomicBool::new(true)),
                system_tray: SystemTrayController::new(),
                last_window_bounds: window.bounds(),
                last_viewport_size: window.viewport_size(),
                last_normal_window_size: (
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_WIDTH,
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_HEIGHT,
                ),
                native_hwnd: window_drag::resolve_window_native_hwnd(window),
                core_tab_drag_indicator: None,
                active_tab_drag: None,
                force_closing: false,
                ephemeral_exec_window: false,
                auto_close_sessions: HashSet::new(),
                popover_slot,
                overlay_slot,
                notice_slot,
                notice_seq: 0,
                initial_reveal_duration: None,
                focus_handle,
                a11y,
                a11y_window_attached: false,
                a11y_active_hint,
                ime_marked_text: String::new(),
                ime_marked_selected_utf16: 0..0,
                workspace_hub,
                log_runtime,
                updater,
                search_overlay_store: Arc::new(SearchOverlayStore::new()),
                session_workers_map: Arc::new(RwLock::new(HashMap::new())),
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
                active_highlighter: None,
                highlighter_mirror: Arc::new(RwLock::new(None)),
                visual_effects: TerminalVisualEffects::default(),
                observer_bridge,
                observer_line_queue,
                backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
                cached_i18n,
                cached_i18n_rev,
                last_drawer_animating: false,
                last_has_interactive_overlay: false,
                cached_workspace_summaries_key: None,
                cached_tab_summaries: Vec::new(),
                cached_all_sessions: Vec::new(),
                cached_active_session_key: None,
                cached_active_session: None,
                cached_plugin_descriptors: Vec::new(),
                last_seen_shared_rev: 0,
                last_seen_locale_rev: 0,
                last_seen_appearance_rev: 0,
                last_seen_plugin_config_rev: 0,
                last_seen_config_watch_rev: 0,
                last_seen_tab_transfer_rev: 0,
                last_seen_recent_workspaces_rev: 0,
                #[cfg(feature = "external-plugins")]
                last_seen_external_plugins_rev: 0,
                fg_cmd_poll_notify: Arc::new(Notify::new()),
                save_debounce_task: None,
                window_size_save_task: None,
                window_size_dirty: false,
                workspace_save_task: None,
                recent_workspaces_save_task: None,
                recent_workspaces_dirty: false,
                notice_dismiss_task: None,
                profile_refresh_task: None,
                focus_probe_task: None,
                appearance_probe_task: None,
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
                _update_watch_task: None,
            };

            for (pid, sid, focused) in [(pane_1, session_1, false), (pane_2, session_2, true)] {
                let sink = Self::make_action_sink(cx);
                let on_size_changed = Some(Self::make_size_changed_callback(cx));
                let on_file_hover = Some(Self::make_file_hover_callback(cx));
                let on_overlay_sync = Some(Self::make_overlay_sync_callback(cx));
                let on_a11y_event = Some(Self::make_a11y_event_callback(cx));
                let a11y_active_hint = Arc::clone(&wb.a11y_active_hint);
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
                wb.pane_views.insert(pid, pane_entity);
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
                    wb.pane_views[&pane_1_id].clone(),
                    wb.pane_views[&pane_2_id].clone(),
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
            let pane_1 = wb.pane_views[&pane_1_id].clone();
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
        use crate::core_settings::terminal_tab::{
            TerminalAdvancedAction, dispatch_advanced_action,
        };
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
                let pane_term = wb.pane_views[&pid].read(cx).terminal_settings_for_test();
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
            assert_eq!(wb.log_runtime.log_dir(), default_dir);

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
            assert_eq!(wb.log_runtime.log_dir(), custom_dir);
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
            assert_eq!(wb.log_runtime.log_dir(), custom_dir);
            assert!(wb.state.terminal_ui.log_dir_dirty);
            assert!(wb.state.terminal_ui.log_dir_error.is_some());
            assert!(wb.state.terminal_ui.log_dir_status.is_none());
            assert_eq!(
                wb.state.terminal_ui.log_dir_input.text(),
                blocking_file.to_string_lossy()
            );

            // 3. Focus, Copy/Paste, Clear, and mutual exclusion with font_input.
            wb.handle_core_terminal_action(
                CoreTerminalAction::SetLogDirInputFocus(true),
                window,
                cx,
            );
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
            assert_eq!(wb.log_runtime.log_dir(), default_dir);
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
                dyn Future<
                        Output = Result<pawsh_core::TransportStreams, pawsh_core::TransportError>,
                    > + Send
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
                    shared_system_accent: None,
                    shared_plugin_configs: HashMap::new(),
                    runtime: Arc::clone(runtime),
                    workspace_hub: Arc::clone(hub),
                    log_runtime: Arc::clone(&log_runtime),
                    updater: Arc::clone(&updater),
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

            let mut wb = Self {
                state,
                sessions,
                plugin_host,
                ui_extensions,
                pane_views: HashMap::new(),
                desktop_pane_views: HashMap::new(),
                theme: Arc::clone(&theme),
                motion,
                os_reduce_motion: true,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                settings_motion,
                settings_page_transition,
                close_confirm_open: false,
                close_confirm_intent: CloseConfirmIntent::CloseWindow,
                close_confirm_remember: false,
                close_confirm_motion,
                command_guard_pending: None,
                command_guard_motion: PresenceController::for_overlay(false, &motion),
                command_line_tracker: SessionCommandLineTracker::new(),
                quake_controller: QuakeWindowController::new(false),
                window_alive: Arc::new(AtomicBool::new(true)),
                system_tray: SystemTrayController::new(),
                last_window_bounds: window.bounds(),
                last_viewport_size: window.viewport_size(),
                last_normal_window_size: (
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_WIDTH,
                    pawsh_config::WindowSettings::DEFAULT_STARTUP_HEIGHT,
                ),
                native_hwnd: window_drag::resolve_window_native_hwnd(window),
                core_tab_drag_indicator: None,
                active_tab_drag: None,
                force_closing: false,
                ephemeral_exec_window: false,
                auto_close_sessions: HashSet::new(),
                popover_slot,
                overlay_slot,
                notice_slot,
                notice_seq: 0,
                initial_reveal_duration: None,
                focus_handle,
                a11y,
                a11y_window_attached: false,
                a11y_active_hint,
                ime_marked_text: String::new(),
                ime_marked_selected_utf16: 0..0,
                workspace_hub: Arc::clone(hub),
                log_runtime,
                updater,
                search_overlay_store: Arc::new(SearchOverlayStore::new()),
                session_workers_map: Arc::new(RwLock::new(HashMap::new())),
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
                active_highlighter: None,
                highlighter_mirror: Arc::new(RwLock::new(None)),
                visual_effects: TerminalVisualEffects::default(),
                observer_bridge,
                observer_line_queue,
                backdrop_blur_cache: backdrop_blur::BackdropBlurCache::default(),
                cached_i18n,
                cached_i18n_rev,
                last_drawer_animating: false,
                last_has_interactive_overlay: false,
                cached_workspace_summaries_key: None,
                cached_tab_summaries: Vec::new(),
                cached_all_sessions: Vec::new(),
                cached_active_session_key: None,
                cached_active_session: None,
                cached_plugin_descriptors: Vec::new(),
                last_seen_shared_rev: 0,
                last_seen_locale_rev: 0,
                last_seen_appearance_rev: 0,
                last_seen_plugin_config_rev: 0,
                last_seen_config_watch_rev: 0,
                last_seen_tab_transfer_rev: 0,
                last_seen_recent_workspaces_rev: 0,
                #[cfg(feature = "external-plugins")]
                last_seen_external_plugins_rev: 0,
                fg_cmd_poll_notify: Arc::new(Notify::new()),
                save_debounce_task: None,
                window_size_save_task: None,
                window_size_dirty: false,
                workspace_save_task: None,
                recent_workspaces_save_task: None,
                recent_workspaces_dirty: false,
                notice_dismiss_task: None,
                profile_refresh_task: None,
                focus_probe_task: None,
                appearance_probe_task: None,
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
                _update_watch_task: None,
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
                    .adopt_session(sid, worker, dirty_slot, Arc::clone(&dirty_notify));
                wb.session_workers_map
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
                wb.pane_views.insert(pid, pane_entity);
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
                assert!(wb.pane_views.contains_key(&moved_pane_id));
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
                wb.transfer_payload_to_window(&payload, win_b_id, None, None, true, window, cx);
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
                assert!(wb.pane_views.contains_key(&sole_pane_id));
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
                    && wb.pane_views.contains_key(&detached_pane_id)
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
            wb.last_window_bounds =
                Bounds::new(point(px(1000.0), px(0.0)), size(px(960.0), px(640.0)));
            wb.last_viewport_size = size(px(960.0), px(640.0));
            wb
        });
        cx.run_until_parked();
        let win_b_id = win_b_id.expect("win_b id");
        win_b
            .update(cx, |wb, _, _| {
                wb.last_window_bounds =
                    Bounds::new(point(px(1000.0), px(0.0)), size(px(960.0), px(640.0)));
                wb.last_viewport_size = size(px(960.0), px(640.0));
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
            wb.motion = MotionPolicy::instant();
            wb.settings_motion = PresenceController::for_overlay(false, &wb.motion);
            wb.close_confirm_motion = PresenceController::for_overlay(false, &wb.motion);
            wb.popover_slot = PresenceSlot::new(&wb.motion);
            wb.overlay_slot = PresenceSlot::new(&wb.motion);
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
        let settings_header = point(px(400.0), px(72.0));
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
            wb.close_confirm_open = true;
            wb.close_confirm_motion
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
    fn recent_workspace_folders_record_pin_open_split_and_persist(
        cx: &mut gpui_kit::TestAppContext,
    ) {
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
            wb.sessions.close_all();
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
            assert!(!wb.quake_controller.visor_active);
            let visible = wb.toggle_quake_window_with_source(false, window, cx);
            assert!(visible);
            assert!(wb.state.config.window.quake.enabled);
            assert!(wb.quake_controller.visor_active);
            assert!(wb.quake_controller.visible);
            assert!(wb.quake_controller.saved_normal_bounds.is_some());
            assert!(wb.quake_controller.last_shown_at.is_some());
            // Clear toggle debounce timestamp so the next simulated keypress runs immediately.
            wb.quake_controller.last_toggle_at = None;
        })
        .expect("quake trigger #1");
        cx.run_until_parked();

        // Secondary window remains isolated and is not hijacked as a Quake visor.
        win2.update(cx, |wb, window, cx| {
            assert!(!wb.quake_controller.visor_active);
            assert!(any_other_workbench_visor_active(window.window_handle(), cx));
        })
        .expect("secondary window isolation");

        // Trigger #2: hides the Quake visor cleanly without crashing or borrowing App re-entrantly.
        win1.update(cx, |wb, window, cx| {
            let visible = wb.toggle_quake_window_with_source(false, window, cx);
            assert!(!visible);
            assert!(wb.quake_controller.visor_active);
            assert!(!wb.quake_controller.visible);
            wb.quake_controller.last_toggle_at = None;
        })
        .expect("quake trigger #2");
        cx.run_until_parked();

        // Trigger #3: re-shows the Quake visor cleanly via global/IPC path.
        win1.update(cx, |wb, window, cx| {
            let visible = wb.toggle_quake_window_with_source(true, window, cx);
            assert!(visible);
            assert!(wb.quake_controller.visible);
            wb.quake_controller.last_toggle_at = None;
        })
        .expect("quake trigger #3");
        cx.run_until_parked();

        // Trigger #4 (hide) followed by `wake_hidden_quake_if_needed` (relaunch / Dock reopen / IPC).
        win1.update(cx, |wb, window, cx| {
            assert!(!wb.toggle_quake_window_with_source(true, window, cx));
            assert!(!wb.quake_controller.visible);
            assert!(wb.wake_hidden_quake_if_needed(window, cx));
            assert!(wb.quake_controller.visible);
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
            assert!(!wb.quake_controller.visor_active);
            assert!(wb.quake_controller.visible);
            assert!(wb.quake_controller.saved_normal_bounds.is_none());
            wb.sessions.close_all();
        })
        .expect("verify primary visor restored");
        win2.update(cx, |wb, _, _| {
            wb.sessions.close_all();
        })
        .expect("close win2 sessions");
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
            assert!(wb.quake_controller.keep_open_pinned);
            assert!(wb.current_chrome_layout().keep_open_pinned);

            wb.dispatch_host_action(
                HostAction::InvokeCommand(CommandId::new("core.exit_quake_mode")),
                window,
                cx,
            );
            assert!(!wb.quake_controller.keep_open_pinned);
            assert!(wb.quake_controller.saved_pre_zen_layout.is_none());
            assert!(!wb.current_chrome_layout().quake_active);
            wb.sessions.close_all();
        })
        .expect("quake layout customization checks");

        // Re-enable swapped bars on win1 and ensure win2 (non-visor) remains completely unaffected.
        win1.update(cx, |wb, window, cx| {
            wb.set_quake_enabled(true, window, cx);
            assert!(wb.current_chrome_layout().swap_bars);
            wb.sessions.close_all();
        })
        .expect("re-enable quake visor");

        win2.update(cx, |wb, _, _| {
            let other_cl = wb.current_chrome_layout();
            assert!(!other_cl.quake_active);
            assert!(!other_cl.swap_bars);
            assert!(other_cl.show_tab_bar);
            assert!(other_cl.show_status_bar);
            wb.sessions.close_all();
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
                wb.ui_extensions.register(Box::new(ProbeStatusBarPlugin {
                    bounds: Rc::clone(&status_bounds),
                }));
                let _ = wb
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

        win.update(cx, |wb, _, _| wb.sessions.close_all())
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
            wb.plugin_host
                .register(Box::new(StubDomainPlugin {
                    id: "pawsh.ssh_tunnels",
                    caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::COMMANDS,
                    command_id: Some("ssh_tunnels.open"),
                }))
                .unwrap();
            wb.ui_extensions.register(Box::new(StubUiPlugin {
                id: "pawsh.ssh_tunnels",
                caps: PluginCapabilities::WORKSPACE_VIEW,
            }));

            wb.plugin_host
                .register(Box::new(StubDomainPlugin {
                    id: "pawsh.sftp",
                    caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::OVERLAY_UI,
                    command_id: None,
                }))
                .unwrap();
            wb.ui_extensions.register(Box::new(StubUiPlugin {
                id: "pawsh.sftp",
                caps: PluginCapabilities::WORKSPACE_VIEW | PluginCapabilities::OVERLAY_UI,
            }));

            wb.plugin_host
                .register(Box::new(StubDomainPlugin {
                    id: "pawsh.search",
                    caps: PluginCapabilities::PANE_OVERLAY_UI | PluginCapabilities::COMMANDS,
                    command_id: Some("search.open"),
                }))
                .unwrap();
            wb.ui_extensions.register(Box::new(StubUiPlugin {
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
            for pane in wb.pane_views.values() {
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
            for pane in wb.pane_views.values() {
                assert!(!pane.read(cx).is_search_available());
            }
            wb.set_plugin_enabled_live(search_id.clone(), true, &mut q, window, cx);
            for pane in wb.pane_views.values() {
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

            wb.sessions.close_all();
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

            wb.sessions.close_all();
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

        let expected_custom = workspace_persistence::resolve_existing_cwd_dir(&custom_dir)
            .expect("resolve custom dir");
        let expected_active = workspace_persistence::resolve_existing_cwd_dir(&active_dir)
            .expect("resolve active dir");
        let expected_picked = workspace_persistence::resolve_existing_cwd_dir(&picked_dir)
            .expect("resolve picked dir");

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
                CoreTerminalAction::SetNewSessionWorkingDirMode(
                    NewSessionWorkingDirMode::ReuseCurrent,
                ),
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
                HostAction::InvokeCommand(CommandId::new(
                    titlebar::CORE_CMD_NEW_TAB_IN_CURRENT_FOLDER,
                )),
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
            wb.state.config.terminal.new_session_working_dir_mode =
                NewSessionWorkingDirMode::Custom;
            wb.state.config.terminal.default_working_dir = Some(missing_dir.clone());
            wb.state.active_notice = None;
            let tabs_before = wb.state.tabs.len();
            wb.dispatch_host_action(HostAction::OpenLocalTab, window, cx);
            assert_eq!(wb.state.tabs.len(), tabs_before + 1);
            assert!(
                wb.state.active_notice.is_some(),
                "missing custom working folder should show a warning notice"
            );

            wb.sessions.close_all();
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
            wb.motion = ultra;
            wb.settings_motion = PresenceController::for_overlay(false, &wb.motion);
            wb.close_confirm_motion = PresenceController::for_overlay(false, &wb.motion);
            wb.popover_slot = PresenceSlot::new(&wb.motion);
            wb.overlay_slot = PresenceSlot::new(&wb.motion);
            wb.notice_slot = PresenceSlot::new(&wb.motion);
            let theme_mut = Arc::make_mut(&mut wb.theme);
            theme_mut.surface_style.backdrop_mode = BackdropMode::Acrylic;
            theme_mut.surface_style.blur_radius = 16.0;
            theme_mut.components.acrylic_blur = true;

            let pid = wb.plugin_host.register(Box::new(ssh_domain)).unwrap();
            wb.plugin_host
                .activate_plugin(&pid, &wb.state.config.plugins, &dir)
                .unwrap();
            wb.ui_extensions.register(Box::new(ssh_ui));
            let _ = wb.ui_extensions.activate(&pid, None, &dir, window, cx);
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

        win.update(cx, |wb, _, _| wb.sessions.close_all()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
