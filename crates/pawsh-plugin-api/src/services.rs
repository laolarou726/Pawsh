//! Decoupled cross-plugin runtime service registry and core/domain service traits.
//!
//! Enables plugins (e.g. `pawsh.ssh`, `pawsh.telemetry`, `pawsh.broadcast`, `pawsh.sftp`,
//! `pawsh.scp`, `pawsh.ssh_tunnels`) to publish and consume typed `Arc<T>` services at runtime
//! with **zero** cross-plugin compile-time dependencies. Services registered by a plugin are
//! automatically purged when that plugin deactivates.

use parking_lot::RwLock;
use pawsh_core::{
    MinimapSnapshot, PaneId, PluginId, SearchMatchSnapshot, SearchQuery, SessionId,
    SessionScrollMetrics, TabId, TransportError, WindowId,
};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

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

/// Core multi-window workspace hub service enabling cross-window session discovery and
/// lock-free FIFO input broadcasting (`pawsh.broadcast`).
pub trait WorkspaceHub: Send + Sync {
    /// Lists every open terminal pane across all live Pawsh application windows.
    fn list_targets(&self) -> Vec<BroadcastTargetInfo>;

    /// Writes `bytes` concurrently to every listed live session and returns how many accepted input.
    fn send_bytes(&self, session_ids: &[SessionId], bytes: &[u8]) -> usize;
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

/// Decoupled cross-plugin service published by `pawsh.tabs` for tab organization & tree views.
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
}
