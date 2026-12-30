//! Decoupled cross-plugin runtime service registry and core/domain service traits.
//!
//! Enables plugins (e.g. `pawsh.ssh`, `pawsh.telemetry`, `pawsh.broadcast`, `pawsh.sftp`,
//! `pawsh.scp`, `pawsh.ssh_tunnels`) to publish and consume typed `Arc<T>` services at runtime
//! with **zero** cross-plugin compile-time dependencies. Services registered by a plugin are
//! automatically purged when that plugin deactivates.

use crate::commands::CommandId;
use crate::events::{
    CommandExecutionContext, CommandInterceptDecision, HostAction, TerminalLineEvent,
    TerminalRawChunkEvent,
};
use arc_swap::ArcSwap;
use bitflags::bitflags;
use parking_lot::{Mutex, RwLock};
use pawsh_config::{KeybindingConflict, KeybindingsConfig, SidePanelDock};
use pawsh_core::{
    EnvironmentVisualStyle, MinimapSnapshot, PaneId, PluginId, RgbColor, SearchMatchSnapshot,
    SearchQuery, SessionId, SessionScrollMetrics, SessionTarget, SessionTransport,
    SessionWatermark, TabId, TerminalSize, ThemePalette, TransportError, WindowId,
};
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

/// Owner ID used for built-in Core services registered in [`ServiceRegistry`].
pub const CORE_SERVICE_OWNER: &str = "pawsh.core";

type ErasedService = Arc<dyn Any + Send + Sync>;
type ServiceEntry = (PluginId, ErasedService);

/// Thread-safe, `TypeId`-keyed runtime service locator owned by [`crate::PluginHost`].
///
/// Every entry tracks its owning [`PluginId`] so deactivating a plugin purges 100% of the
/// services it registered.
#[derive(Default)]
pub struct ServiceRegistry {
    entries: RwLock<HashMap<TypeId, ServiceEntry>>,
}

impl fmt::Debug for ServiceRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceRegistry")
            .field("count", &self.entries.read().len())
            .finish()
    }
}

impl ServiceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a typed `Arc<T>` service owned by `owner`.
    pub fn register<T: Send + Sync + 'static>(&self, owner: PluginId, service: Arc<T>) {
        let any_arc: Arc<dyn Any + Send + Sync> = service;
        self.entries
            .write()
            .insert(TypeId::of::<T>(), (owner, any_arc));
    }

    /// Registers a built-in Core service (never purged when optional plugins deactivate).
    pub fn register_core<T: Send + Sync + 'static>(&self, service: Arc<T>) {
        self.register(PluginId::from(CORE_SERVICE_OWNER), service);
    }

    /// Internal helper used by [`crate::PluginHost`] to commit staged plugin services.
    pub(crate) fn register_raw(
        &self,
        type_id: TypeId,
        owner: PluginId,
        service: Arc<dyn Any + Send + Sync>,
    ) {
        self.entries.write().insert(type_id, (owner, service));
    }

    /// Retrieves a registered service of concrete type `T`, if active.
    #[inline]
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let guard = self.entries.read();
        let (_, entry) = guard.get(&TypeId::of::<T>())?;
        Arc::clone(entry).downcast::<T>().ok()
    }

    /// Returns `true` if a service of type `T` is currently registered.
    #[inline]
    pub fn contains<T: Send + Sync + 'static>(&self) -> bool {
        self.entries.read().contains_key(&TypeId::of::<T>())
    }

    /// Purges every service owned by `owner`.
    pub fn unregister_owner(&self, owner: &PluginId) {
        self.entries.write().retain(|_, (o, _)| o != owner);
    }

    /// Total number of currently registered services.
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    /// Returns `true` when no services are registered.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }
}

/// Transport-agnostic remote command execution service (e.g. registered by `pawsh.ssh` and
/// consumed by `pawsh.telemetry` without any compile-time coupling to `pawsh-ssh`).
pub trait RemoteCommandRunner: Send + Sync {
    /// Returns `true` if `session_id` belongs to a live remote transport supporting exec channels.
    fn supports_session(&self, session_id: SessionId) -> bool;

    /// Executes a non-interactive one-shot command on an independent exec channel (zero PTY impact).
    fn exec<'a>(
        &'a self,
        session_id: SessionId,
        command: &'a str,
        timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>;

    /// Constructs a live streaming [`SessionTransport`] executing `command` on an independent
    /// multiplexed channel over an already-authenticated remote session `host_session_id`
    /// (zero re-authentication and zero impact on `host_session_id`'s interactive shell).
    fn create_exec_transport(
        &self,
        _new_session_id: SessionId,
        _host_session_id: SessionId,
        _target: SessionTarget,
        _command: String,
        _allocate_pty: bool,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        Err(TransportError::Unsupported(
            "remote exec transport is not supported by this runner".to_string(),
        ))
    }
}

/// Read-only descriptor of an open terminal pane across all Pawsh windows (for multi-window broadcast).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastTargetInfo {
    pub window_id: WindowId,
    pub window_title: String,
    pub tab_id: TabId,
    pub tab_title: String,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub label: String,
    pub transport_id: String,
    pub env_tag: Option<String>,
    pub connected: bool,
}

/// Read-only summary of an open Pawsh top-level application window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceWindowInfo {
    pub window_id: WindowId,
    pub title: String,
    pub tab_count: usize,
}

/// Measured tab pill geometry in target window logical coordinates used for cross-window drop
/// insertion hit-testing and preview rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabSlotRect {
    pub tab_id: TabId,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Measured visible split-pane geometry in window-local logical coordinates used for
/// Windows-Snap-style drag-tab-to-split hit-testing and drop-preview rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneSlotRect {
    pub pane_id: PaneId,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Live visual state shown inside a floating tab drag preview pill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "variants share the Window suffix for domain clarity"
)]
#[repr(u8)]
pub enum TabDragVisualMode {
    #[default]
    InWindow = 0,
    DetachNewWindow = 1,
    DockIntoWindow = 2,
}

impl TabDragVisualMode {
    #[inline]
    pub const fn to_u8(self) -> u8 {
        self as u8
    }

    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::DetachNewWindow,
            2 => Self::DockIntoWindow,
            _ => Self::InWindow,
        }
    }
}

/// Tab group metadata carried across windows when dragging an entire group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdoptedTabGroupInfo {
    pub name: String,
    pub color: String,
    pub collapsed: bool,
}

/// Organization metadata (pins, optional group, per-tab watermarks) transferred alongside
/// detached tabs so cross-window tear-off and dock-in preserve full tab state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdoptedTabOrgMetadata {
    pub pinned_tabs: Vec<TabId>,
    pub group: Option<AdoptedTabGroupInfo>,
    pub group_tabs: Vec<TabId>,
    pub tab_watermarks: Vec<(TabId, SessionWatermark)>,
}

/// Core multi-window workspace hub service enabling cross-window session discovery and
/// lock-free FIFO input broadcasting (`pawsh.broadcast`).
pub trait WorkspaceHub: Send + Sync {
    /// Lists every open terminal pane across all live Pawsh application windows.
    fn list_targets(&self) -> Vec<BroadcastTargetInfo>;

    /// Writes `bytes` concurrently to every listed live session and returns how many accepted input.
    fn send_bytes(&self, session_ids: &[SessionId], bytes: &[u8]) -> usize;

    /// Lists all currently open Pawsh top-level application windows.
    fn list_windows(&self) -> Vec<WorkspaceWindowInfo> {
        Vec::new()
    }

    /// Publishes measured tab pill hit rectangles (window-local logical coordinates) for `window_id`.
    fn update_window_tab_slots(&self, _window_id: WindowId, _slots: Vec<TabSlotRect>) {}

    /// Publishes measured visible pane hit rectangles (window-local logical coordinates) for `window_id`.
    fn update_window_pane_slots(&self, _window_id: WindowId, _slots: Vec<PaneSlotRect>) {}

    /// Returns the live visual drag badge mode updated by the active tab drag tracker.
    fn active_tab_drag_visual_mode(&self) -> TabDragVisualMode {
        TabDragVisualMode::InWindow
    }
}

/// Shared Core handle to Pawsh's dedicated `"pawsh-io"` Tokio runtime so async plugins
/// (`telemetry`, `sftp`, `scp`, `ssh_tunnels`) never spawn redundant thread pools.
#[derive(Clone, Debug)]
pub struct AsyncRuntimeService(pub tokio::runtime::Handle);

impl AsyncRuntimeService {
    #[inline]
    pub fn handle(&self) -> &tokio::runtime::Handle {
        &self.0
    }
}

/// Read-only snapshot of a Chrome-like tab group published by `pawsh.tabs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabGroupSnapshot {
    pub id: u64,
    pub name: String,
    pub color: String,
    pub collapsed: bool,
    pub tab_ids: Vec<TabId>,
}

/// Read-only snapshot of workspace tab organization (pins, groups, unread hints)
/// consumed by sidebar views (e.g. `pawsh.ssh`) with zero cross-plugin compile-time deps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabOrgSnapshot {
    pub pinned_tabs: Vec<TabId>,
    pub groups: Vec<TabGroupSnapshot>,
    pub unread_tabs: Vec<TabId>,
    pub unread_sessions: Vec<SessionId>,
}

/// Shared drag-and-drop payload for reordering tabs, tab groups, and split panes across the
/// top tab strip, split pane headers, and left sidebar views with zero cross-plugin compile-time
/// dependencies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabDragPayload {
    Tab {
        source_window_id: WindowId,
        tab_id: TabId,
        title: String,
        color: Option<String>,
        pinned: bool,
    },
    Group {
        source_window_id: WindowId,
        group_id: u64,
        name: String,
        color: String,
        count: usize,
    },
    Pane {
        source_window_id: WindowId,
        tab_id: TabId,
        pane_id: PaneId,
        title: String,
        color: Option<String>,
    },
}

impl TabDragPayload {
    /// Returns the originating window ID for a dragged tab, group, or split pane.
    #[inline]
    pub const fn source_window_id(&self) -> WindowId {
        match self {
            Self::Tab {
                source_window_id, ..
            }
            | Self::Group {
                source_window_id, ..
            }
            | Self::Pane {
                source_window_id, ..
            } => *source_window_id,
        }
    }

    /// Returns the human-readable title/name carried by this drag payload.
    #[inline]
    pub fn display_label(&self) -> &str {
        match self {
            Self::Tab { title, .. } | Self::Pane { title, .. } => title.as_str(),
            Self::Group { name, .. } => name.as_str(),
        }
    }
}

/// Live visual drop-slot indicator shared across the top tab strip and left sidebar views
/// while dragging a tab or group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabDropIndicator {
    BeforeTab(TabId),
    AfterTab(TabId),
    IntoGroup(u64),
    BeforeGroup(u64),
    AfterGroup(u64),
}

/// Decoupled cross-plugin service published by `pawsh.tabs` for tab organization, grouping,
/// context menus, and drag-and-drop tree views.
pub trait TabOrganizationProvider: Send + Sync {
    /// Returns the current workspace tab organization snapshot.
    fn snapshot(&self) -> TabOrgSnapshot;

    /// Returns `true` if `tab_id` is currently pinned.
    fn is_pinned(&self, tab_id: TabId) -> bool {
        self.snapshot().pinned_tabs.contains(&tab_id)
    }

    /// Returns `true` if `tab_id` has unseen background output activity.
    fn has_unread_tab(&self, tab_id: TabId) -> bool {
        self.snapshot().unread_tabs.contains(&tab_id)
    }

    /// Returns `true` if `session_id` has unseen background output activity.
    fn has_unread_session(&self, session_id: SessionId) -> bool {
        self.snapshot().unread_sessions.contains(&session_id)
    }

    /// Toggles collapse state of a tab group by ID (returns `true` if the group existed).
    fn toggle_group_collapsed(&self, group_id: u64) -> bool;

    /// Returns deferred [`HostAction`]s to open the right-click context menu for `tab_id`
    /// anchored at viewport coordinates `(anchor_x, anchor_y)`.
    fn open_tab_context_menu(
        &self,
        _tab_id: TabId,
        _session_id: Option<SessionId>,
        _anchor_x: f32,
        _anchor_y: f32,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to open the right-click context menu for `group_id`
    /// anchored at viewport coordinates `(anchor_x, anchor_y)`.
    fn open_group_context_menu(
        &self,
        _group_id: u64,
        _anchor_x: f32,
        _anchor_y: f32,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to create a new colored group containing `tab_id`.
    fn create_group_for_tab(&self, _tab_id: TabId) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to collapse or expand all tab groups.
    fn set_all_groups_collapsed(&self, _collapsed: bool) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to pin or unpin `tab_id`.
    fn toggle_pin_tab(&self, _tab_id: TabId) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns the active drag-and-drop insertion indicator, if any.
    fn drag_indicator(&self) -> Option<TabDropIndicator> {
        None
    }

    /// Returns deferred [`HostAction`]s to update or clear the live drag-and-drop indicator.
    fn set_drag_indicator(&self, _indicator: Option<TabDropIndicator>) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to drop `payload` before or after `target_tab_id`.
    fn drop_on_tab(
        &self,
        _payload: TabDragPayload,
        _target_window_id: WindowId,
        _target_tab_id: TabId,
        _place_after: bool,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns deferred [`HostAction`]s to drop `payload` into or adjacent to `target_group_id`.
    fn drop_on_group(
        &self,
        _payload: TabDragPayload,
        _target_window_id: WindowId,
        _target_group_id: u64,
        _place_after: bool,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Returns any per-tab watermark override configured for `tab_id`.
    fn resolve_tab_watermark(&self, _tab_id: TabId) -> Option<SessionWatermark> {
        None
    }

    /// Restores pin, group, and watermark metadata for tabs adopted from another window.
    fn apply_adopted_tab_metadata(&self, _meta: AdoptedTabOrgMetadata) {}

    /// Migrates live per-session metadata (tab ownership, unread hints, watermarks, OSC 9;4
    /// progress) from `from_tab` to `to_tab` before closing or shrinking `from_tab` during
    /// split-docking or break-pane operations.
    fn migrate_sessions_to_tab(
        &self,
        _from_tab: TabId,
        _to_tab: TabId,
        _session_ids: &[SessionId],
    ) {
    }

    /// Registers sessions adopted into `target_tab` via cross-window split-drop, carrying over
    /// an optional watermark onto each adopted session without altering `target_tab`'s own
    /// tab-level watermark, pin, or group state.
    fn adopt_split_sessions(
        &self,
        _target_tab: TabId,
        _session_ids: &[SessionId],
        _watermark: Option<SessionWatermark>,
    ) {
    }
}

/// Core-registered read-only terminal session inspection service consumed by `pawsh.search`
/// and `pawsh.minimap` without coupling `pawsh-plugin-api` or plugins to `pawsh-term`.
pub trait TerminalSessionInspector: Send + Sync {
    /// Returns current scrollback and viewport metrics for `session_id`.
    fn scroll_metrics(&self, session_id: SessionId) -> Option<SessionScrollMetrics>;

    /// Samples a strided minimap snapshot (`max_buckets` clamped by the engine).
    fn sample_minimap(
        &self,
        session_id: SessionId,
        max_buckets: usize,
    ) -> Option<Arc<MinimapSnapshot>>;

    /// Searches `session_id` for `query` with cooperative atomic cancellation
    /// (aborts early and returns `None` if `cancel` no longer equals `cancel_seq`).
    fn search_session(
        &self,
        session_id: SessionId,
        query: &SearchQuery,
        cancel: Arc<AtomicU64>,
        cancel_seq: u64,
    ) -> Option<SearchMatchSnapshot>;

    /// Releases cached search state for `session_id`.
    fn clear_search_cache(&self, session_id: SessionId);

    /// Returns the currently selected terminal text for `session_id`, if any.
    fn selected_text(&self, _session_id: SessionId) -> Option<String> {
        None
    }
}

/// Decoupled read-only encryption key derivation service published by `pawsh.cloud_sync`
/// in [`ServiceRegistry`] when active, allowing optional plugins (e.g. `pawsh.ai` local
/// chat history) to check whether the Cloud Sync vault is unlocked and derive domain-separated
/// 256-bit keys for local at-rest AEAD encryption with zero cross-plugin compile-time coupling.
pub trait LocalVaultKeyProvider: Send + Sync {
    /// Returns `true` when the user's vault is currently active and unlocked in memory.
    fn is_vault_unlocked(&self) -> bool;

    /// Monotonic counter incremented whenever the vault locks or unlocks, allowing callers to
    /// invalidate cached derived subkeys immediately upon lock or passphrase rotation.
    fn vault_unlock_epoch(&self) -> u64;

    /// Derives a deterministic, domain-separated 256-bit key for `domain` and `salt` while the
    /// vault is unlocked, or `None` when locked.
    fn derive_local_key(&self, domain: &str, salt: &[u8]) -> Option<zeroize::Zeroizing<[u8; 32]>>;
}

/// Core-registered read-only configuration snapshot bridge enabling plugins such as
/// `pawsh.cloud_sync` to inspect serialized `config.toml` tables and `<config_root>` from
/// background tasks without coupling `pawsh-plugin-api` to `pawsh-config` internals.
pub trait SettingsSnapshotProvider: Send + Sync {
    /// Returns the current monotonic config revision and serialized `AppConfig` as a `toml::Table`.
    fn current_config_table(&self) -> (u64, toml::Table);

    /// Returns the active Pawsh configuration root directory (`<config_root>`).
    fn config_root(&self) -> PathBuf;
}

/// Lock-free core service storing active per-plugin [`SidePanelDock`] preferences (`Left` /
/// `Right`) registered in [`ServiceRegistry`] so `WorkspaceRenderView::effective_panel_dock`
/// and `UiExtensionRegistry::render_docked_side_panels` resolve side-panel placement without
/// invasive edits to individual plugins.
pub struct PanelDockRegistry {
    docks: ArcSwap<BTreeMap<String, SidePanelDock>>,
    write_lock: Mutex<()>,
}

impl Default for PanelDockRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PanelDockRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PanelDockRegistry")
            .field("overrides", &self.docks.load().len())
            .finish_non_exhaustive()
    }
}

impl PanelDockRegistry {
    pub fn new() -> Self {
        Self {
            docks: ArcSwap::from_pointee(BTreeMap::new()),
            write_lock: Mutex::new(()),
        }
    }

    pub fn from_map(docks: BTreeMap<String, SidePanelDock>) -> Self {
        Self {
            docks: ArcSwap::from_pointee(docks),
            write_lock: Mutex::new(()),
        }
    }

    /// Resolves the effective [`SidePanelDock`] for `plugin_id`, falling back to `default_dock`.
    #[inline]
    pub fn effective(&self, plugin_id: &str, default_dock: SidePanelDock) -> SidePanelDock {
        let trimmed = plugin_id.trim();
        if trimmed.is_empty() {
            return default_dock;
        }
        self.docks
            .load()
            .get(trimmed)
            .copied()
            .unwrap_or(default_dock)
    }

    /// Returns any explicit override configured for `plugin_id`.
    #[inline]
    pub fn get(&self, plugin_id: &str) -> Option<SidePanelDock> {
        self.docks.load().get(plugin_id.trim()).copied()
    }

    /// Sets the dock edge override for `plugin_id`.
    pub fn set(&self, plugin_id: impl Into<String>, dock: SidePanelDock) {
        let key = plugin_id.into();
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return;
        }
        let _guard = self.write_lock.lock();
        let mut next = (**self.docks.load()).clone();
        next.insert(trimmed.to_string(), dock);
        self.docks.store(Arc::new(next));
    }

    /// Replaces the full override map atomically from `docks`.
    pub fn sync_from(&self, docks: &BTreeMap<String, SidePanelDock>) {
        let _guard = self.write_lock.lock();
        let mut clean = BTreeMap::new();
        for (k, &v) in docks {
            let trimmed = k.trim();
            if !trimmed.is_empty() {
                clean.insert(trimmed.to_string(), v);
            }
        }
        self.docks.store(Arc::new(clean));
    }

    /// Returns a cloned snapshot of all explicit dock overrides.
    pub fn snapshot(&self) -> BTreeMap<String, SidePanelDock> {
        (**self.docks.load()).clone()
    }
}

/// Thread-safe per-session search highlight snapshot store registered in [`ServiceRegistry`]
/// and shared lock-freely between `TerminalCanvas`, `pawsh.search`, and `pawsh.minimap`.
#[derive(Default)]
pub struct SearchOverlayStore {
    entries: RwLock<HashMap<SessionId, Arc<SearchMatchSnapshot>>>,
}

impl fmt::Debug for SearchOverlayStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchOverlayStore")
            .field("sessions", &self.entries.read().len())
            .finish()
    }
}

impl SearchOverlayStore {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn get(&self, session_id: SessionId) -> Option<Arc<SearchMatchSnapshot>> {
        self.entries.read().get(&session_id).cloned()
    }

    pub fn set(&self, session_id: SessionId, snapshot: Arc<SearchMatchSnapshot>) {
        self.entries.write().insert(session_id, snapshot);
    }

    pub fn remove(&self, session_id: SessionId) -> Option<Arc<SearchMatchSnapshot>> {
        self.entries.write().remove(&session_id)
    }

    pub fn clear(&self) {
        self.entries.write().clear();
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }
}

/// Core-registered read-only provider exposing active user `[keybindings]` overrides and
/// detected conflicts to plugins (`pawsh.shortcuts_hud`, `pawsh.command_palette`).
pub trait KeybindingsSnapshotProvider: Send + Sync {
    /// Returns the active user keybinding overrides from `config.toml`.
    fn current_overrides(&self) -> KeybindingsConfig;

    /// Returns currently detected keybinding conflicts on the active platform.
    fn active_conflicts(&self) -> Vec<KeybindingConflict> {
        Vec::new()
    }
}

bitflags! {
    /// Dynamic stream-interest bitmask declared by [`TerminalOutputObserver::interest`].
    ///
    /// Allows [`TerminalOutputObserverRegistry`] and `SessionObserverBridge` to attach or detach
    /// line, raw-output, and raw-input subscriptions independently — keeping `pawsh-term` on its
    /// ~1ns zero-overhead fast path whenever active observers currently want no streams (for
    /// example, an idle recorder or triggers with zero enabled rules).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ObserverInterest: u8 {
        /// Observer is currently idle and requires no terminal I/O subscriptions.
        const EMPTY      = 0;
        /// Observer wants bounded completed output lines (`on_line_output`).
        const LINE       = 1 << 0;
        /// Observer wants raw PTY output byte chunks (`on_raw_chunk` with `is_output == true`).
        const RAW_OUTPUT = 1 << 1;
        /// Observer wants raw terminal input byte chunks (`on_raw_chunk` with `is_output == false`).
        const RAW_INPUT  = 1 << 2;
        /// Observer wants all terminal I/O streams.
        const ALL        = Self::LINE.bits() | Self::RAW_OUTPUT.bits() | Self::RAW_INPUT.bits();
    }
}

impl ObserverInterest {
    #[inline]
    pub const fn wants_line(self) -> bool {
        self.contains(Self::LINE)
    }

    #[inline]
    pub const fn wants_raw_output(self) -> bool {
        self.contains(Self::RAW_OUTPUT)
    }

    #[inline]
    pub const fn wants_raw_input(self) -> bool {
        self.contains(Self::RAW_INPUT)
    }

    #[inline]
    pub const fn wants_any_raw(self) -> bool {
        self.intersects(Self::RAW_OUTPUT.union(Self::RAW_INPUT))
    }
}

/// Non-blocking observer trait implemented by plugins such as `pawsh.triggers` and
/// `pawsh.recorder` to consume bounded terminal line and raw I/O events without stalling VTE.
pub trait TerminalOutputObserver: Send + Sync + 'static {
    /// Declares which terminal I/O streams this observer currently wants to receive.
    ///
    /// Defaults to [`ObserverInterest::ALL`] for backwards compatibility. Observers whose
    /// interest toggles at runtime (e.g. starting/stopping a recording or enabling a trigger
    /// rule) should call [`TerminalOutputObserverRegistry::refresh_interest`] after mutating
    /// their internal state.
    fn interest(&self) -> ObserverInterest {
        ObserverInterest::ALL
    }

    /// Invoked when a bounded terminal line completes (default no-op).
    fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
        Vec::new()
    }

    /// Invoked when a bounded raw terminal output/input chunk arrives (default no-op).
    fn on_raw_chunk(&self, _event: &TerminalRawChunkEvent) {}

    /// Invoked when a live session changes grid size (for `.cast` resize records; default no-op).
    fn on_session_resize(&self, _session_id: SessionId, _size: TerminalSize) {}
}

type ObserverEntries = Vec<(PluginId, Arc<dyn TerminalOutputObserver>)>;

/// Lock-free-read registry of active [`TerminalOutputObserver`] instances managed by
/// [`crate::PluginHost`].
///
/// Uses [`ArcSwap`] on the read path so high-frequency PTY output, line, and input dispatch
/// never acquires a lock or clones `Vec`s / `PluginId`s. Automatically purges observers when
/// their owning plugin deactivates, isolates panics, and publishes dynamic [`ObserverInterest`]
/// updates via `interest_notify()` / `wait_interest_change()`.
pub struct TerminalOutputObserverRegistry {
    observers: ArcSwap<ObserverEntries>,
    write_lock: Mutex<()>,
    interest_mask: AtomicU8,
    interest_revision: AtomicU64,
    interest_notify: Arc<Notify>,
}

impl Default for TerminalOutputObserverRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for TerminalOutputObserverRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalOutputObserverRegistry")
            .field("count", &self.len())
            .field("interest", &self.interest())
            .field("interest_revision", &self.interest_revision())
            .finish_non_exhaustive()
    }
}

impl TerminalOutputObserverRegistry {
    pub fn new() -> Self {
        Self {
            observers: ArcSwap::from_pointee(Vec::new()),
            write_lock: Mutex::new(()),
            interest_mask: AtomicU8::new(ObserverInterest::EMPTY.bits()),
            interest_revision: AtomicU64::new(0),
            interest_notify: Arc::new(Notify::new()),
        }
    }

    pub fn register(&self, owner: PluginId, observer: Arc<dyn TerminalOutputObserver>) {
        let _guard = self.write_lock.lock();
        let current = self.observers.load();
        let mut next = Vec::with_capacity(current.len() + 1);
        next.extend(current.iter().cloned());
        next.push((owner, observer));
        let next_arc = Arc::new(next);
        self.observers.store(Arc::clone(&next_arc));
        self.publish_interest_locked(&next_arc);
    }

    pub fn unregister_owner(&self, owner: &PluginId) {
        let _guard = self.write_lock.lock();
        let current = self.observers.load();
        if !current.iter().any(|(o, _)| o == owner) {
            return;
        }
        let next: ObserverEntries = current
            .iter()
            .filter(|(o, _)| o != owner)
            .cloned()
            .collect();
        let next_arc = Arc::new(next);
        self.observers.store(Arc::clone(&next_arc));
        self.publish_interest_locked(&next_arc);
    }

    /// Re-queries [`TerminalOutputObserver::interest`] across all registered observers, updates
    /// the lock-free aggregated bitmask, and wakes bridge tasks if the mask changed.
    pub fn refresh_interest(&self) -> ObserverInterest {
        let _guard = self.write_lock.lock();
        let current = self.observers.load();
        self.publish_interest_locked(&current)
    }

    fn publish_interest_locked(&self, entries: &ObserverEntries) -> ObserverInterest {
        let mut combined = ObserverInterest::EMPTY;
        for (owner, observer) in entries {
            combined |= observer_interest_safe(owner, observer.as_ref());
        }
        let prev = self.interest_mask.swap(combined.bits(), Ordering::AcqRel);
        if prev != combined.bits() {
            self.interest_revision.fetch_add(1, Ordering::Release);
            self.interest_notify.notify_waiters();
        }
        combined
    }

    /// Lock-free aggregated [`ObserverInterest`] bitmask across all registered observers.
    #[inline]
    pub fn interest(&self) -> ObserverInterest {
        ObserverInterest::from_bits_truncate(self.interest_mask.load(Ordering::Acquire))
    }

    /// Returns `true` when at least one active observer wants any stream bit in `mask`.
    #[inline]
    pub fn has_interest(&self, mask: ObserverInterest) -> bool {
        self.interest().intersects(mask)
    }

    /// Monotonic counter incremented whenever [`Self::interest`] changes.
    #[inline]
    pub fn interest_revision(&self) -> u64 {
        self.interest_revision.load(Ordering::Acquire)
    }

    /// Shared async wakeup signal notified whenever [`Self::interest`] transitions.
    #[inline]
    pub fn interest_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.interest_notify)
    }

    /// Suspends until [`Self::interest_revision`] differs from `last_revision`, returning
    /// `(new_revision, current_interest)` with zero missed wakeups and zero polling.
    pub async fn wait_interest_change(&self, last_revision: u64) -> (u64, ObserverInterest) {
        loop {
            let notified = self.interest_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let rev = self.interest_revision();
            if rev != last_revision {
                return (rev, self.interest());
            }
            notified.await;
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.observers.load().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.observers.load().is_empty()
    }

    /// Lock-free dispatch of a bounded line event to observers interested in
    /// [`ObserverInterest::LINE`] inside panic isolation (zero `Vec`/`PluginId` clones).
    pub fn notify_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        if !self.has_interest(ObserverInterest::LINE) {
            return Vec::new();
        }
        let snapshot = self.observers.load();
        let mut actions = Vec::new();
        for (owner, observer) in snapshot.iter() {
            if !observer_interest_safe(owner, observer.as_ref()).wants_line() {
                continue;
            }
            match catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                observer.on_line_output(event)
            })) {
                Ok(mut emitted) => actions.append(&mut emitted),
                Err(payload) => {
                    let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                    tracing::error!(
                        plugin = %owner,
                        panic = %panic_msg,
                        "terminal output observer panicked in on_line_output"
                    );
                }
            }
        }
        actions
    }

    /// Lock-free dispatch of a bounded raw terminal output or input chunk to observers
    /// interested in the matching direction inside panic isolation (zero clones).
    pub fn notify_raw_chunk(&self, event: &TerminalRawChunkEvent) {
        let needed = if event.is_output {
            ObserverInterest::RAW_OUTPUT
        } else {
            ObserverInterest::RAW_INPUT
        };
        if !self.has_interest(needed) {
            return;
        }
        let snapshot = self.observers.load();
        for (owner, observer) in snapshot.iter() {
            if !observer_interest_safe(owner, observer.as_ref()).contains(needed) {
                continue;
            }
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                observer.on_raw_chunk(event);
            })) {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(
                    plugin = %owner,
                    panic = %panic_msg,
                    "terminal output observer panicked in on_raw_chunk"
                );
            }
        }
    }

    /// Lock-free dispatch of a bounded raw terminal input chunk to observers interested in
    /// [`ObserverInterest::RAW_INPUT`] inside panic isolation (zero clones).
    pub fn notify_raw_input(&self, event: &TerminalRawChunkEvent) {
        if !self.has_interest(ObserverInterest::RAW_INPUT) {
            return;
        }
        let snapshot = self.observers.load();
        for (owner, observer) in snapshot.iter() {
            if !observer_interest_safe(owner, observer.as_ref()).wants_raw_input() {
                continue;
            }
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                observer.on_raw_chunk(event);
            })) {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(
                    plugin = %owner,
                    panic = %panic_msg,
                    "terminal output observer panicked in on_raw_chunk"
                );
            }
        }
    }

    /// Lock-free dispatch of a terminal resize event to every active observer inside panic
    /// isolation (zero clones).
    pub fn notify_session_resize(&self, session_id: SessionId, size: TerminalSize) {
        let snapshot = self.observers.load();
        if snapshot.is_empty() {
            return;
        }
        for (owner, observer) in snapshot.iter() {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                observer.on_session_resize(session_id, size);
            })) {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(
                    plugin = %owner,
                    panic = %panic_msg,
                    "terminal output observer panicked in on_session_resize"
                );
            }
        }
    }
}

fn observer_interest_safe(
    owner: &PluginId,
    observer: &dyn TerminalOutputObserver,
) -> ObserverInterest {
    match catch_unwind(AssertUnwindSafe(|| {
        let _panic_scope = pawsh_core::enter_isolated_panic_scope();
        observer.interest()
    })) {
        Ok(mask) => mask,
        Err(payload) => {
            let panic_msg = pawsh_core::extract_panic_payload(&*payload);
            tracing::error!(
                plugin = %owner,
                panic = %panic_msg,
                "terminal output observer panicked in interest()"
            );
            ObserverInterest::EMPTY
        }
    }
}

/// Optional service trait for evaluating pre-execution command guards via [`ServiceRegistry`].
pub trait CommandExecutionInterceptor: Send + Sync {
    /// Evaluates whether `ctx` should be allowed, confirmed, or blocked (default: `Allow`).
    fn evaluate(&self, _ctx: &CommandExecutionContext) -> CommandInterceptDecision {
        CommandInterceptDecision::Allow
    }
}

/// Metadata describing a plugin-owned data scope participating in encrypted cloud/vault sync.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncScopeDescriptor {
    /// Stable unique scope key (e.g. `"pawsh.snippets"`, `"pawsh.triggers"`, `"pawsh.ssh.vault"`).
    pub scope_id: String,
    /// Owning plugin ID.
    pub owner: PluginId,
    /// Human-readable display label (or i18n key) surfaced in Cloud Sync settings.
    pub label: String,
    /// `true` when this scope contains sensitive data requiring end-to-end vault encryption.
    pub sensitive: bool,
    /// Schema version of the serialized payload produced by this contributor.
    pub schema_version: u32,
}

/// Decoupled trait implemented by plugins (e.g. `pawsh.snippets`, `pawsh.triggers`, `pawsh.ssh`)
/// to participate in `pawsh.cloud_sync` encrypted push/pull cycles with zero cross-plugin coupling.
pub trait SyncContributor: Send + Sync + 'static {
    /// Describes the sync scope owned by this contributor.
    fn descriptor(&self) -> SyncScopeDescriptor;

    /// Exports the contributor's current state as opaque UTF-8 JSON/TOML bytes for encrypted sync.
    fn export_sync_payload(&self) -> Result<Vec<u8>, String>;

    /// Imports and live-applies a decrypted payload pulled from remote sync storage.
    fn import_sync_payload(&self, _payload: &[u8]) -> Result<Vec<HostAction>, String> {
        Ok(Vec::new())
    }
}

/// Thread-safe registry of active [`SyncContributor`]s managed by [`crate::PluginHost`] and
/// exposed to `pawsh.cloud_sync` via [`ServiceRegistry`].
#[derive(Default)]
pub struct SyncContributorRegistry {
    contributors: RwLock<HashMap<String, (PluginId, Arc<dyn SyncContributor>)>>,
}

impl fmt::Debug for SyncContributorRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncContributorRegistry")
            .field("count", &self.contributors.read().len())
            .finish()
    }
}

impl SyncContributorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, owner: PluginId, contributor: Arc<dyn SyncContributor>) {
        let scope_id = contributor.descriptor().scope_id;
        if !scope_id.trim().is_empty() {
            self.contributors
                .write()
                .insert(scope_id, (owner, contributor));
        }
    }

    pub fn unregister_owner(&self, owner: &PluginId) {
        self.contributors.write().retain(|_, (o, _)| o != owner);
    }

    pub fn get(&self, scope_id: &str) -> Option<Arc<dyn SyncContributor>> {
        self.contributors
            .read()
            .get(scope_id)
            .map(|(_, c)| Arc::clone(c))
    }

    /// Returns all active contributor descriptors sorted deterministically by `scope_id`.
    pub fn list_descriptors(&self) -> Vec<SyncScopeDescriptor> {
        let mut list: Vec<SyncScopeDescriptor> = self
            .contributors
            .read()
            .values()
            .map(|(_, c)| c.descriptor())
            .collect();
        list.sort_by(|a, b| a.scope_id.cmp(&b.scope_id));
        list
    }

    /// Returns all active contributors sorted deterministically by `scope_id`.
    pub fn all(&self) -> Vec<Arc<dyn SyncContributor>> {
        let guard = self.contributors.read();
        let mut pairs: Vec<(&String, &Arc<dyn SyncContributor>)> =
            guard.iter().map(|(k, (_, c))| (k, c)).collect();
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        pairs.into_iter().map(|(_, c)| Arc::clone(c)).collect()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.contributors.read().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.contributors.read().is_empty()
    }
}

/// Reusable command snippet entry surfaced by `pawsh.snippets` to Command Palette and IntelliSense.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetSummary {
    pub id: String,
    pub title: String,
    pub command: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub auto_execute: bool,
}

/// Execution mode when launching a command snippet through [`SnippetProvider`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetExecutionMode {
    /// Paste expanded command text into the active terminal without pressing Enter.
    Insert,
    /// Paste expanded command text and immediately submit it (`\r`).
    #[default]
    Execute,
    /// Broadcast-execute expanded command text across all `broadcast_targets`.
    BroadcastExecute,
}

/// Decoupled launch context passed to [`SnippetProvider::build_launch_actions`] so Core can
/// trigger rich variable-expanded snippet launches without importing `pawsh-plugin-snippets`.
#[derive(Clone, Debug)]
pub struct SnippetLaunchContext {
    pub snippet_id: String,
    pub mode: SnippetExecutionMode,
    pub active_session: Option<SessionId>,
    pub target: Option<SessionTarget>,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
    pub broadcast_targets: Vec<SessionId>,
}

/// Read-only snippet discovery service registered by `pawsh.snippets` in [`ServiceRegistry`].
pub trait SnippetProvider: Send + Sync {
    /// Searches snippets matching `query` (empty query returns all/top snippets).
    fn search_snippets(&self, query: &str) -> Vec<SnippetSummary>;

    /// Looks up a single snippet by stable `id`.
    fn get_snippet(&self, id: &str) -> Option<SnippetSummary> {
        self.search_snippets("").into_iter().find(|s| s.id == id)
    }

    /// Builds deferred [`HostAction`]s to launch `req` (e.g. routing through the snippets plugin's
    /// template expansion & parameter-prompt modal). Returning `None` falls back to raw
    /// [`Self::get_snippet`] + [`HostAction::SendSessionInput`].
    fn build_launch_actions(&self, _req: SnippetLaunchContext) -> Option<Vec<HostAction>> {
        None
    }
}

/// Plugin-agnostic transcript export format shared between Core and session-recorder plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptExportFormat {
    /// Clean plain-text transcript (`.txt`).
    PlainText,
    /// Raw ANSI escape stream (`.ans`).
    RawAnsi,
    /// Styled HTML5 document with active theme palette (`.html`).
    StyledHtml,
}

impl TranscriptExportFormat {
    /// Short uppercase format label suitable for status toasts and badges.
    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PlainText => "TXT",
            Self::RawAnsi => "ANSI",
            Self::StyledHtml => "HTML",
        }
    }

    /// Canonical lowercase file extension without leading dot.
    #[inline]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::PlainText => "txt",
            Self::RawAnsi => "ans",
            Self::StyledHtml => "html",
        }
    }
}

/// Read-only metadata passed to [`SessionExporter`] when exporting an active session transcript.
#[derive(Clone, Copy, Debug)]
pub struct TranscriptExportContext<'a> {
    pub session_id: SessionId,
    pub format: TranscriptExportFormat,
    pub palette: &'a ThemePalette,
    pub target: &'a SessionTarget,
}

/// Decoupled transcript export service implemented by recorder plugins (e.g. `pawsh.recorder`)
/// and registered in [`ServiceRegistry`] so Core never imports concrete recorder plugin types.
pub trait SessionExporter: Send + Sync {
    /// Exports a live terminal engine referenced via `engine_any` (downcast by the implementing
    /// plugin, e.g. `&pawsh_term::TerminalEngine`) and returns the saved output path.
    fn export_live_engine(
        &self,
        engine_any: &dyn Any,
        ctx: &TranscriptExportContext<'_>,
    ) -> Result<PathBuf, String>;

    /// Fallback export using captured session output buffers when no live engine is available.
    fn export_captured_session(
        &self,
        _ctx: &TranscriptExportContext<'_>,
    ) -> Result<PathBuf, String> {
        Err("captured session export is not supported by this exporter".to_string())
    }
}

/// Scaling mode for custom terminal wallpaper backgrounds exposed via [`VisualEffectsProvider`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperFitKind {
    #[default]
    Cover,
    Contain,
    Fill,
    Tile,
    Center,
}

/// Built-in terminal viewport post-process shader preset exposed via [`VisualEffectsProvider`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShaderEffectPreset {
    #[default]
    None,
    SubtleCrt,
    SoftBloom,
    CursorTrail,
}

/// Plugin-agnostic terminal wallpaper descriptor consumed by Core's terminal canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct WallpaperVisualSpec {
    pub path: PathBuf,
    pub fit: WallpaperFitKind,
    pub opacity: f32,
    pub blur_radius: f32,
    pub tint_rgb: Option<RgbColor>,
    pub tint_opacity: f32,
}

/// Plugin-agnostic terminal shader effect descriptor consumed by Core's terminal canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderVisualSpec {
    pub preset: ShaderEffectPreset,
    pub intensity: f32,
    pub scanline_opacity: f32,
    pub vignette_strength: f32,
    pub bloom_radius_px: f32,
    pub bloom_strength: f32,
    pub cursor_trail_decay_ms: u32,
    pub cursor_trail_opacity: f32,
}

/// Combined read-only snapshot of active wallpaper & shader visual effects resolved by
/// [`VisualEffectsProvider`] without coupling Core to `pawsh-plugin-window-effects`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisualEffectsDescriptor {
    pub active: bool,
    pub wallpaper: Option<WallpaperVisualSpec>,
    pub shader: Option<ShaderVisualSpec>,
}

/// Decoupled service trait registered by visual-effects plugins (e.g. `pawsh.window_effects`)
/// in [`ServiceRegistry`] so Core reads terminal wallpaper & shader specs with zero concrete
/// plugin imports.
pub trait VisualEffectsProvider: Send + Sync {
    /// Returns the current active visual effects snapshot for terminal viewports.
    fn visual_effects_descriptor(&self) -> VisualEffectsDescriptor;
}

/// Decoupled environment-isolation policy service registered by `pawsh.env_isolation`
/// in [`ServiceRegistry`] so secondary plugins (e.g. `pawsh.triggers` `OverrideEnvPreset`)
/// honor master enable toggles, rule switches, visual layer toggles, custom colors, and
/// explicit per-host opt-out (`target.payload["environment"]["enabled"] == false`).
pub trait EnvironmentStylePolicy: Send + Sync {
    /// Resolves a trigger-requested `preset_id` through the active environment isolation policy.
    fn resolve_override_preset(
        &self,
        preset_id: &str,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle>;
}

/// Lightweight read-only summary of a theme entry exposed by [`ThemeCatalogProvider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeCatalogEntry {
    pub id: String,
    pub name: String,
    pub is_light: bool,
    pub high_contrast: bool,
    pub bg: RgbColor,
    pub fg: RgbColor,
    pub accent: RgbColor,
}

/// Decoupled read-only theme catalog service registered by `pawsh.themes` in [`ServiceRegistry`]
/// so Core, per-pane appearance resolution, SSH host editors, and env-isolation settings can
/// enumerate available themes and resolve a theme ID into a [`ThemePalette`] with zero
/// compile-time cross-plugin dependencies.
pub trait ThemeCatalogProvider: Send + Sync {
    /// Lists all available built-in and custom themes in canonical display order.
    fn list_themes(&self) -> Vec<ThemeCatalogEntry>;

    /// Resolves a theme by ID or display name (case-insensitive) into a [`ThemePalette`].
    fn resolve_theme(&self, id_or_name: &str) -> Option<ThemePalette>;
}

/// Result of querying a [`ProfileAppearanceProvider`] for a live remote profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileAppearanceLookup {
    /// This provider does not manage the requested `(transport_id, profile_id)` (fall back to
    /// any appearance snapshot carried inside `SessionTarget`).
    Unknown,
    /// The profile exists and explicitly inherits global appearance (any prior overrides were cleared).
    Inherit,
    /// The profile exists and defines explicit per-profile appearance overrides.
    Overrides(pawsh_core::AppearanceOverrides),
}

pub use crate::ssh_tunnel::{
    EphemeralTunnelCloser, EphemeralTunnelHandle, EphemeralTunnelRequest, SshJumpHostSummary,
    SshJumpTunnelError, SshJumpTunnelProvider,
};

/// Optional decoupled service registered by `pawsh.runbooks` in [`ServiceRegistry`] so Cloud Sync
/// can export and merge runbooks with zero plugin-to-plugin crate coupling.
pub trait RunbooksSyncProvider: Send + Sync {
    /// Exports the current runbooks library as versioned UTF-8 JSON bytes.
    fn export_runbooks_json(&self) -> Result<Vec<u8>, String>;

    /// Imports and merges a versioned UTF-8 JSON runbooks bundle, returning how many runbooks
    /// were added or updated.
    fn merge_runbooks_json(&self, payload: &[u8]) -> Result<usize, String>;
}

/// Optional secondary [`pawsh_core::RowHighlighter`] service registered in
/// [`ServiceRegistry`] by plugins such as `pawsh.triggers` (inline match highlighting) so
/// Core composes it alongside the primary `pawsh.highlighter` with zero cross-plugin coupling
/// and automatic purge on plugin deactivation.
pub struct InlineRowHighlighterService(pub Arc<dyn pawsh_core::RowHighlighter>);

impl InlineRowHighlighterService {
    #[inline]
    pub fn new(highlighter: Arc<dyn pawsh_core::RowHighlighter>) -> Self {
        Self(highlighter)
    }

    #[inline]
    pub fn highlighter(&self) -> Arc<dyn pawsh_core::RowHighlighter> {
        Arc::clone(&self.0)
    }
}

/// Optional decoupled service registered by transport plugins (e.g. `pawsh.ssh`) so Core can
/// query the live persisted [`pawsh_core::AppearanceOverrides`] for an open session's profile ID
/// whenever the user edits or resets that host/profile while sessions are already running.
pub trait ProfileAppearanceProvider: Send + Sync {
    /// Returns the latest appearance lookup state for `(transport_id, profile_id)`.
    fn appearance_for_profile(
        &self,
        transport_id: &str,
        profile_id: &str,
    ) -> ProfileAppearanceLookup;
}

/// Core command ID opening the "Save Current Layout as Launch Config…" dialog.
pub const CORE_CMD_SAVE_LAUNCH_CONFIG: &str = "core.save_launch_config";

/// Core command ID opening the "Manage Launch Configs & Workspaces…" modal.
pub const CORE_CMD_MANAGE_LAUNCH_CONFIGS: &str = "core.manage_launch_configs";

/// Core command ID prefix launching a named user launch config
/// (`"core.launch_config:<name>"`).
pub const CORE_CMD_LAUNCH_CONFIG_PREFIX: &str = "core.launch_config:";

/// Core command ID prefix launching a repository-scoped project-workspace launch config
/// (`"core.launch_repo_config:<root_byte_len>:<repo_root>:<name>"`).
pub const CORE_CMD_LAUNCH_REPO_CONFIG_PREFIX: &str = "core.launch_repo_config:";

/// Core command ID prefix deleting a user-saved launch config (`"core.delete_launch_config:<name>"`).
pub const CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX: &str = "core.delete_launch_config:";

/// Core command ID prefix revoking persisted trust for a project workspace
/// (`"core.revoke_workspace_trust:<repo_root>"`).
pub const CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX: &str = "core.revoke_workspace_trust:";

/// Encodes `(name, repo_root)` into an unambiguous Core command ID string.
///
/// - User-scoped configs (`repo_root == None`) encode as `"core.launch_config:<name>"`.
/// - Repo-scoped configs (`repo_root == Some(root)`) encode with a byte-length prefix
///   `"core.launch_repo_config:<root_byte_len>:<root>:<name>"` so Windows drive letters
///   (`C:\...`), spaces, Unicode, and colons inside paths or config names decode unambiguously
///   and never shadow user or sibling-repo configs.
#[must_use]
pub fn encode_launch_config_command_id(name: &str, repo_root: Option<&Path>) -> String {
    if let Some(root) = repo_root {
        let root_str = root.to_string_lossy();
        format!(
            "{CORE_CMD_LAUNCH_REPO_CONFIG_PREFIX}{}:{root_str}:{name}",
            root_str.len()
        )
    } else {
        format!("{CORE_CMD_LAUNCH_CONFIG_PREFIX}{name}")
    }
}

/// Decodes a Core launch-config command ID produced by [`encode_launch_config_command_id`] into
/// `(name, repo_root)`.
#[must_use]
pub fn decode_launch_config_command_id(cmd_id: &str) -> Option<(String, Option<PathBuf>)> {
    if let Some(rest) = cmd_id.strip_prefix(CORE_CMD_LAUNCH_REPO_CONFIG_PREFIX) {
        let (len_str, after_len) = rest.split_once(':')?;
        let root_len: usize = len_str.parse().ok()?;
        let root_str = after_len.get(..root_len)?;
        let after_root = after_len.get(root_len..)?;
        let name = after_root.strip_prefix(':')?;
        if root_str.is_empty() || name.is_empty() {
            return None;
        }
        return Some((name.to_string(), Some(PathBuf::from(root_str))));
    }
    if let Some(name) = cmd_id.strip_prefix(CORE_CMD_LAUNCH_CONFIG_PREFIX) {
        if name.is_empty() {
            return None;
        }
        return Some((name.to_string(), None));
    }
    None
}

/// Origin of a [`LaunchConfigSummary`] surfaced by [`LaunchConfigService`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchConfigSource {
    /// User-saved global launch config (`<config_root>/launch_configs.toml`).
    User,
    /// Project-scoped launch config discovered from `<repo>/.pawsh/workspace.toml`.
    RepoWorkspace,
}

/// Decoupled read-only descriptor of a saved or active project-workspace launch configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchConfigSummary {
    /// Stable identifier (`"user:<name>"` or `"repo:<name>"`).
    pub id: String,
    /// Human-readable launch config name (passed to `pawsh cli launch <name>`).
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub source: LaunchConfigSource,
    pub tab_count: usize,
    pub pane_count: usize,
    #[serde(default)]
    pub repo_root: Option<PathBuf>,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub has_startup_commands: bool,
}

impl LaunchConfigSummary {
    /// Returns the collision-free Core [`CommandId`] for launching this exact config, preserving
    /// `repo_root` for project-workspace configs so user configs never shadow them.
    #[must_use]
    pub fn launch_command_id(&self) -> CommandId {
        CommandId::new(encode_launch_config_command_id(
            &self.name,
            self.repo_root.as_deref(),
        ))
    }
}

/// Decoupled Core service published in [`ServiceRegistry`] as `Arc<dyn LaunchConfigService>`
/// so plugins (`pawsh.quick_launch`, `pawsh.tabs`, `pawsh.command_palette`) can enumerate and
/// trigger named launch configs & project workspaces with zero Core→Plugin or Plugin→Plugin
/// crate dependencies.
pub trait LaunchConfigService: Send + Sync {
    /// Lists all user-saved and currently active repository-workspace launch configurations.
    fn list_configs(&self) -> Vec<LaunchConfigSummary>;

    /// Looks up a launch configuration summary by case-insensitive trimmed name.
    fn find_by_name(&self, name: &str) -> Option<LaunchConfigSummary> {
        let needle = name.trim();
        self.list_configs()
            .into_iter()
            .find(|c| c.name.eq_ignore_ascii_case(needle))
    }

    /// Monotonic revision bumped whenever saved launch configs or workspace trust state change.
    fn revision(&self) -> u64 {
        0
    }

    /// Returns the Core [`CommandId`] that invokes user config `name` via [`HostAction::InvokeCommand`].
    fn launch_command_id(&self, name: &str) -> CommandId {
        CommandId::new(encode_launch_config_command_id(name, None))
    }

    /// Returns the collision-free Core [`CommandId`] for `summary`, preserving `repo_root` when
    /// `summary` comes from a project `.pawsh/workspace.toml`.
    fn launch_command_id_for(&self, summary: &LaunchConfigSummary) -> CommandId {
        summary.launch_command_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    struct SampleService {
        value: u32,
    }

    #[test]
    fn service_registry_registers_resolves_and_purges_by_owner() {
        let reg = ServiceRegistry::new();
        assert!(reg.is_empty());

        let plugin_a = PluginId::new("pawsh.ssh");
        reg.register(plugin_a.clone(), Arc::new(SampleService { value: 7 }));
        reg.register_core(Arc::new("core-marker".to_string()));

        assert_eq!(reg.len(), 2);
        assert!(reg.contains::<SampleService>());
        assert_eq!(reg.get::<SampleService>().unwrap().value, 7);
        assert_eq!(reg.get::<String>().unwrap().as_str(), "core-marker");

        reg.unregister_owner(&plugin_a);
        assert!(!reg.contains::<SampleService>());
        assert!(reg.get::<SampleService>().is_none());
        // Core service remains intact
        assert_eq!(reg.get::<String>().unwrap().as_str(), "core-marker");
        assert_eq!(reg.len(), 1);
    }

    #[test]
    fn search_overlay_store_sets_gets_removes_and_clears() {
        let store = SearchOverlayStore::new();
        let sid = SessionId::new();
        assert!(store.is_empty());
        assert!(store.get(sid).is_none());

        let snap = Arc::new(SearchMatchSnapshot::empty(
            SearchQuery {
                pattern: "err".to_string(),
                ..SearchQuery::default()
            },
            3,
        ));
        store.set(sid, Arc::clone(&snap));
        assert_eq!(store.len(), 1);
        assert_eq!(store.get(sid).as_deref(), Some(snap.as_ref()));

        assert!(store.remove(sid).is_some());
        assert!(store.is_empty());

        store.set(sid, snap);
        store.clear();
        assert!(store.is_empty());
    }

    struct RecordingObserver {
        lines: Mutex<Vec<String>>,
        raw_bytes: Mutex<usize>,
        resizes: Mutex<Vec<TerminalSize>>,
    }

    impl TerminalOutputObserver for RecordingObserver {
        fn on_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
            self.lines.lock().push(event.text.clone());
            vec![HostAction::NotifyPluginUi]
        }

        fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
            *self.raw_bytes.lock() += event.bytes.len();
        }

        fn on_session_resize(&self, _session_id: SessionId, size: TerminalSize) {
            self.resizes.lock().push(size);
        }
    }

    #[test]
    fn output_observer_registry_dispatches_and_purges_by_owner() {
        let reg = TerminalOutputObserverRegistry::new();
        let obs = Arc::new(RecordingObserver {
            lines: Mutex::new(Vec::new()),
            raw_bytes: Mutex::new(0),
            resizes: Mutex::new(Vec::new()),
        });
        let owner = PluginId::new("pawsh.triggers");
        reg.register(owner.clone(), obs.clone());
        assert_eq!(reg.len(), 1);

        let sid = SessionId::new();
        let line_ev = TerminalLineEvent::new_bounded(sid, None, 1, "ERROR: boom", None, 123);
        let actions = reg.notify_line_output(&line_ev);
        assert_eq!(actions.len(), 1);
        assert_eq!(*obs.lines.lock(), vec!["ERROR: boom".to_string()]);

        reg.notify_raw_chunk(&TerminalRawChunkEvent {
            session_id: sid,
            is_output: true,
            bytes: b"hello".to_vec(),
            timestamp_ms: 124,
        });
        assert_eq!(*obs.raw_bytes.lock(), 5);

        let sz = TerminalSize::new(120, 40);
        reg.notify_session_resize(sid, sz);
        assert_eq!(*obs.resizes.lock(), vec![sz]);

        reg.unregister_owner(&owner);
        assert!(reg.is_empty());
        assert_eq!(reg.interest(), ObserverInterest::EMPTY);
    }

    #[test]
    fn output_observer_registry_tracks_dynamic_interest_filters_and_notifies() {
        struct DynamicObserver {
            mask: AtomicU8,
            lines: Mutex<usize>,
            raw_out: Mutex<usize>,
            raw_in: Mutex<usize>,
        }

        impl TerminalOutputObserver for DynamicObserver {
            fn interest(&self) -> ObserverInterest {
                ObserverInterest::from_bits_truncate(self.mask.load(Ordering::Acquire))
            }

            fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
                *self.lines.lock() += 1;
                Vec::new()
            }

            fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
                if event.is_output {
                    *self.raw_out.lock() += event.bytes.len();
                } else {
                    *self.raw_in.lock() += event.bytes.len();
                }
            }
        }

        let reg = Arc::new(TerminalOutputObserverRegistry::new());
        let obs = Arc::new(DynamicObserver {
            mask: AtomicU8::new(ObserverInterest::EMPTY.bits()),
            lines: Mutex::new(0),
            raw_out: Mutex::new(0),
            raw_in: Mutex::new(0),
        });
        reg.register(
            PluginId::new("pawsh.recorder"),
            Arc::clone(&obs) as Arc<dyn TerminalOutputObserver>,
        );

        assert_eq!(reg.len(), 1);
        assert_eq!(reg.interest(), ObserverInterest::EMPTY);
        assert_eq!(reg.interest_revision(), 0);

        let sid = SessionId::new();
        let line_ev = TerminalLineEvent::new_bounded(sid, None, 1, "idle", None, 1);
        let raw_out_ev = TerminalRawChunkEvent {
            session_id: sid,
            is_output: true,
            bytes: b"abc".to_vec(),
            timestamp_ms: 2,
        };
        let raw_in_ev = TerminalRawChunkEvent {
            session_id: sid,
            is_output: false,
            bytes: b"xy".to_vec(),
            timestamp_ms: 3,
        };

        // Idle observer receives zero dispatches.
        reg.notify_line_output(&line_ev);
        reg.notify_raw_chunk(&raw_out_ev);
        reg.notify_raw_input(&raw_in_ev);
        assert_eq!(*obs.lines.lock(), 0);
        assert_eq!(*obs.raw_out.lock(), 0);
        assert_eq!(*obs.raw_in.lock(), 0);

        // Toggle on RAW_OUTPUT + RAW_INPUT dynamically -> wakes async waiter and routes only raw.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let prev_rev = reg.interest_revision();
        let reg_wait = Arc::clone(&reg);
        let (new_rev, new_interest) = rt.block_on(async {
            let waiter = tokio::spawn(async move { reg_wait.wait_interest_change(prev_rev).await });
            tokio::task::yield_now().await;
            obs.mask.store(
                (ObserverInterest::RAW_OUTPUT | ObserverInterest::RAW_INPUT).bits(),
                Ordering::Release,
            );
            reg.refresh_interest();
            waiter.await.unwrap()
        });
        assert!(new_rev > prev_rev);
        assert_eq!(
            new_interest,
            ObserverInterest::RAW_OUTPUT | ObserverInterest::RAW_INPUT
        );

        reg.notify_line_output(&line_ev);
        reg.notify_raw_chunk(&raw_out_ev);
        reg.notify_raw_input(&raw_in_ev);
        assert_eq!(*obs.lines.lock(), 0);
        assert_eq!(*obs.raw_out.lock(), 3);
        assert_eq!(*obs.raw_in.lock(), 2);
    }

    struct DummySyncContributor {
        scope: &'static str,
        owner: &'static str,
    }

    impl SyncContributor for DummySyncContributor {
        fn descriptor(&self) -> SyncScopeDescriptor {
            SyncScopeDescriptor {
                scope_id: self.scope.to_string(),
                owner: PluginId::new(self.owner),
                label: self.scope.to_string(),
                sensitive: true,
                schema_version: 1,
            }
        }

        fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
            Ok(b"{}".to_vec())
        }
    }

    #[test]
    fn sync_contributor_registry_lists_sorts_and_purges_by_owner() {
        let reg = SyncContributorRegistry::new();
        let p_snip = PluginId::new("pawsh.snippets");
        let p_trig = PluginId::new("pawsh.triggers");

        reg.register(
            p_trig,
            Arc::new(DummySyncContributor {
                scope: "pawsh.triggers",
                owner: "pawsh.triggers",
            }),
        );
        reg.register(
            p_snip.clone(),
            Arc::new(DummySyncContributor {
                scope: "pawsh.snippets",
                owner: "pawsh.snippets",
            }),
        );

        let descs = reg.list_descriptors();
        assert_eq!(descs.len(), 2);
        assert_eq!(descs[0].scope_id, "pawsh.snippets");
        assert_eq!(descs[1].scope_id, "pawsh.triggers");
        assert!(reg.get("pawsh.snippets").is_some());

        reg.unregister_owner(&p_snip);
        assert!(reg.get("pawsh.snippets").is_none());
        assert_eq!(reg.len(), 1);
    }

    struct DummyExporter;

    impl SessionExporter for DummyExporter {
        fn export_live_engine(
            &self,
            engine_any: &dyn Any,
            ctx: &TranscriptExportContext<'_>,
        ) -> Result<PathBuf, String> {
            let tag = engine_any
                .downcast_ref::<&'static str>()
                .copied()
                .unwrap_or("unknown");
            Ok(PathBuf::from(format!(
                "{tag}-{}.{}",
                ctx.session_id.as_u64(),
                ctx.format.extension()
            )))
        }
    }

    struct DummyVisualEffects;

    impl VisualEffectsProvider for DummyVisualEffects {
        fn visual_effects_descriptor(&self) -> VisualEffectsDescriptor {
            VisualEffectsDescriptor {
                active: true,
                wallpaper: Some(WallpaperVisualSpec {
                    path: PathBuf::from("bg.png"),
                    fit: WallpaperFitKind::Cover,
                    opacity: 0.35,
                    blur_radius: 8.0,
                    tint_rgb: Some(RgbColor::new(12, 16, 24)),
                    tint_opacity: 0.25,
                }),
                shader: Some(ShaderVisualSpec {
                    preset: ShaderEffectPreset::SubtleCrt,
                    intensity: 0.5,
                    scanline_opacity: 0.11,
                    vignette_strength: 0.17,
                    bloom_radius_px: 0.0,
                    bloom_strength: 0.0,
                    cursor_trail_decay_ms: 0,
                    cursor_trail_opacity: 0.0,
                }),
            }
        }
    }

    struct DummySnippets;

    impl SnippetProvider for DummySnippets {
        fn search_snippets(&self, _query: &str) -> Vec<SnippetSummary> {
            Vec::new()
        }

        fn build_launch_actions(&self, req: SnippetLaunchContext) -> Option<Vec<HostAction>> {
            Some(vec![HostAction::plugin_message(
                "pawsh.snippets",
                req.snippet_id,
            )])
        }
    }

    #[test]
    fn decoupled_exporter_visual_effects_and_snippet_launch_traits_register_cleanly() {
        let reg = ServiceRegistry::new();
        let exporter: Arc<dyn SessionExporter> = Arc::new(DummyExporter);
        let fx: Arc<dyn VisualEffectsProvider> = Arc::new(DummyVisualEffects);
        let snippets: Arc<dyn SnippetProvider> = Arc::new(DummySnippets);

        reg.register(PluginId::new("pawsh.recorder"), Arc::new(exporter));
        reg.register(PluginId::new("pawsh.window_effects"), Arc::new(fx));
        reg.register(PluginId::new("pawsh.snippets"), Arc::new(snippets));

        let palette = ThemePalette::core_default();
        let target = SessionTarget::local_default();
        let ctx = TranscriptExportContext {
            session_id: SessionId::new(),
            format: TranscriptExportFormat::StyledHtml,
            palette: &palette,
            target: &target,
        };
        assert_eq!(ctx.format.label(), "HTML");
        let exp = reg.get::<Arc<dyn SessionExporter>>().expect("exporter");
        let engine_stub: &'static str = "term";
        let out = exp
            .export_live_engine(&engine_stub, &ctx)
            .expect("export path");
        assert!(out.to_string_lossy().ends_with(".html"));

        let fx_svc = reg
            .get::<Arc<dyn VisualEffectsProvider>>()
            .expect("visual effects");
        let desc = fx_svc.visual_effects_descriptor();
        assert!(desc.active);
        assert!(desc.wallpaper.is_some());
        assert_eq!(
            desc.shader.as_ref().map(|s| s.preset),
            Some(ShaderEffectPreset::SubtleCrt)
        );

        let snips = reg.get::<Arc<dyn SnippetProvider>>().expect("snippets");
        let actions = snips
            .build_launch_actions(SnippetLaunchContext {
                snippet_id: "deploy-prod".to_string(),
                mode: SnippetExecutionMode::Execute,
                active_session: Some(ctx.session_id),
                target: Some(target),
                session_title: Some("prod".to_string()),
                cwd: Some("/srv".to_string()),
                broadcast_targets: Vec::new(),
            })
            .expect("launch actions");
        assert_eq!(actions.len(), 1);
    }

    #[test]
    fn launch_config_command_id_roundtrips_user_and_repo_paths_with_colons_and_unicode() {
        let user_id = encode_launch_config_command_id("dev", None);
        assert_eq!(user_id, "core.launch_config:dev");
        assert_eq!(
            decode_launch_config_command_id(&user_id),
            Some(("dev".to_string(), None))
        );

        let unix_repo = PathBuf::from("/srv/work/my project");
        let unix_id = encode_launch_config_command_id("dev", Some(&unix_repo));
        assert_eq!(
            decode_launch_config_command_id(&unix_id),
            Some(("dev".to_string(), Some(unix_repo)))
        );

        let win_repo = PathBuf::from(r"C:\Users\alice\repo:1");
        let win_id = encode_launch_config_command_id("ops:prod", Some(&win_repo));
        assert_eq!(
            decode_launch_config_command_id(&win_id),
            Some(("ops:prod".to_string(), Some(win_repo)))
        );

        let unicode_repo = PathBuf::from("/Users/测试/项目");
        let unicode_id = encode_launch_config_command_id("开发:后端", Some(&unicode_repo));
        assert_eq!(
            decode_launch_config_command_id(&unicode_id),
            Some(("开发:后端".to_string(), Some(unicode_repo)))
        );

        // Malformed / truncated / mid-UTF-8-boundary encodings safely return None.
        assert_eq!(decode_launch_config_command_id("core.launch_config:"), None);
        assert_eq!(
            decode_launch_config_command_id("core.launch_repo_config:999:/a:dev"),
            None
        );
        assert_eq!(
            decode_launch_config_command_id("core.launch_repo_config:1:测:dev"),
            None
        );
        assert_eq!(
            decode_launch_config_command_id("core.launch_repo_config:0::dev"),
            None
        );
        assert_eq!(decode_launch_config_command_id("core.other:dev"), None);
    }
}
