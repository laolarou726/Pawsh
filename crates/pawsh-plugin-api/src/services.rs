//! Decoupled cross-plugin runtime service registry and core/domain service traits.
//!
//! Enables plugins (e.g. `pawsh.ssh`, `pawsh.telemetry`, `pawsh.broadcast`, `pawsh.sftp`,
//! `pawsh.scp`, `pawsh.ssh_tunnels`) to publish and consume typed `Arc<T>` services at runtime
//! with **zero** cross-plugin compile-time dependencies. Services registered by a plugin are
//! automatically purged when that plugin deactivates.

use parking_lot::RwLock;
use pawsh_core::{PaneId, PluginId, SessionId, TabId, TransportError, WindowId};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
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
}
