//! Shared multi-window workspace hub (`WorkspaceHubState`) and GPUI global bus
//! (`AppSharedContext`) coordinating live sessions, cross-window command broadcast,
//! live cross-window tab transfer without killing PTY/SSH sessions (`P0.6`),
//! multi-window workspace snapshots, external config hot-reload (`P0.7`),
//! shared Tokio I/O runtime, rotating logger handle, and live i18n/theme synchronization.

use crate::cli::CliLaunchOptions;
use crate::ipc::IpcServerHandle;
use crate::logging_init::LogRuntime;
use crate::updater::UpdateManager;
use crate::workbench::state::{CoreSessionMeta, WorkspaceTab};
use gpui_kit::Global;
use parking_lot::RwLock;
use pawsh_config::{
    AppConfig, ConfigRecoveryState, ConfigStore, ConfigWatchEvent, ConfigWatcherHandle,
    PersistedWindowState, RecentWorkspacesState, SidePanelDock, UiDensity, WORKSPACE_STATE_VERSION,
    WorkspaceState,
};
use pawsh_core::{
    PaneId, RgbColor, SessionControlEvent, SessionId, SpatialDirection, SystemHighContrast, TabId,
    WindowId,
};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{
    AdoptedTabOrgMetadata, BroadcastTargetInfo, PaneSlotRect, TabDragVisualMode, TabSlotRect,
    TerminalProgressUpdate, WorkspaceHub, WorkspaceWindowInfo,
};
use pawsh_term::worker::SessionWorkerHandle;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use tokio::runtime::Runtime;
use tokio::sync::{Notify, mpsc};

/// Live session record published by each open `PawshWorkbench` window into [`WorkspaceHubState`].
#[derive(Clone)]
pub struct WindowSessionEntry {
    pub info: BroadcastTargetInfo,
    pub worker: SessionWorkerHandle,
}

/// Live detached session handle and switchable dirty-notifier transferred across windows
/// without terminating the underlying PTY/SSH transport (`P0.6`).
pub struct DetachedSessionBundle {
    pub meta: CoreSessionMeta,
    pub worker: SessionWorkerHandle,
    pub dirty_slot: Arc<RwLock<Arc<Notify>>>,
}

/// Single detached tab paired with its optional live OSC 9;4 progress indicator.
pub struct DetachedTabEntry {
    pub tab: WorkspaceTab,
    pub progress: Option<TerminalProgressUpdate>,
}

/// Live workspace tab(s) and all of their owned terminal sessions staged for cross-window
/// tear-off or drop-merge onto another open Pawsh window (`P0.6`).
pub struct DetachedTabTransfer {
    pub source_window_id: WindowId,
    pub tabs: Vec<DetachedTabEntry>,
    pub active_tab_id: TabId,
    pub sessions: HashMap<SessionId, DetachedSessionBundle>,
    pub tab_org: Option<AdoptedTabOrgMetadata>,
    pub target_tab_id: Option<TabId>,
    pub place_after: bool,
    /// Optional split-pane drop destination inside the target window's active tab.
    pub target_split: Option<(PaneId, SpatialDirection)>,
}

impl DetachedTabTransfer {
    /// Convenience constructor for transferring a single live tab without extra group metadata.
    pub fn single(
        source_window_id: WindowId,
        tab: WorkspaceTab,
        sessions: HashMap<SessionId, DetachedSessionBundle>,
        target_tab_id: Option<TabId>,
        place_after: bool,
    ) -> Self {
        let active_tab_id = tab.id;
        Self {
            source_window_id,
            tabs: vec![DetachedTabEntry {
                tab,
                progress: None,
            }],
            active_tab_id,
            sessions,
            tab_org: None,
            target_tab_id,
            place_after,
            target_split: None,
        }
    }
}

/// Live cross-window drop preview state painted on the target window while the user drags a tab
/// or tab group from another Pawsh window.
#[derive(Clone, Debug, PartialEq)]
pub struct CrossWindowDragPreview {
    pub source_window_id: WindowId,
    pub target_window_id: WindowId,
    pub label: String,
    pub tab_count: usize,
    pub is_group: bool,
    pub target_tab_id: Option<TabId>,
    pub place_after: bool,
    pub insertion_x: Option<f32>,
    pub over_titlebar: bool,
    /// Optional Windows-Snap split-pane target when hovering a session pane in the target window.
    pub split_target: Option<(PaneSlotRect, SpatialDirection)>,
}

/// Cross-window adoption request sent by a target window when a tab dragged from `source_window_id`
/// is dropped onto the target window's tab strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingWindowAdoptRequest {
    pub source_window_id: WindowId,
    pub tab_id: TabId,
    pub target_window_id: WindowId,
    pub target_tab_id: Option<TabId>,
    pub place_after: bool,
}

/// Process-wide external config hot-reload event broadcast across all open Pawsh windows (`P0.7`).
#[derive(Clone, Debug)]
pub enum SharedConfigWatchEvent {
    ConfigReloaded {
        revision: u64,
        config: Box<AppConfig>,
    },
    ThemesChanged {
        paths: Vec<PathBuf>,
    },
    ReloadFailed {
        path: PathBuf,
        error: String,
        recovery: ConfigRecoveryState,
    },
}

impl SharedConfigWatchEvent {
    pub fn from_watch_event(event: ConfigWatchEvent, revision: u64) -> Self {
        match event {
            ConfigWatchEvent::ConfigReloaded(config) => Self::ConfigReloaded {
                revision,
                config: Box::new(config),
            },
            ConfigWatchEvent::ThemesChanged(paths) => Self::ThemesChanged { paths },
            ConfigWatchEvent::ReloadFailed {
                path,
                error,
                recovery,
            } => Self::ReloadFailed {
                path,
                error,
                recovery,
            },
        }
    }
}

/// Dynamic session control-event router shared across all windows so moving a live session
/// between windows transparently re-routes future `SessionControlEvent`s to the adopting window.
struct ControlRouterState {
    hub_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    routes:
        Arc<RwLock<HashMap<SessionId, mpsc::UnboundedSender<(SessionId, SessionControlEvent)>>>>,
}

#[derive(Default)]
struct HubInner {
    window_order: Vec<WindowId>,
    window_meta: HashMap<WindowId, (String, usize)>,
    window_tab_slots: HashMap<WindowId, Vec<TabSlotRect>>,
    window_pane_slots: HashMap<WindowId, Vec<PaneSlotRect>>,
    by_window: HashMap<WindowId, Vec<WindowSessionEntry>>,
    workers: HashMap<SessionId, SessionWorkerHandle>,
    control_router: Option<ControlRouterState>,
    staged_tabs: HashMap<u64, DetachedTabTransfer>,
    adopt_requests: HashMap<WindowId, Vec<PendingWindowAdoptRequest>>,
    incoming_tabs: HashMap<WindowId, Vec<DetachedTabTransfer>>,
    window_snapshots: HashMap<WindowId, PersistedWindowState>,
    recent_workspaces: Option<RecentWorkspacesState>,
    cross_window_drag_preview: Option<CrossWindowDragPreview>,
}

/// Process-wide thread-safe [`WorkspaceHub`] tracking every live terminal pane across all
/// open Pawsh application windows, plus live cross-window tab transfers and workspace snapshots.
#[derive(Default)]
pub struct WorkspaceHubState {
    inner: RwLock<HubInner>,
    next_transfer_token: AtomicU64,
    drag_visual_mode: AtomicU8,
}

impl std::fmt::Debug for WorkspaceHubState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self.inner.read();
        f.debug_struct("WorkspaceHubState")
            .field("windows", &guard.window_order.len())
            .field("sessions", &guard.workers.len())
            .field("staged_tabs", &guard.staged_tabs.len())
            .finish_non_exhaustive()
    }
}

impl WorkspaceHubState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lazily initializes and returns the process-wide session control-event sender routed
    /// dynamically by `SessionId` to whichever window currently owns each live session.
    pub fn ensure_control_router(
        &self,
        runtime: &Arc<Runtime>,
    ) -> mpsc::UnboundedSender<(SessionId, SessionControlEvent)> {
        {
            let guard = self.inner.read();
            if let Some(router) = &guard.control_router {
                return router.hub_tx.clone();
            }
        }
        let mut guard = self.inner.write();
        if let Some(router) = &guard.control_router {
            return router.hub_tx.clone();
        }
        let (hub_tx, mut hub_rx) = mpsc::unbounded_channel::<(SessionId, SessionControlEvent)>();
        let routes: Arc<
            RwLock<HashMap<SessionId, mpsc::UnboundedSender<(SessionId, SessionControlEvent)>>>,
        > = Arc::new(RwLock::new(HashMap::new()));
        let routes_bg = Arc::clone(&routes);
        runtime.handle().spawn(async move {
            while let Some((sid, ev)) = hub_rx.recv().await {
                let target = routes_bg.read().get(&sid).cloned();
                if let Some(tx) = target {
                    let _ = tx.send((sid, ev));
                }
            }
        });
        guard.control_router = Some(ControlRouterState {
            hub_tx: hub_tx.clone(),
            routes,
        });
        hub_tx
    }

    /// Registers or re-points the control event route for `session_id` to `window_control_tx`.
    pub fn set_session_control_route(
        &self,
        session_id: SessionId,
        window_control_tx: mpsc::UnboundedSender<(SessionId, SessionControlEvent)>,
    ) {
        let guard = self.inner.read();
        if let Some(router) = &guard.control_router {
            router.routes.write().insert(session_id, window_control_tx);
        }
    }

    /// Removes the control event route for a closed session.
    pub fn remove_session_control_route(&self, session_id: SessionId) {
        let guard = self.inner.read();
        if let Some(router) = &guard.control_router {
            router.routes.write().remove(&session_id);
        }
    }

    /// Replaces the published live pane list for `window_id` atomically.
    pub fn sync_window(&self, window_id: WindowId, entries: Vec<WindowSessionEntry>) {
        let mut guard = self.inner.write();
        if !guard.window_order.contains(&window_id) {
            guard.window_order.push(window_id);
        }
        guard.window_meta.entry(window_id).or_insert_with(|| {
            let fallback_title = entries
                .first()
                .map_or_else(|| "Pawsh".to_string(), |e| e.info.window_title.clone());
            let mut distinct_tabs = Vec::new();
            for e in &entries {
                if !distinct_tabs.contains(&e.info.tab_id) {
                    distinct_tabs.push(e.info.tab_id);
                }
            }
            (fallback_title, distinct_tabs.len())
        });
        guard.by_window.insert(window_id, entries);
        rebuild_worker_index(&mut guard);
    }

    /// Updates lightweight per-window title & tab count metadata displayed in cross-window menus.
    pub fn sync_window_metadata(&self, window_id: WindowId, title: String, tab_count: usize) {
        let mut guard = self.inner.write();
        if !guard.window_order.contains(&window_id) {
            guard.window_order.push(window_id);
        }
        guard.window_meta.insert(window_id, (title, tab_count));
    }

    /// Removes all entries owned by `window_id` (called when a window closes or drops).
    pub fn unregister_window(&self, window_id: WindowId) {
        let mut guard = self.inner.write();
        guard.by_window.remove(&window_id);
        guard.window_meta.remove(&window_id);
        guard.window_tab_slots.remove(&window_id);
        guard.window_pane_slots.remove(&window_id);
        guard.window_order.retain(|id| *id != window_id);
        guard.adopt_requests.remove(&window_id);
        guard.incoming_tabs.remove(&window_id);
        if guard
            .cross_window_drag_preview
            .as_ref()
            .is_some_and(|p| p.source_window_id == window_id || p.target_window_id == window_id)
        {
            guard.cross_window_drag_preview = None;
            self.drag_visual_mode
                .store(TabDragVisualMode::InWindow.to_u8(), Ordering::Release);
        }
        rebuild_worker_index(&mut guard);
    }

    /// Returns measured tab pill hit rectangles published by `window_id`.
    pub fn window_tab_slots(&self, window_id: WindowId) -> Vec<TabSlotRect> {
        self.inner
            .read()
            .window_tab_slots
            .get(&window_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Updates measured visible split-pane hit rectangles published by `window_id`.
    pub fn update_window_pane_slots(&self, window_id: WindowId, slots: Vec<PaneSlotRect>) {
        self.inner
            .write()
            .window_pane_slots
            .insert(window_id, slots);
    }

    /// Returns measured visible split-pane hit rectangles published by `window_id`.
    pub fn window_pane_slots(&self, window_id: WindowId) -> Vec<PaneSlotRect> {
        self.inner
            .read()
            .window_pane_slots
            .get(&window_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Updates the active cross-window drop preview.
    ///
    /// Returns `(changed, prev_target_window_id, next_target_window_id)` so the caller only
    /// notifies affected windows when the preview state actually transitions.
    pub fn set_cross_window_drag_preview(
        &self,
        next: Option<CrossWindowDragPreview>,
    ) -> (bool, Option<WindowId>, Option<WindowId>) {
        let mut guard = self.inner.write();
        if guard.cross_window_drag_preview == next {
            let cur_target = guard
                .cross_window_drag_preview
                .as_ref()
                .map(|p| p.target_window_id);
            return (false, cur_target, cur_target);
        }
        let prev_target = guard
            .cross_window_drag_preview
            .as_ref()
            .map(|p| p.target_window_id);
        let next_target = next.as_ref().map(|p| p.target_window_id);
        guard.cross_window_drag_preview = next;
        (true, prev_target, next_target)
    }

    /// Returns the active cross-window drop preview if it targets `window_id`.
    pub fn cross_window_drag_preview_for(
        &self,
        window_id: WindowId,
    ) -> Option<CrossWindowDragPreview> {
        self.inner
            .read()
            .cross_window_drag_preview
            .as_ref()
            .filter(|p| p.target_window_id == window_id)
            .cloned()
    }

    /// Updates the lock-free visual drag badge mode read by floating drag preview pills.
    #[inline]
    pub fn set_tab_drag_visual_mode(&self, mode: TabDragVisualMode) {
        self.drag_visual_mode.store(mode.to_u8(), Ordering::Release);
    }

    /// Writes `bytes` to a single live session across any open window; returns `true` if found.
    pub fn send_to_session(&self, session_id: SessionId, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        let worker = self.inner.read().workers.get(&session_id).cloned();
        if let Some(worker) = worker
            && !worker.is_closed()
        {
            worker.write_bytes(bytes.to_vec());
            return true;
        }
        false
    }

    /// Returns the number of currently registered open windows.
    pub fn window_count(&self) -> usize {
        self.inner.read().window_order.len()
    }

    // --- Cross-Window Live Tab Tear-Off & Merge (`P0.6`) ---

    /// Stages a detached tab transfer for pickup by a freshly spawned `PawshWorkbench` window.
    pub fn stage_detached_tab(&self, transfer: DetachedTabTransfer) -> u64 {
        let token = self.next_transfer_token.fetch_add(1, Ordering::Relaxed) + 1;
        self.inner.write().staged_tabs.insert(token, transfer);
        token
    }

    /// Takes a staged detached tab transfer by token (single-use).
    pub fn take_staged_tab(&self, token: u64) -> Option<DetachedTabTransfer> {
        self.inner.write().staged_tabs.remove(&token)
    }

    /// Queues a cross-window adopt request addressed to `req.source_window_id`.
    pub fn queue_adopt_request(&self, req: PendingWindowAdoptRequest) {
        self.inner
            .write()
            .adopt_requests
            .entry(req.source_window_id)
            .or_default()
            .push(req);
    }

    /// Drains all pending adopt requests addressed to `source_window_id`.
    pub fn take_adopt_requests(
        &self,
        source_window_id: WindowId,
    ) -> Vec<PendingWindowAdoptRequest> {
        self.inner
            .write()
            .adopt_requests
            .remove(&source_window_id)
            .unwrap_or_default()
    }

    /// Queues a detached live tab bundle for delivery into `target_window_id`.
    pub fn queue_incoming_tab(&self, target_window_id: WindowId, transfer: DetachedTabTransfer) {
        self.inner
            .write()
            .incoming_tabs
            .entry(target_window_id)
            .or_default()
            .push(transfer);
    }

    /// Drains all incoming live tab transfers waiting for `target_window_id`.
    pub fn take_incoming_tabs(&self, target_window_id: WindowId) -> Vec<DetachedTabTransfer> {
        self.inner
            .write()
            .incoming_tabs
            .remove(&target_window_id)
            .unwrap_or_default()
    }

    // --- Multi-Window Workspace Snapshot Registry (`P0.6`) ---

    /// Updates the persisted snapshot for `window_id`.
    pub fn update_window_snapshot(&self, window_id: WindowId, snapshot: PersistedWindowState) {
        self.inner
            .write()
            .window_snapshots
            .insert(window_id, snapshot);
    }

    /// Removes the persisted snapshot for `window_id` (when explicitly closed while other windows remain).
    pub fn remove_window_snapshot(&self, window_id: WindowId) {
        self.inner.write().window_snapshots.remove(&window_id);
    }

    /// Returns the shared process-wide recent/pinned workspace folders state, if initialized.
    pub fn recent_workspaces(&self) -> Option<RecentWorkspacesState> {
        self.inner.read().recent_workspaces.clone()
    }

    /// Updates the shared process-wide recent/pinned workspace folders state.
    pub fn set_recent_workspaces(&self, state: RecentWorkspacesState) {
        self.inner.write().recent_workspaces = Some(state);
    }

    /// Collects a complete multi-window [`WorkspaceState`] ordered by `window_order`.
    pub fn collect_workspace_state(
        &self,
        active_window_id: WindowId,
        saved_at_epoch_ms: u64,
    ) -> WorkspaceState {
        let guard = self.inner.read();
        let mut windows = Vec::new();
        for win_id in &guard.window_order {
            if let Some(snap) = guard.window_snapshots.get(win_id)
                && !snap.tabs.is_empty()
            {
                windows.push(snap.clone());
            }
        }
        // Include any snapshot whose window wasn't yet in window_order (e.g. during closing flush)
        for (win_id, snap) in &guard.window_snapshots {
            if !guard.window_order.contains(win_id) && !snap.tabs.is_empty() {
                windows.push(snap.clone());
            }
        }
        WorkspaceState {
            schema_version: WORKSPACE_STATE_VERSION,
            saved_at_epoch_ms,
            active_window_id: Some(format!("win-{}", active_window_id.as_u64())),
            windows,
        }
    }

    /// Helper for building a [`BroadcastTargetInfo`] record.
    #[allow(
        clippy::too_many_arguments,
        reason = "constructor maps flat window, tab, pane, and session metadata into BroadcastTargetInfo"
    )]
    pub fn make_target_info(
        window_id: WindowId,
        window_title: String,
        tab_id: TabId,
        tab_title: String,
        pane_id: PaneId,
        session_id: SessionId,
        label: String,
        transport_id: String,
        env_tag: Option<String>,
        connected: bool,
    ) -> BroadcastTargetInfo {
        BroadcastTargetInfo {
            window_id,
            window_title,
            tab_id,
            tab_title,
            pane_id,
            session_id,
            label,
            transport_id,
            env_tag,
            connected,
        }
    }
}

fn rebuild_worker_index(inner: &mut HubInner) {
    inner.workers.clear();
    for entries in inner.by_window.values() {
        for entry in entries {
            inner
                .workers
                .insert(entry.info.session_id, entry.worker.clone());
        }
    }
}

impl WorkspaceHub for WorkspaceHubState {
    fn list_targets(&self) -> Vec<BroadcastTargetInfo> {
        let guard = self.inner.read();
        let mut out = Vec::with_capacity(guard.workers.len());
        for window_id in &guard.window_order {
            if let Some(entries) = guard.by_window.get(window_id) {
                for entry in entries {
                    out.push(entry.info.clone());
                }
            }
        }
        out
    }

    fn send_bytes(&self, session_ids: &[SessionId], bytes: &[u8]) -> usize {
        if session_ids.is_empty() || bytes.is_empty() {
            return 0;
        }
        let workers: Vec<SessionWorkerHandle> = {
            let guard = self.inner.read();
            session_ids
                .iter()
                .filter_map(|sid| guard.workers.get(sid).cloned())
                .collect()
        };
        let mut sent = 0usize;
        for worker in workers {
            if !worker.is_closed() {
                worker.write_bytes(bytes.to_vec());
                sent += 1;
            }
        }
        sent
    }

    fn list_windows(&self) -> Vec<WorkspaceWindowInfo> {
        let guard = self.inner.read();
        let mut out = Vec::with_capacity(guard.window_order.len());
        for &window_id in &guard.window_order {
            if let Some((title, tab_count)) = guard.window_meta.get(&window_id) {
                out.push(WorkspaceWindowInfo {
                    window_id,
                    title: title.clone(),
                    tab_count: *tab_count,
                });
            }
        }
        out
    }

    fn update_window_tab_slots(&self, window_id: WindowId, slots: Vec<TabSlotRect>) {
        self.inner.write().window_tab_slots.insert(window_id, slots);
    }

    fn update_window_pane_slots(&self, window_id: WindowId, slots: Vec<PaneSlotRect>) {
        self.inner
            .write()
            .window_pane_slots
            .insert(window_id, slots);
    }

    fn active_tab_drag_visual_mode(&self) -> TabDragVisualMode {
        TabDragVisualMode::from_u8(self.drag_visual_mode.load(Ordering::Acquire))
    }
}

/// Process-wide GPUI [`Global`] shared across every `PawshWorkbench` and standalone
/// `PluginWindowView` window.
///
/// Updating `revision` via `cx.update_global::<AppSharedContext, _>(...)` automatically
/// wakes all observing sibling windows and standalone plugin windows (e.g. on live locale
/// switching, external config hot-reload, cross-window tab transfers, or UI updates).
pub struct AppSharedContext {
    pub revision: u64,
    pub locale_revision: u64,
    pub appearance_revision: u64,
    pub plugin_config_revision: u64,
    pub config_watch_revision: u64,
    pub last_config_watch_event: Option<Arc<SharedConfigWatchEvent>>,
    pub tab_transfer_revision: u64,
    pub recent_workspaces_revision: u64,
    #[cfg(feature = "external-plugins")]
    pub external_plugins_revision: u64,
    pub shared_motion_policy: Option<MotionPolicy>,
    pub ui_reduce_motion: Option<bool>,
    pub shared_ui_scale: f32,
    pub shared_ui_density: UiDensity,
    pub titlebar_buttons_revision: u64,
    pub shared_hidden_titlebar_buttons: Vec<String>,
    pub panel_docks_revision: u64,
    pub shared_plugin_panel_docks: BTreeMap<String, SidePanelDock>,
    pub shared_system_accent: Option<RgbColor>,
    pub shared_system_high_contrast: SystemHighContrast,
    pub shared_plugin_configs: HashMap<String, toml::Value>,
    pub runtime: Arc<Runtime>,
    pub workspace_hub: Arc<WorkspaceHubState>,
    pub log_runtime: Arc<LogRuntime>,
    pub updater: Arc<UpdateManager>,
    pub history_service: Arc<pawsh_core::HistoryService>,
    pub config_store: ConfigStore,
    pub cli_opts: CliLaunchOptions,
    pub config_watcher: Option<Arc<ConfigWatcherHandle>>,
    pub ipc_server: Option<Arc<IpcServerHandle>>,
    pub quake_hotkey_manager: Option<Arc<crate::workbench::quake_hotkey::GlobalQuakeHotkeyManager>>,
    #[cfg(feature = "external-plugins")]
    pub external_plugin_host: Option<pawsh_plugin_runtime::ExternalPluginHost>,
    #[cfg(feature = "external-plugins")]
    pub external_plugin_watcher: Option<Arc<pawsh_plugin_runtime::ExternalPluginWatcherHandle>>,
}

impl Global for AppSharedContext {}

impl AppSharedContext {
    pub fn bump_ui_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub fn bump_locale_revision(&mut self) {
        self.locale_revision = self.locale_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn publish_plugin_config(&mut self, plugin_id: &str, config: toml::Value) {
        self.shared_plugin_configs
            .insert(plugin_id.to_string(), config);
        self.plugin_config_revision = self.plugin_config_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn publish_config_watch_event(&mut self, event: ConfigWatchEvent) {
        self.config_watch_revision = self.config_watch_revision.saturating_add(1);
        let shared_ev = SharedConfigWatchEvent::from_watch_event(event, self.config_watch_revision);
        self.last_config_watch_event = Some(Arc::new(shared_ev));
        self.revision = self.revision.saturating_add(1);
    }

    pub fn bump_tab_transfer_revision(&mut self) {
        self.tab_transfer_revision = self.tab_transfer_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn bump_recent_workspaces_revision(&mut self) {
        self.recent_workspaces_revision = self.recent_workspaces_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    #[cfg(feature = "external-plugins")]
    pub fn bump_external_plugins_revision(&mut self) {
        self.external_plugins_revision = self.external_plugins_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    /// Returns the shared overall UI scale wrapped in a sanitized [`pawsh_ui::UiScale`].
    #[inline]
    #[must_use]
    pub fn ui_scale(&self) -> pawsh_ui::UiScale {
        pawsh_ui::UiScale::new(self.shared_ui_scale)
    }

    /// Returns the shared UI density converted to standalone [`pawsh_ui::DensityMode`].
    #[inline]
    #[must_use]
    pub const fn density_mode(&self) -> pawsh_ui::DensityMode {
        pawsh_ui::DensityMode::from_compact(self.shared_ui_density.is_compact())
    }

    pub fn bump_appearance_revision(
        &mut self,
        motion: MotionPolicy,
        ui_reduce_motion: Option<bool>,
        ui_scale: f32,
        ui_density: UiDensity,
        system_accent: Option<RgbColor>,
        system_high_contrast: SystemHighContrast,
    ) {
        self.shared_motion_policy = Some(motion);
        self.ui_reduce_motion = ui_reduce_motion;
        self.shared_ui_scale = pawsh_ui::UiScale::new(ui_scale).factor();
        self.shared_ui_density = ui_density;
        self.shared_system_accent = system_accent;
        self.shared_system_high_contrast = system_high_contrast;
        self.appearance_revision = self.appearance_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn publish_hidden_titlebar_buttons(&mut self, hidden: &[String]) {
        self.shared_hidden_titlebar_buttons =
            pawsh_config::UiSettings::normalize_hidden_titlebar_buttons(hidden);
        self.titlebar_buttons_revision = self.titlebar_buttons_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }

    pub fn publish_plugin_panel_docks(&mut self, docks: &BTreeMap<String, SidePanelDock>) {
        self.shared_plugin_panel_docks =
            pawsh_config::UiSettings::normalize_plugin_panel_docks(docks);
        self.panel_docks_revision = self.panel_docks_revision.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{
        SessionControlEvent, SessionTarget, SessionTransport, TerminalSize, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;

    struct DummyTransport {
        session_id: SessionId,
        target: SessionTarget,
        tx_written: mpsc::UnboundedSender<Vec<u8>>,
    }

    impl SessionTransport for DummyTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }

        fn target(&self) -> &SessionTarget {
            &self.target
        }

        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move {
                let (out_tx, output_rx) = mpsc::channel(4);
                let (ctrl_tx, control_rx) = mpsc::unbounded_channel();
                tokio::spawn(async move {
                    let _keep = (out_tx, ctrl_tx);
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                });
                Ok(TransportStreams {
                    output_rx,
                    control_rx,
                })
            })
        }

        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            let owned = data.to_vec();
            let tx = self.tx_written.clone();
            Box::pin(async move {
                let _ = tx.send(owned);
                Ok(())
            })
        }

        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { Ok(()) })
        }

        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async move { Ok(()) })
        }
    }

    #[test]
    fn workspace_hub_lists_targets_across_windows_and_broadcasts_bytes() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let hub = WorkspaceHubState::new();
        let (ctrl_tx, _ctrl_rx) = mpsc::unbounded_channel::<(SessionId, SessionControlEvent)>();
        let hooks = Arc::new(AtomicU64::new(0));
        let dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});

        let (w1_tx, mut w1_rx) = mpsc::unbounded_channel();
        let (w2_tx, mut w2_rx) = mpsc::unbounded_channel();

        let s1 = SessionId::new();
        let s2 = SessionId::new();
        let handle1 = SessionWorkerHandle::spawn(
            rt.handle(),
            s1,
            Box::new(DummyTransport {
                session_id: s1,
                target: SessionTarget::local_default(),
                tx_written: w1_tx,
            }),
            WorkerConfig::default(),
            Arc::clone(&hooks),
            Arc::clone(&dirty),
            ctrl_tx.clone(),
        );
        let handle2 = SessionWorkerHandle::spawn(
            rt.handle(),
            s2,
            Box::new(DummyTransport {
                session_id: s2,
                target: SessionTarget::local_default(),
                tx_written: w2_tx,
            }),
            WorkerConfig::default(),
            hooks,
            dirty,
            ctrl_tx,
        );

        let win1 = WindowId::new();
        let win2 = WindowId::new();
        let _ = SessionTarget::local_default();

        hub.sync_window(
            win1,
            vec![WindowSessionEntry {
                info: WorkspaceHubState::make_target_info(
                    win1,
                    "Window 1".into(),
                    TabId::new(),
                    "dev".into(),
                    PaneId::new(),
                    s1,
                    "dev-host".into(),
                    "ssh".into(),
                    Some("dev".into()),
                    true,
                ),
                worker: handle1.clone(),
            }],
        );
        hub.sync_window(
            win2,
            vec![WindowSessionEntry {
                info: WorkspaceHubState::make_target_info(
                    win2,
                    "Window 2".into(),
                    TabId::new(),
                    "prod".into(),
                    PaneId::new(),
                    s2,
                    "prod-host".into(),
                    "ssh".into(),
                    Some("prod".into()),
                    true,
                ),
                worker: handle2.clone(),
            }],
        );

        let targets = hub.list_targets();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].window_id, win1);
        assert_eq!(targets[1].window_id, win2);

        // Give spawned workers a moment to complete `start()` before writing.
        rt.block_on(async {
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        });

        let sent = hub.send_bytes(&[s1, s2], b"uptime\r");
        assert_eq!(sent, 2);

        let got1 = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), w1_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        let got2 = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), w2_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        assert_eq!(got1, b"uptime\r");
        assert_eq!(got2, b"uptime\r");

        hub.unregister_window(win1);
        assert_eq!(hub.list_targets().len(), 1);
        handle1.close();
        handle2.close();
    }

    #[test]
    fn cross_window_tab_transfer_repoints_control_router_and_preserves_live_worker() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap(),
        );
        let hub = WorkspaceHubState::new();
        let hub_tx = hub.ensure_control_router(&rt);

        let (win1_tx, mut win1_rx) = mpsc::unbounded_channel();
        let (win2_tx, mut win2_rx) = mpsc::unbounded_channel();
        let (written_tx, mut written_rx) = mpsc::unbounded_channel();

        let sid = SessionId::new();
        let pid = PaneId::new();
        let win1 = WindowId::new();
        let win2 = WindowId::new();

        hub.set_session_control_route(sid, win1_tx);

        let dirty_slot = Arc::new(RwLock::new(Arc::new(Notify::new())));
        let dirty_slot_cb = Arc::clone(&dirty_slot);
        let on_dirty: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            dirty_slot_cb.read().notify_one();
        });
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            sid,
            Box::new(DummyTransport {
                session_id: sid,
                target: SessionTarget::local_default(),
                tx_written: written_tx,
            }),
            WorkerConfig::default(),
            Arc::new(AtomicU64::new(0)),
            on_dirty,
            hub_tx.clone(),
        );

        // Route initially delivers to window 1.
        hub_tx
            .send((sid, SessionControlEvent::TitleChanged("win1".into())))
            .unwrap();
        let (_, ev1) = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), win1_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        assert!(matches!(ev1, SessionControlEvent::TitleChanged(t) if t == "win1"));

        // Stage tab transfer & adopt into window 2 without closing worker.
        let tab = WorkspaceTab::single_pane("Live Tab", pid, sid);
        let tab_id = tab.id;
        let mut sessions = HashMap::new();
        sessions.insert(
            sid,
            DetachedSessionBundle {
                meta: CoreSessionMeta::new(
                    sid,
                    SessionTarget::local_default(),
                    TerminalSize::default(),
                ),
                worker: worker.clone(),
                dirty_slot,
            },
        );
        let token =
            hub.stage_detached_tab(DetachedTabTransfer::single(win1, tab, sessions, None, true));
        let taken = hub.take_staged_tab(token).expect("staged tab");
        assert_eq!(taken.active_tab_id, tab_id);
        assert_eq!(taken.tabs[0].tab.id, tab_id);
        assert!(hub.take_staged_tab(token).is_none());

        // Re-point route to window 2; future control events arrive at window 2 and worker stays live!
        hub.set_session_control_route(sid, win2_tx);
        hub_tx
            .send((sid, SessionControlEvent::TitleChanged("win2".into())))
            .unwrap();
        let (_, ev2) = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), win2_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        assert!(matches!(ev2, SessionControlEvent::TitleChanged(t) if t == "win2"));

        rt.block_on(async {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        });
        let adopted_worker = &taken.sessions[&sid].worker;
        assert!(!adopted_worker.is_closed());
        adopted_worker.write_bytes(b"echo alive\r".to_vec());
        let written = rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), written_rx.recv())
                .await
                .unwrap()
                .unwrap()
        });
        assert_eq!(written, b"echo alive\r");

        // Verify adopt request & incoming tab queues round-trip cleanly.
        hub.queue_adopt_request(PendingWindowAdoptRequest {
            source_window_id: win1,
            tab_id,
            target_window_id: win2,
            target_tab_id: None,
            place_after: false,
        });
        let reqs = hub.take_adopt_requests(win1);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].target_window_id, win2);

        hub.queue_incoming_tab(win2, taken);
        let incoming = hub.take_incoming_tabs(win2);
        assert_eq!(incoming.len(), 1);

        hub.remove_session_control_route(sid);
        worker.close();
    }

    #[test]
    fn shared_context_bump_appearance_revision_updates_system_accent() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let store = ConfigStore::at_dir(std::env::temp_dir().join("pawsh-hub-accent-test"));
        let log_runtime = LogRuntime::init(&pawsh_config::LogConfig::default(), store.root_dir());
        let updater = UpdateManager::new(
            Arc::new(rt),
            store.root_dir(),
            &pawsh_config::UpdateSettings::default(),
            true,
        );
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut shared = AppSharedContext {
            revision: 1,
            locale_revision: 1,
            appearance_revision: 1,
            plugin_config_revision: 0,
            config_watch_revision: 0,
            last_config_watch_event: None,
            tab_transfer_revision: 0,
            recent_workspaces_revision: 0,
            #[cfg(feature = "external-plugins")]
            external_plugins_revision: 0,
            shared_motion_policy: None,
            ui_reduce_motion: None,
            shared_ui_scale: 1.0,
            shared_ui_density: UiDensity::Comfortable,
            titlebar_buttons_revision: 0,
            shared_hidden_titlebar_buttons: Vec::new(),
            panel_docks_revision: 0,
            shared_plugin_panel_docks: BTreeMap::new(),
            shared_system_accent: None,
            shared_system_high_contrast: SystemHighContrast::inactive(),
            shared_plugin_configs: HashMap::new(),
            runtime,
            workspace_hub: Arc::new(WorkspaceHubState::new()),
            log_runtime,
            updater,
            history_service: pawsh_core::HistoryService::in_memory_seeded(Vec::new()),
            config_store: store,
            cli_opts: CliLaunchOptions::default(),
            config_watcher: None,
            ipc_server: None,
            quake_hotkey_manager: None,
            #[cfg(feature = "external-plugins")]
            external_plugin_host: None,
            #[cfg(feature = "external-plugins")]
            external_plugin_watcher: None,
        };

        let accent = RgbColor::from_u32(0xA3671E);
        let hc = SystemHighContrast {
            active: true,
            preferred_tone: Some(pawsh_core::ThemeTone::Dark),
        };
        shared.bump_appearance_revision(
            MotionPolicy::instant(),
            Some(false),
            1.0,
            UiDensity::Compact,
            Some(accent),
            hc,
        );
        assert_eq!(shared.appearance_revision, 2);
        assert_eq!(shared.revision, 2);
        assert_eq!(shared.shared_ui_density, UiDensity::Compact);
        assert_eq!(shared.shared_system_accent, Some(accent));
        assert_eq!(shared.shared_system_high_contrast, hc);
        assert_eq!(shared.ui_reduce_motion, Some(false));
    }
}
