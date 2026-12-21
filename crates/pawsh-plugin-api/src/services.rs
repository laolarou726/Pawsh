//! Decoupled cross-plugin runtime service registry and core/domain service traits.
//!
//! Enables plugins (e.g. `pawsh.ssh`, `pawsh.telemetry`, `pawsh.broadcast`, `pawsh.sftp`,
//! `pawsh.scp`, `pawsh.ssh_tunnels`) to publish and consume typed `Arc<T>` services at runtime
//! with **zero** cross-plugin compile-time dependencies. Services registered by a plugin are
//! automatically purged when that plugin deactivates.

use crate::events::{
    CommandExecutionContext, CommandInterceptDecision, HostAction, TerminalLineEvent,
    TerminalRawChunkEvent,
};
use parking_lot::RwLock;
use pawsh_config::{KeybindingConflict, KeybindingsConfig};
use pawsh_core::{
    MinimapSnapshot, PaneId, PluginId, SearchMatchSnapshot, SearchQuery, SessionId,
    SessionScrollMetrics, SessionTarget, SessionTransport, TabId, TerminalSize, TransportError,
    WindowId,
};
use serde::{Deserialize, Serialize};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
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

/// Non-blocking observer trait implemented by plugins such as `pawsh.triggers` and
/// `pawsh.recorder` to consume bounded terminal line and raw I/O events without stalling VTE.
pub trait TerminalOutputObserver: Send + Sync + 'static {
    /// Invoked when a bounded terminal line completes (default no-op).
    fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
        Vec::new()
    }

    /// Invoked when a bounded raw terminal output/input chunk arrives (default no-op).
    fn on_raw_chunk(&self, _event: &TerminalRawChunkEvent) {}

    /// Invoked when a live session changes grid size (for `.cast` resize records; default no-op).
    fn on_session_resize(&self, _session_id: SessionId, _size: TerminalSize) {}
}

/// Thread-safe registry of active [`TerminalOutputObserver`] instances managed by [`crate::PluginHost`].
///
/// Automatically purges observers when their owning plugin deactivates and isolates observer
/// panics so terminal output never crashes the workbench.
#[derive(Default)]
pub struct TerminalOutputObserverRegistry {
    observers: RwLock<Vec<(PluginId, Arc<dyn TerminalOutputObserver>)>>,
}

impl fmt::Debug for TerminalOutputObserverRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalOutputObserverRegistry")
            .field("count", &self.observers.read().len())
            .finish()
    }
}

impl TerminalOutputObserverRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, owner: PluginId, observer: Arc<dyn TerminalOutputObserver>) {
        self.observers.write().push((owner, observer));
    }

    pub fn unregister_owner(&self, owner: &PluginId) {
        self.observers.write().retain(|(o, _)| o != owner);
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.observers.read().len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.observers.read().is_empty()
    }

    /// Dispatches a bounded line event to every active observer inside panic isolation.
    pub fn notify_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
        let snapshot: Vec<(PluginId, Arc<dyn TerminalOutputObserver>)> =
            self.observers.read().clone();
        let mut actions = Vec::new();
        for (owner, observer) in snapshot {
            match catch_unwind(AssertUnwindSafe(|| observer.on_line_output(event))) {
                Ok(mut emitted) => actions.append(&mut emitted),
                Err(_) => {
                    tracing::error!(
                        plugin = %owner,
                        "terminal output observer panicked in on_line_output"
                    );
                }
            }
        }
        actions
    }

    /// Dispatches a bounded raw I/O chunk to every active observer inside panic isolation.
    pub fn notify_raw_chunk(&self, event: &TerminalRawChunkEvent) {
        let snapshot: Vec<(PluginId, Arc<dyn TerminalOutputObserver>)> =
            self.observers.read().clone();
        for (owner, observer) in snapshot {
            if catch_unwind(AssertUnwindSafe(|| observer.on_raw_chunk(event))).is_err() {
                tracing::error!(
                    plugin = %owner,
                    "terminal output observer panicked in on_raw_chunk"
                );
            }
        }
    }

    /// Dispatches a terminal resize event to every active observer inside panic isolation.
    pub fn notify_session_resize(&self, session_id: SessionId, size: TerminalSize) {
        let snapshot: Vec<(PluginId, Arc<dyn TerminalOutputObserver>)> =
            self.observers.read().clone();
        for (owner, observer) in snapshot {
            if catch_unwind(AssertUnwindSafe(|| {
                observer.on_session_resize(session_id, size);
            }))
            .is_err()
            {
                tracing::error!(
                    plugin = %owner,
                    "terminal output observer panicked in on_session_resize"
                );
            }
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

/// Read-only snippet discovery service registered by `pawsh.snippets` in [`ServiceRegistry`].
pub trait SnippetProvider: Send + Sync {
    /// Searches snippets matching `query` (empty query returns all/top snippets).
    fn search_snippets(&self, query: &str) -> Vec<SnippetSummary>;

    /// Looks up a single snippet by stable `id`.
    fn get_snippet(&self, id: &str) -> Option<SnippetSummary> {
        self.search_snippets("").into_iter().find(|s| s.id == id)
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
        lines: parking_lot::Mutex<Vec<String>>,
        raw_bytes: parking_lot::Mutex<usize>,
        resizes: parking_lot::Mutex<Vec<TerminalSize>>,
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
            lines: parking_lot::Mutex::new(Vec::new()),
            raw_bytes: parking_lot::Mutex::new(0),
            resizes: parking_lot::Mutex::new(Vec::new()),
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
}
