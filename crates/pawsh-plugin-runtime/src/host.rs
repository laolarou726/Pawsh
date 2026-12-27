//! Fault-isolated [`ExternalPluginHost`] managing external `wasmi` WASM and sandboxed Lua
//! plugins with live capability toggles, Ed25519 signature verification, declarative UI panels,
//! live debounced hot-reload, and clean bridges into `pawsh-plugin-api`.

use crate::api::{
    ExternalHighlightRule, ExternalLogEntry, ExternalPluginContributions, ExternalQuickConnectItem,
    ExternalSettingDef, ExternalStatusSegment, ExternalToast, PluginHostBridge, RuntimeError,
};
use crate::capabilities_io::TerminalBridge;
use crate::declarative_ui::DeclarativePanel;
use crate::host_bridge::{
    ExternalPluginBridgePlugin, ExternalQuickConnectProvider, ExternalRowHighlighter,
    SingleExternalPluginAdapter, build_command_specs, external_event_name_to_hook_bits,
    host_event_to_hook_bit, serialize_host_event,
};
use crate::loader::{
    ExternalPluginWatchState, ExternalPluginWatcherHandle, ExternalReloadEvent,
    ExternalWatchOptions, PLUGIN_MANIFEST_FILENAME, discover_external_plugin_dirs,
    external_plugins_dir,
};
use crate::lua_vm::LuaVm;
use crate::manifest::{
    ExternalPluginManifest, ExternalRuntimeKind, MAX_ENTRYPOINT_FILE_BYTES,
    ValidatedExternalManifest,
};
use crate::permissions::{
    ExternalCapabilities, PluginPermissionGrant, PluginPermissionStore, SignatureStatus,
    TrustedKeyring, compute_plugin_signing_digest_for_manifest, load_detached_signature,
    verify_plugin_signature,
};
use crate::wasm_vm::{WasmInstance, WasmModule};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{I18nRegistry, I18nScopeId, PluginId, RowHighlighter, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin,
    PluginCapabilities, PluginCategory, PluginState, QuickConnectProvider,
};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

/// Read-only runtime descriptor for a discovered external plugin (surfaced in Preferences -> Plugins).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalPluginDescriptor {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub api_version: u32,
    pub min_pawsh_version: Option<String>,
    pub description: String,
    pub author: String,
    pub category: PluginCategory,
    pub runtime: ExternalRuntimeKind,
    pub capabilities: PluginCapabilities,
    pub requested_capabilities: ExternalCapabilities,
    pub granted_capabilities: ExternalCapabilities,
    pub allowed_domains: Vec<String>,
    pub allowed_paths: Vec<PathBuf>,
    pub signature_status: SignatureStatus,
    pub dir: PathBuf,
    pub state: PluginState,
    pub fault_reason: Option<String>,
    pub command_count: usize,
    pub status_segment_count: usize,
    pub highlight_rule_count: usize,
    pub quick_connect_count: usize,
    pub setting_count: usize,
    pub declarative_panel_count: usize,
}

/// Outcome of loading, reloading, or unloading an external plugin directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalLoadOutcome {
    Loaded(PluginId),
    Reloaded(PluginId),
    Unloaded(PluginId),
    Faulted {
        dir: PathBuf,
        plugin_id: Option<PluginId>,
        reason: String,
    },
}

enum RuntimeEngine {
    Wasm(Box<WasmInstance>),
    Lua(LuaVm),
}

struct ExternalPluginSlot {
    dir: PathBuf,
    manifest: ValidatedExternalManifest,
    signature_status: SignatureStatus,
    state: PluginState,
    fault_reason: Option<String>,
    bridge: PluginHostBridge,
    engine: Option<RuntimeEngine>,
}

struct HostInner {
    slots: HashMap<PluginId, ExternalPluginSlot>,
    dir_to_id: HashMap<PathBuf, PluginId>,
    /// Monotonic set of every external plugin ID ever registered into a `CommandRegistry`,
    /// ensuring uninstalled/faulted/revoked plugins are always unregistered in every window.
    ever_synced_command_owners: HashSet<PluginId>,
    revision: u64,
}

/// RAII guard owning an isolated [`I18nScopeId`] for an [`ExternalPluginHost`] instance.
struct ExternalI18nScope {
    registry: Arc<I18nRegistry>,
    scope: I18nScopeId,
}

impl ExternalI18nScope {
    fn new(registry: Arc<I18nRegistry>) -> Self {
        let scope = registry.alloc_scope();
        Self { registry, scope }
    }
}

impl Drop for ExternalI18nScope {
    fn drop(&mut self) {
        self.registry.unregister_scope(self.scope);
    }
}

/// Thread-safe, fault-isolated host for dynamic third-party `.wasm` (`wasmi`) and `.lua` external
/// plugins with explicit capability/permission enforcement, Ed25519 verification, and hot-reload.
#[derive(Clone)]
pub struct ExternalPluginHost {
    root_dir: PathBuf,
    config_dir: PathBuf,
    inner: Arc<RwLock<HostInner>>,
    highlighter: Arc<ExternalRowHighlighter>,
    watch_state: Arc<Mutex<ExternalPluginWatchState>>,
    revision_atomic: Arc<AtomicU64>,
    active_slot_count: Arc<AtomicUsize>,
    active_hooks: Arc<AtomicU64>,
    i18n_scope: Arc<RwLock<Arc<ExternalI18nScope>>>,
    terminal_bridge: Arc<RwLock<Option<Arc<dyn TerminalBridge>>>>,
    trusted_keyring: Arc<RwLock<TrustedKeyring>>,
    permission_store: Arc<RwLock<PluginPermissionStore>>,
    allow_loopback_http: Arc<AtomicBool>,
}

impl ExternalPluginHost {
    /// Creates an external plugin host scanning `external_dir` (e.g. `<config_dir>/plugins/external`).
    pub fn new(external_dir: PathBuf) -> Self {
        Self::with_watch_options(external_dir, ExternalWatchOptions::default())
    }

    /// Creates an external plugin host rooted at `<config_dir>/plugins/external`.
    pub fn for_config_dir(config_dir: &Path) -> Self {
        let ext_dir = external_plugins_dir(config_dir);
        let perm_path = PluginPermissionStore::path_for_config_dir(config_dir);
        let perm_store = PluginPermissionStore::load_from_path(&perm_path);
        let watch_state =
            ExternalPluginWatchState::new(ext_dir.clone(), ExternalWatchOptions::default());
        let i18n_scope = Arc::new(ExternalI18nScope::new(pawsh_core::global_i18n_arc()));
        Self {
            root_dir: ext_dir,
            config_dir: config_dir.to_path_buf(),
            inner: Arc::new(RwLock::new(HostInner {
                slots: HashMap::new(),
                dir_to_id: HashMap::new(),
                ever_synced_command_owners: HashSet::new(),
                revision: 0,
            })),
            highlighter: Arc::new(ExternalRowHighlighter::new()),
            watch_state: Arc::new(Mutex::new(watch_state)),
            revision_atomic: Arc::new(AtomicU64::new(0)),
            active_slot_count: Arc::new(AtomicUsize::new(0)),
            active_hooks: Arc::new(AtomicU64::new(0)),
            i18n_scope: Arc::new(RwLock::new(i18n_scope)),
            terminal_bridge: Arc::new(RwLock::new(None)),
            trusted_keyring: Arc::new(RwLock::new(TrustedKeyring::new())),
            permission_store: Arc::new(RwLock::new(perm_store)),
            allow_loopback_http: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Creates an external plugin host wired to an explicit [`I18nRegistry`].
    pub fn with_i18n(external_dir: PathBuf, i18n: Arc<I18nRegistry>) -> Self {
        let host = Self::with_watch_options(external_dir, ExternalWatchOptions::default());
        host.attach_i18n(i18n);
        host
    }

    /// Creates an external plugin host with custom hot-reload debounce/poll tuning.
    pub fn with_watch_options(external_dir: PathBuf, options: ExternalWatchOptions) -> Self {
        let config_dir = external_dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(external_dir.as_path())
            .to_path_buf();
        let perm_path = PluginPermissionStore::path_for_config_dir(&config_dir);
        let perm_store = PluginPermissionStore::load_from_path(&perm_path);
        let watch_state = ExternalPluginWatchState::new(external_dir.clone(), options);
        let i18n_scope = Arc::new(ExternalI18nScope::new(pawsh_core::global_i18n_arc()));
        Self {
            root_dir: external_dir,
            config_dir,
            inner: Arc::new(RwLock::new(HostInner {
                slots: HashMap::new(),
                dir_to_id: HashMap::new(),
                ever_synced_command_owners: HashSet::new(),
                revision: 0,
            })),
            highlighter: Arc::new(ExternalRowHighlighter::new()),
            watch_state: Arc::new(Mutex::new(watch_state)),
            revision_atomic: Arc::new(AtomicU64::new(0)),
            active_slot_count: Arc::new(AtomicUsize::new(0)),
            active_hooks: Arc::new(AtomicU64::new(0)),
            i18n_scope: Arc::new(RwLock::new(i18n_scope)),
            terminal_bridge: Arc::new(RwLock::new(None)),
            trusted_keyring: Arc::new(RwLock::new(TrustedKeyring::new())),
            permission_store: Arc::new(RwLock::new(perm_store)),
            allow_loopback_http: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Attaches a live workbench [`TerminalBridge`] backing `TERMINAL_READ` / `TERMINAL_WRITE`.
    pub fn attach_terminal_bridge(&self, bridge: &Arc<dyn TerminalBridge>) {
        *self.terminal_bridge.write() = Some(Arc::clone(bridge));
        let mut guard = self.inner.write();
        for slot in guard.slots.values_mut() {
            slot.bridge.set_terminal_bridge(Some(Arc::clone(bridge)));
        }
    }

    /// Configures the trusted Ed25519 public keyring used to verify plugin signatures.
    pub fn set_trusted_keyring(&self, keyring: TrustedKeyring) {
        *self.trusted_keyring.write() = keyring;
    }

    /// Returns a cloned snapshot of the trusted Ed25519 keyring.
    pub fn trusted_keyring(&self) -> TrustedKeyring {
        self.trusted_keyring.read().clone()
    }

    /// Enables or disables loopback HTTP (`http://127.0.0.1` / `localhost`) for `NETWORK_IO` tests.
    pub fn set_allow_loopback_http(&self, allow: bool) {
        self.allow_loopback_http.store(allow, Ordering::Release);
        let mut guard = self.inner.write();
        for slot in guard.slots.values_mut() {
            slot.bridge.set_allow_loopback_http(allow);
        }
    }

    /// Attaches this external plugin host to `i18n` under a dedicated [`I18nScopeId`].
    pub fn attach_i18n(&self, i18n: Arc<I18nRegistry>) {
        let mut guard = self.i18n_scope.write();
        if Arc::ptr_eq(&guard.registry, &i18n) {
            return;
        }
        *guard = Arc::new(ExternalI18nScope::new(i18n));
    }

    pub fn i18n(&self) -> Arc<I18nRegistry> {
        Arc::clone(&self.i18n_scope.read().registry)
    }

    #[inline]
    pub fn active_plugin_count(&self) -> usize {
        self.active_slot_count.load(Ordering::Acquire)
    }

    #[inline]
    pub fn active_hook_flags(&self) -> HookFlags {
        HookFlags::from_bits_truncate(self.active_hooks.load(Ordering::Acquire))
    }

    fn current_i18n_scope(&self) -> Arc<ExternalI18nScope> {
        Arc::clone(&self.i18n_scope.read())
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn revision(&self) -> u64 {
        self.revision_atomic.load(Ordering::Acquire)
    }

    /// Updates a single capability grant live for an installed external plugin, persists it to
    /// `external-permissions.json`, and updates the live plugin bridge immediately.
    pub fn set_plugin_capability(
        &self,
        id: &PluginId,
        capability: ExternalCapabilities,
        enabled: bool,
    ) -> Result<(), RuntimeError> {
        let (dir_opt, prev_caps, updated_grant) = {
            let guard = self.inner.read();
            let Some(slot) = guard.slots.get(id) else {
                return Err(RuntimeError::PluginNotFound(id.clone()));
            };
            let prev = slot.bridge.external_capabilities();
            let mut next = prev;
            if enabled {
                next |= capability & slot.manifest.external_capabilities;
            } else {
                next.remove(capability);
            }
            let grant = PluginPermissionGrant {
                plugin_id: id.as_str().to_string(),
                approved: true,
                granted_capabilities: next,
                approved_domains: slot.bridge.approved_domains().to_vec(),
                approved_paths: slot.bridge.approved_paths().to_vec(),
                signature_status: slot.signature_status.clone(),
            };
            (Some(slot.dir.clone()), prev, grant)
        };

        // Persist atomically first so disk and live runtime state never diverge on I/O failure.
        {
            let mut store = self.permission_store.write();
            let mut candidate = store.clone();
            candidate.upsert(updated_grant.clone());
            let perm_path = PluginPermissionStore::path_for_config_dir(&self.config_dir);
            candidate.save_to_path(&perm_path)?;
            *store = candidate;
        }

        let new_caps = updated_grant.granted_capabilities;
        {
            let mut guard = self.inner.write();
            if let Some(slot) = guard.slots.get_mut(id) {
                slot.bridge.set_external_capabilities(new_caps);
                if new_caps != prev_caps {
                    guard.revision = guard.revision.wrapping_add(1);
                }
            }
        }

        // If the plugin was previously faulted due to a missing capability that was just granted,
        // reload it cleanly; otherwise keep live updated bridge permissions immediately active!
        if enabled
            && self.state_of(id) == Some(PluginState::Faulted)
            && let Some(dir) = dir_opt
        {
            self.reload_plugin_dir(&dir)?;
        } else {
            self.rebuild_derived_caches();
        }
        Ok(())
    }

    /// Saves a user-approved permission grant and immediately loads/reloads `dir`.
    pub fn approve_and_load_plugin(
        &self,
        dir: &Path,
        grant: PluginPermissionGrant,
    ) -> Result<PluginId, RuntimeError> {
        {
            let mut store = self.permission_store.write();
            let mut candidate = store.clone();
            candidate.upsert(grant);
            let perm_path = PluginPermissionStore::path_for_config_dir(&self.config_dir);
            candidate.save_to_path(&perm_path)?;
            *store = candidate;
        }
        self.load_plugin_dir(dir)
    }

    /// Discovers and loads every external plugin directory currently present under [`Self::root_dir`].
    pub fn load_all(&self) -> Vec<ExternalLoadOutcome> {
        let perm_path = PluginPermissionStore::path_for_config_dir(&self.config_dir);
        *self.permission_store.write() = PluginPermissionStore::load_from_path(&perm_path);

        let dirs = discover_external_plugin_dirs(&self.root_dir);
        let mut outcomes = Vec::with_capacity(dirs.len());
        for dir in dirs {
            match self.load_plugin_dir(&dir) {
                Ok(id) => outcomes.push(ExternalLoadOutcome::Loaded(id)),
                Err(err) => {
                    let existing_id = self.inner.read().dir_to_id.get(&dir).cloned();
                    outcomes.push(ExternalLoadOutcome::Faulted {
                        dir,
                        plugin_id: existing_id,
                        reason: err.to_string(),
                    });
                }
            }
        }
        let opts = ExternalWatchOptions::default();
        *self.watch_state.lock() = ExternalPluginWatchState::new(self.root_dir.clone(), opts);
        outcomes
    }

    /// Loads or reloads a single external plugin directory containing `plugin.toml` + `.wasm`/`.lua`.
    pub fn load_plugin_dir(&self, dir: &Path) -> Result<PluginId, RuntimeError> {
        let manifest_path = dir.join(PLUGIN_MANIFEST_FILENAME);
        let raw_manifest = ExternalPluginManifest::load_from_path(&manifest_path)?;
        let valid = raw_manifest.validate()?;
        let plugin_id = valid.id.clone();

        let entry_path = dir.join(&valid.entry_relative);
        let meta = std::fs::metadata(&entry_path).map_err(|source| RuntimeError::Io {
            path: entry_path.clone(),
            source,
        })?;
        if meta.len() > MAX_ENTRYPOINT_FILE_BYTES {
            let err = RuntimeError::ManifestValidation(format!(
                "entrypoint '{}' exceeds maximum allowed size ({MAX_ENTRYPOINT_FILE_BYTES} bytes)",
                entry_path.display()
            ));
            self.record_fault(dir, &valid, SignatureStatus::Unsigned, err.to_string());
            return Err(err);
        }

        let entry_bytes = std::fs::read(&entry_path).map_err(|source| RuntimeError::Io {
            path: entry_path.clone(),
            source,
        })?;

        // Verify optional Ed25519 signature (detached `plugin.sig` or `[signature]` in `plugin.toml`).
        let detached_sig = match load_detached_signature(dir) {
            Ok(s) => s,
            Err(err) => {
                self.record_fault(
                    dir,
                    &valid,
                    SignatureStatus::Invalid {
                        reason: err.to_string(),
                    },
                    err.to_string(),
                );
                return Err(err);
            }
        };
        let sig_spec = detached_sig.as_ref().or(valid.signature.as_ref());
        let digest = compute_plugin_signing_digest_for_manifest(&valid, &entry_bytes);
        let signature_status = {
            let keyring = self.trusted_keyring.read();
            verify_plugin_signature(&digest, sig_spec, &keyring)
        };
        if let SignatureStatus::Invalid { ref reason } = signature_status {
            let err = RuntimeError::InvalidSignature(reason.clone());
            self.record_fault(dir, &valid, signature_status, err.to_string());
            return Err(err);
        }

        // Resolve effective granted capabilities/domains/paths from persisted user grant (if any).
        let (granted_caps, approved_domains, approved_paths) = {
            let store = self.permission_store.read();
            if let Some(grant) = store.get(&plugin_id) {
                if grant.approved {
                    (
                        grant.granted_capabilities & valid.external_capabilities,
                        grant.approved_domains.clone(),
                        grant.approved_paths.clone(),
                    )
                } else {
                    (ExternalCapabilities::empty(), Vec::new(), Vec::new())
                }
            } else {
                (
                    valid.external_capabilities,
                    valid.allowed_domains.clone(),
                    valid.allowed_paths.clone(),
                )
            }
        };

        let i18n_scope = self.current_i18n_scope();
        i18n_scope
            .registry
            .unregister_scoped_owner(i18n_scope.scope, &plugin_id);
        let mut bridge = PluginHostBridge::with_external_capabilities(
            plugin_id.clone(),
            granted_caps,
            approved_domains,
            approved_paths,
            Arc::clone(&i18n_scope.registry),
            i18n_scope.scope,
        );
        bridge.set_terminal_bridge(self.terminal_bridge.read().clone());
        bridge.set_allow_loopback_http(self.allow_loopback_http.load(Ordering::Acquire));

        let instantiate_outcome = catch_unwind(AssertUnwindSafe(
            || -> Result<RuntimeEngine, RuntimeError> {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                match valid.runtime {
                    ExternalRuntimeKind::Wasm => {
                        let module = WasmModule::decode_with_limits(&entry_bytes, valid.limits)?;
                        let mut inst = WasmInstance::instantiate(
                            plugin_id.clone(),
                            module,
                            valid.limits,
                            &mut bridge,
                        )?;
                        inst.activate(&mut bridge)?;
                        Ok(RuntimeEngine::Wasm(Box::new(inst)))
                    }
                    ExternalRuntimeKind::Lua => {
                        let source = String::from_utf8(entry_bytes).map_err(|err| {
                            RuntimeError::LuaSyntax(format!("invalid UTF-8 Lua source: {err}"))
                        })?;
                        let mut vm = LuaVm::new(plugin_id.clone(), valid.limits);
                        let _ = vm.eval_chunk(&source, &mut bridge)?;
                        let _ = vm.call_global_if_exists("activate", Vec::new(), &mut bridge)?;
                        Ok(RuntimeEngine::Lua(vm))
                    }
                }
            },
        ));

        match instantiate_outcome {
            Ok(Ok(engine)) => {
                let removed_prev_slot = {
                    let mut guard = self.inner.write();
                    let prev_slot = if let Some(prev_id) =
                        guard.dir_to_id.insert(dir.to_path_buf(), plugin_id.clone())
                        && prev_id != plugin_id
                    {
                        guard.slots.remove(&prev_id).map(|slot| (prev_id, slot))
                    } else {
                        None
                    };
                    guard.ever_synced_command_owners.insert(plugin_id.clone());
                    guard.slots.insert(
                        plugin_id.clone(),
                        ExternalPluginSlot {
                            dir: dir.to_path_buf(),
                            manifest: valid,
                            signature_status,
                            state: PluginState::Active,
                            fault_reason: None,
                            bridge,
                            engine: Some(engine),
                        },
                    );
                    guard.revision = guard.revision.wrapping_add(1);
                    prev_slot
                };
                if let Some((prev_id, old_slot)) = removed_prev_slot
                    && old_slot.bridge.has_registered_i18n()
                {
                    old_slot
                        .bridge
                        .i18n()
                        .unregister_scoped_owner(old_slot.bridge.i18n_scope(), &prev_id);
                }
                self.rebuild_derived_caches();
                Ok(plugin_id)
            }
            Ok(Err(err)) => {
                tracing::error!(plugin = %plugin_id, dir = %dir.display(), %err, "failed to load external plugin");
                self.record_fault(dir, &valid, signature_status, err.to_string());
                Err(err)
            }
            Err(payload) => {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(plugin = %plugin_id, dir = %dir.display(), panic = %panic_msg, "external plugin panicked during activate");
                let err = RuntimeError::Panicked {
                    plugin_id: plugin_id.clone(),
                    phase: "activate",
                };
                self.record_fault(dir, &valid, signature_status, format!("{err}: {panic_msg}"));
                Err(err)
            }
        }
    }

    pub fn reload_plugin_dir(&self, dir: &Path) -> Result<PluginId, RuntimeError> {
        self.load_plugin_dir(dir)
    }

    /// Unloads an external plugin by ID, purging 100% of its contributions and dynamic i18n keys.
    pub fn unload_plugin(&self, id: &PluginId) -> bool {
        let removed_slot = {
            let mut guard = self.inner.write();
            if let Some(slot) = guard.slots.remove(id) {
                guard.dir_to_id.remove(&slot.dir);
                guard.revision = guard.revision.wrapping_add(1);
                Some(slot)
            } else {
                None
            }
        };
        if let Some(slot) = removed_slot {
            if slot.bridge.has_registered_i18n() {
                slot.bridge
                    .i18n()
                    .unregister_scoped_owner(slot.bridge.i18n_scope(), id);
            }
            self.rebuild_derived_caches();
            true
        } else {
            false
        }
    }

    pub(crate) fn unload_all_plugins(&self) {
        let ids: Vec<PluginId> = self.inner.read().slots.keys().cloned().collect();
        for id in ids {
            self.unload_plugin(&id);
        }
    }

    pub fn unload_plugin_by_dir(&self, dir: &Path) -> Option<PluginId> {
        let id = self.inner.read().dir_to_id.get(dir).cloned()?;
        self.unload_plugin(&id).then_some(id)
    }

    pub fn apply_watch_events(&self, events: &[ExternalReloadEvent]) -> Vec<ExternalLoadOutcome> {
        let mut outcomes = Vec::with_capacity(events.len());
        for ev in events {
            match ev {
                ExternalReloadEvent::Added(dir) => match self.load_plugin_dir(dir) {
                    Ok(id) => {
                        tracing::info!(plugin = %id, dir = %dir.display(), "external plugin loaded");
                        outcomes.push(ExternalLoadOutcome::Loaded(id));
                    }
                    Err(err) => {
                        tracing::error!(dir = %dir.display(), %err, "external plugin load faulted");
                        outcomes.push(ExternalLoadOutcome::Faulted {
                            dir: dir.clone(),
                            plugin_id: self.inner.read().dir_to_id.get(dir).cloned(),
                            reason: err.to_string(),
                        });
                    }
                },
                ExternalReloadEvent::Modified(dir) => match self.reload_plugin_dir(dir) {
                    Ok(id) => {
                        tracing::info!(plugin = %id, dir = %dir.display(), "external plugin reloaded");
                        outcomes.push(ExternalLoadOutcome::Reloaded(id));
                    }
                    Err(err) => {
                        tracing::error!(dir = %dir.display(), %err, "external plugin reload faulted");
                        outcomes.push(ExternalLoadOutcome::Faulted {
                            dir: dir.clone(),
                            plugin_id: self.inner.read().dir_to_id.get(dir).cloned(),
                            reason: err.to_string(),
                        });
                    }
                },
                ExternalReloadEvent::Removed(dir) => {
                    if let Some(id) = self.unload_plugin_by_dir(dir) {
                        tracing::info!(plugin = %id, dir = %dir.display(), "external plugin unloaded");
                        outcomes.push(ExternalLoadOutcome::Unloaded(id));
                    }
                }
            }
        }
        outcomes
    }

    pub fn poll_hot_reload(&self, now: Instant) -> Vec<ExternalLoadOutcome> {
        let events = self.watch_state.lock().poll_once(now);
        if events.is_empty() {
            return Vec::new();
        }
        self.apply_watch_events(&events)
    }

    pub fn start_hot_reload_watcher(
        &self,
        options: ExternalWatchOptions,
    ) -> Result<
        (
            ExternalPluginWatcherHandle,
            std::sync::mpsc::Receiver<Vec<ExternalReloadEvent>>,
        ),
        std::io::Error,
    > {
        ExternalPluginWatcherHandle::spawn(self.root_dir.clone(), options)
    }

    pub fn start_hot_reload_watcher_with_callback<F>(
        &self,
        options: ExternalWatchOptions,
        on_events: F,
    ) -> Result<ExternalPluginWatcherHandle, std::io::Error>
    where
        F: FnMut(Vec<ExternalReloadEvent>) -> bool + Send + 'static,
    {
        ExternalPluginWatcherHandle::spawn_with_callback(self.root_dir.clone(), options, on_events)
    }

    /// Invokes a command owned by an active external plugin inside full fault/panic isolation.
    pub fn invoke_command(
        &self,
        command_id: &CommandId,
        args_json: &str,
    ) -> Result<Option<String>, RuntimeError> {
        let owner_and_handler = {
            let guard = self.inner.read();
            guard.slots.iter().find_map(|(id, slot)| {
                if slot.state != PluginState::Active {
                    return None;
                }
                slot.bridge
                    .contributions()
                    .commands
                    .iter()
                    .find(|c| c.id == command_id.as_str())
                    .map(|c| (id.clone(), c.handler.clone()))
            })
        };

        let Some((plugin_id, handler_name)) = owner_and_handler else {
            return Err(RuntimeError::PluginNotFound(PluginId::from(
                command_id.as_str(),
            )));
        };

        let result = {
            let mut guard = self.inner.write();
            let Some(slot) = guard.slots.get_mut(&plugin_id) else {
                return Err(RuntimeError::PluginNotFound(plugin_id));
            };
            if slot.state != PluginState::Active {
                return Err(RuntimeError::PluginFaulted {
                    plugin_id,
                    reason: slot
                        .fault_reason
                        .clone()
                        .unwrap_or_else(|| "plugin inactive".to_string()),
                });
            }
            slot.bridge.set_event_json(args_json);
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                match slot.engine.as_mut() {
                    Some(RuntimeEngine::Wasm(inst)) => inst.invoke_command(
                        command_id.as_str(),
                        handler_name.as_deref(),
                        args_json,
                        &mut slot.bridge,
                    ),
                    Some(RuntimeEngine::Lua(vm)) => vm.invoke_command(
                        command_id.as_str(),
                        handler_name.as_deref(),
                        args_json,
                        &mut slot.bridge,
                    ),
                    None => Ok(None),
                }
            }));

            match outcome {
                Ok(Ok(res)) => {
                    guard.revision = guard.revision.wrapping_add(1);
                    Ok(res)
                }
                Ok(Err(err)) => {
                    tracing::error!(plugin = %plugin_id, command = %command_id, %err, "external plugin command failed");
                    slot.state = PluginState::Faulted;
                    slot.fault_reason = Some(err.to_string());
                    slot.engine = None;
                    guard.revision = guard.revision.wrapping_add(1);
                    Err(err)
                }
                Err(payload) => {
                    let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                    tracing::error!(plugin = %plugin_id, command = %command_id, panic = %panic_msg, "external plugin panicked during invoke_command");
                    let err = RuntimeError::Panicked {
                        plugin_id: plugin_id.clone(),
                        phase: "invoke_command",
                    };
                    slot.state = PluginState::Faulted;
                    slot.fault_reason = Some(format!("{err}: {panic_msg}"));
                    slot.engine = None;
                    guard.revision = guard.revision.wrapping_add(1);
                    Err(err)
                }
            }
        };

        self.rebuild_derived_caches();
        result
    }

    /// Requests an active WASM external plugin to refresh one of its declarative panels.
    pub fn refresh_declarative_panel(
        &self,
        plugin_id: &PluginId,
        panel_id: &str,
    ) -> Result<(), RuntimeError> {
        let mut guard = self.inner.write();
        let Some(slot) = guard.slots.get_mut(plugin_id) else {
            return Err(RuntimeError::PluginNotFound(plugin_id.clone()));
        };
        if slot.state != PluginState::Active {
            return Ok(());
        }
        if let Some(RuntimeEngine::Wasm(inst)) = slot.engine.as_mut() {
            inst.render_panel(panel_id, &mut slot.bridge)?;
            guard.revision = guard.revision.wrapping_add(1);
        }
        drop(guard);
        self.rebuild_derived_caches();
        Ok(())
    }

    /// Dispatches a `session_focused` event to external plugins subscribed to `session_focused` or `*`.
    pub fn dispatch_session_focused(
        &self,
        session_id: SessionId,
        label: &str,
        cwd: Option<&str>,
    ) -> Vec<HostAction> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let payload = serde_json::json!({
            "event": "session_focused",
            "session_id": session_id.to_string(),
            "label": label,
            "cwd": cwd,
        });
        self.dispatch_named_event("session_focused", &payload)
    }

    /// Dispatches a `pawsh-plugin-api` [`HostEvent`] to every active external plugin subscribed
    /// to its matching session event name (fault-isolated per plugin).
    pub fn dispatch_host_event(&self, event: &HostEvent) -> Vec<HostAction> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let needed_hook = host_event_to_hook_bit(event);
        if needed_hook.is_empty()
            || (self.active_hooks.load(Ordering::Acquire) & needed_hook.bits()) == 0
        {
            return Vec::new();
        }
        let Some((event_name, payload)) = serialize_host_event(event) else {
            return Vec::new();
        };
        self.dispatch_named_event(event_name, &payload)
    }

    fn dispatch_named_event(
        &self,
        event_name: &str,
        payload: &serde_json::Value,
    ) -> Vec<HostAction> {
        let payload_str = payload.to_string();
        let mut any_changed = false;
        {
            let mut guard = self.inner.write();
            let plugin_ids: Vec<PluginId> = guard.slots.keys().cloned().collect();
            for pid in plugin_ids {
                let Some(slot) = guard.slots.get_mut(&pid) else {
                    continue;
                };
                if slot.state != PluginState::Active
                    || !slot
                        .bridge
                        .external_capabilities()
                        .contains(ExternalCapabilities::SESSION_EVENTS)
                {
                    continue;
                }
                let subscribed: Vec<String> = slot
                    .bridge
                    .contributions()
                    .session_hooks
                    .iter()
                    .filter(|h| h.event_name == event_name || h.event_name == "*")
                    .map(|h| h.handler.clone())
                    .collect();
                if subscribed.is_empty() {
                    continue;
                }

                slot.bridge.set_event_json(payload_str.clone());
                let res = catch_unwind(AssertUnwindSafe(|| -> Result<(), RuntimeError> {
                    let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                    match slot.engine.as_mut() {
                        Some(RuntimeEngine::Wasm(inst)) => {
                            inst.dispatch_event(&subscribed, &payload_str, &mut slot.bridge)
                        }
                        Some(RuntimeEngine::Lua(vm)) => {
                            vm.dispatch_session_event(event_name, payload, &mut slot.bridge)
                        }
                        None => Ok(()),
                    }
                }));
                any_changed = true;
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        tracing::error!(plugin = %pid, event = event_name, %err, "external plugin faulted handling event");
                        slot.state = PluginState::Faulted;
                        slot.fault_reason = Some(err.to_string());
                        slot.engine = None;
                    }
                    Err(payload) => {
                        let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                        tracing::error!(plugin = %pid, event = event_name, panic = %panic_msg, "external plugin panicked handling event");
                        slot.state = PluginState::Faulted;
                        slot.fault_reason =
                            Some(format!("panic during event dispatch: {panic_msg}"));
                        slot.engine = None;
                    }
                }
            }
            if any_changed {
                guard.revision = guard.revision.wrapping_add(1);
            }
        }

        if any_changed {
            self.rebuild_derived_caches();
            vec![HostAction::NotifyPluginUi]
        } else {
            Vec::new()
        }
    }

    pub fn state_of(&self, id: &PluginId) -> Option<PluginState> {
        self.inner.read().slots.get(id).map(|s| s.state)
    }

    pub fn fault_reason(&self, id: &PluginId) -> Option<String> {
        self.inner
            .read()
            .slots
            .get(id)
            .and_then(|s| s.fault_reason.clone())
    }

    /// Returns descriptors for all discovered external plugins sorted by plugin ID.
    pub fn descriptors(&self) -> Vec<ExternalPluginDescriptor> {
        let guard = self.inner.read();
        let mut out: Vec<ExternalPluginDescriptor> = guard
            .slots
            .values()
            .map(|slot| {
                let c = slot.bridge.contributions();
                ExternalPluginDescriptor {
                    id: slot.manifest.id.clone(),
                    name: slot.manifest.name.clone(),
                    version: slot.manifest.version.clone(),
                    api_version: slot.manifest.api_version,
                    min_pawsh_version: slot.manifest.min_pawsh_version.clone(),
                    description: slot.manifest.description.clone(),
                    author: slot.manifest.author.clone(),
                    category: slot.manifest.category,
                    runtime: slot.manifest.runtime,
                    capabilities: slot.manifest.capabilities,
                    requested_capabilities: slot.manifest.external_capabilities,
                    granted_capabilities: slot.bridge.external_capabilities(),
                    allowed_domains: slot.bridge.approved_domains().to_vec(),
                    allowed_paths: slot.bridge.approved_paths().to_vec(),
                    signature_status: slot.signature_status.clone(),
                    dir: slot.dir.clone(),
                    state: slot.state,
                    fault_reason: slot.fault_reason.clone(),
                    command_count: c.commands.len(),
                    status_segment_count: c.status_segments.len(),
                    highlight_rule_count: c.highlight_rules.len(),
                    quick_connect_count: c.quick_connect.len(),
                    setting_count: c.settings.len(),
                    declarative_panel_count: c.declarative_panels.len(),
                }
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    pub fn contributions_of(&self, id: &PluginId) -> Option<ExternalPluginContributions> {
        let guard = self.inner.read();
        let slot = guard.slots.get(id)?;
        (slot.state == PluginState::Active).then(|| slot.bridge.contributions().clone())
    }

    pub fn command_specs(&self) -> Vec<CommandSpec> {
        let guard = self.inner.read();
        let mut specs = Vec::new();
        for slot in guard.slots.values() {
            if slot.state != PluginState::Active
                || !slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::COMMAND_PALETTE)
            {
                continue;
            }
            let keybindings: &[crate::api::ExternalKeybindingRegistration] = if slot
                .bridge
                .external_capabilities()
                .contains(ExternalCapabilities::KEYBINDINGS)
            {
                &slot.bridge.contributions().keybindings
            } else {
                &[]
            };
            specs.extend(build_command_specs(
                &slot.manifest.id,
                &slot.bridge.contributions().commands,
                keybindings,
            ));
        }
        specs.sort_by(|a, b| a.id.cmp(&b.id));
        specs
    }

    /// Returns the owning external plugin ID for an active command ID, if any.
    pub fn owner_of_command(&self, command_id: &CommandId) -> Option<PluginId> {
        let guard = self.inner.read();
        guard.slots.iter().find_map(|(id, slot)| {
            if slot.state != PluginState::Active {
                return None;
            }
            slot.bridge
                .contributions()
                .commands
                .iter()
                .any(|c| c.id == command_id.as_str())
                .then(|| id.clone())
        })
    }

    pub fn sync_into_command_registry(&self, registry: &mut CommandRegistry) {
        let owners_to_clear: Vec<PluginId> = {
            let mut guard = self.inner.write();
            let current_ids: Vec<PluginId> = guard.slots.keys().cloned().collect();
            for id in &current_ids {
                guard.ever_synced_command_owners.insert(id.clone());
            }
            guard.ever_synced_command_owners.iter().cloned().collect()
        };
        for id in &owners_to_clear {
            registry.unregister_plugin(id);
        }
        for spec in self.command_specs() {
            registry.register(spec);
        }
    }

    /// Removes all commands ever synced by external plugins from `registry`
    /// (used when hot-disabling the external runtime bridge).
    pub fn unregister_all_from_command_registry(&self, registry: &mut CommandRegistry) {
        let owners_to_clear: Vec<PluginId> = {
            let mut guard = self.inner.write();
            let current_ids: Vec<PluginId> = guard.slots.keys().cloned().collect();
            for id in &current_ids {
                guard.ever_synced_command_owners.insert(id.clone());
            }
            guard.ever_synced_command_owners.iter().cloned().collect()
        };
        for id in &owners_to_clear {
            registry.unregister_plugin(id);
        }
    }

    pub fn status_segments(&self) -> Vec<ExternalStatusSegment> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active
                && slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::STATUS_BAR)
            {
                out.extend(slot.bridge.contributions().status_segments.iter().cloned());
            }
        }
        out.sort_by(|a, b| a.owner.cmp(&b.owner).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn declarative_panels(&self) -> Vec<DeclarativePanel> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active
                && slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::DECLARATIVE_UI)
            {
                out.extend(
                    slot.bridge
                        .contributions()
                        .declarative_panels
                        .iter()
                        .cloned(),
                );
            }
        }
        out.sort_by(|a, b| a.owner.cmp(&b.owner).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn highlight_rules(&self) -> Vec<ExternalHighlightRule> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active
                && slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::ROW_HIGHLIGHTER)
            {
                out.extend(slot.bridge.contributions().highlight_rules.iter().cloned());
            }
        }
        out.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn quick_connect_items(&self) -> Vec<ExternalQuickConnectItem> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active
                && slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::QUICK_CONNECT)
            {
                out.extend(slot.bridge.contributions().quick_connect.iter().cloned());
            }
        }
        out.sort_by(|a, b| a.owner.cmp(&b.owner).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn settings_schemas(&self) -> Vec<ExternalSettingDef> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active
                && slot
                    .bridge
                    .external_capabilities()
                    .contains(ExternalCapabilities::SETTINGS_UI)
            {
                out.extend(slot.bridge.contributions().settings.iter().cloned());
            }
        }
        out.sort_by(|a, b| a.owner.cmp(&b.owner).then_with(|| a.key.cmp(&b.key)));
        out
    }

    pub fn toasts(&self) -> Vec<ExternalToast> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active {
                out.extend(slot.bridge.contributions().toasts.iter().cloned());
            }
        }
        out
    }

    pub fn logs(&self) -> Vec<ExternalLogEntry> {
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            out.extend(slot.bridge.contributions().logs.iter().cloned());
        }
        out
    }

    pub fn row_highlighter(&self) -> Arc<dyn RowHighlighter> {
        Arc::clone(&self.highlighter) as Arc<dyn RowHighlighter>
    }

    pub fn quick_connect_provider(&self) -> Arc<dyn QuickConnectProvider> {
        Arc::new(ExternalQuickConnectProvider { host: self.clone() })
    }

    pub fn as_pawsh_plugin(&self) -> Box<dyn PawshPlugin> {
        Box::new(ExternalPluginBridgePlugin { host: self.clone() })
    }

    pub fn create_plugin_adapter(&self, id: &PluginId) -> Option<Box<dyn PawshPlugin>> {
        let manifest = {
            let guard = self.inner.read();
            guard.slots.get(id)?.manifest.clone()
        };
        Some(Box::new(SingleExternalPluginAdapter {
            host: self.clone(),
            manifest,
        }))
    }

    fn record_fault(
        &self,
        dir: &Path,
        manifest: &ValidatedExternalManifest,
        signature_status: SignatureStatus,
        reason: String,
    ) {
        let i18n_scope = self.current_i18n_scope();
        i18n_scope
            .registry
            .unregister_scoped_owner(i18n_scope.scope, &manifest.id);
        {
            let mut guard = self.inner.write();
            guard
                .dir_to_id
                .insert(dir.to_path_buf(), manifest.id.clone());
            guard.slots.insert(
                manifest.id.clone(),
                ExternalPluginSlot {
                    dir: dir.to_path_buf(),
                    manifest: manifest.clone(),
                    signature_status,
                    state: PluginState::Faulted,
                    fault_reason: Some(reason),
                    bridge: PluginHostBridge::with_external_capabilities(
                        manifest.id.clone(),
                        manifest.external_capabilities,
                        manifest.allowed_domains.clone(),
                        manifest.allowed_paths.clone(),
                        Arc::clone(&i18n_scope.registry),
                        i18n_scope.scope,
                    ),
                    engine: None,
                },
            );
            guard.revision = guard.revision.wrapping_add(1);
        }
        self.rebuild_derived_caches();
    }

    fn rebuild_derived_caches(&self) {
        let (rev, active_count, active_hook_bits, rules) = {
            let guard = self.inner.read();
            let mut rules = Vec::new();
            let mut active_count = 0usize;
            let mut hook_bits = HookFlags::empty();
            for slot in guard.slots.values() {
                if slot.state == PluginState::Active {
                    active_count += 1;
                    let caps = slot.bridge.external_capabilities();
                    let contribs = slot.bridge.contributions();
                    if caps.contains(ExternalCapabilities::ROW_HIGHLIGHTER) {
                        rules.extend(contribs.highlight_rules.iter().cloned());
                    }
                    if caps.contains(ExternalCapabilities::SESSION_EVENTS) {
                        for hook in &contribs.session_hooks {
                            hook_bits |= external_event_name_to_hook_bits(&hook.event_name);
                        }
                    }
                }
            }
            (guard.revision, active_count, hook_bits, rules)
        };
        self.active_slot_count
            .store(active_count, Ordering::Release);
        self.active_hooks
            .store(active_hook_bits.bits(), Ordering::Release);
        self.revision_atomic.store(rev, Ordering::Release);
        self.highlighter.update(rev, &rules);
    }
}
