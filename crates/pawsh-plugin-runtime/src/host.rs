//! Fault-isolated [`ExternalPluginHost`] managing external WASM and Lua plugins with live
//! hot-reload and clean bridges into `pawsh-plugin-api` (`PawshPlugin`, `CommandRegistry`,
//! `QuickConnectProvider`, `RowHighlighter`, status segments, settings schemas, and session hooks).

use crate::api::{
    ExternalCommandRegistration, ExternalHighlightRule, ExternalKeybindingRegistration,
    ExternalLogEntry, ExternalPluginContributions, ExternalQuickConnectItem, ExternalSettingDef,
    ExternalStatusSegment, ExternalToast, PluginHostBridge, RuntimeError,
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
use crate::wasm_vm::{WasmInstance, WasmModule};
use aho_corasick::{AhoCorasick, AhoCorasickBuilder};
use arc_swap::ArcSwap;
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    HighlightSpan, HighlightStyle, I18nRegistry, I18nScopeId, PluginId, RowHighlighter,
    SessionTarget,
};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginManifest, PluginResult, PluginState, QuickConnectEntry,
    QuickConnectProvider,
};
use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Deduplicated `&'static str` interner used only when bridging dynamic external manifests
/// into `PluginManifest` / `KeybindingSpec` static string slices so repeated reloads never
/// leak unbounded memory.
fn intern_static_str(s: &str) -> &'static str {
    static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(HashSet::new()));
    let mut guard = pool.lock();
    if let Some(&existing) = guard.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    guard.insert(leaked);
    leaked
}

/// Read-only runtime descriptor for a discovered external plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalPluginDescriptor {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub category: PluginCategory,
    pub runtime: ExternalRuntimeKind,
    pub capabilities: PluginCapabilities,
    pub dir: PathBuf,
    pub state: PluginState,
    pub fault_reason: Option<String>,
    pub command_count: usize,
    pub status_segment_count: usize,
    pub highlight_rule_count: usize,
    pub quick_connect_count: usize,
    pub setting_count: usize,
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
    Wasm(WasmInstance),
    Lua(LuaVm),
}

struct ExternalPluginSlot {
    dir: PathBuf,
    manifest: ValidatedExternalManifest,
    state: PluginState,
    fault_reason: Option<String>,
    bridge: PluginHostBridge,
    engine: Option<RuntimeEngine>,
}

struct HostInner {
    slots: HashMap<PluginId, ExternalPluginSlot>,
    dir_to_id: HashMap<PathBuf, PluginId>,
    revision: u64,
}

/// Compiled lock-free highlight rule set merged across all active external plugins.
#[derive(Default)]
struct CompiledExternalRules {
    revision: u64,
    literal_cs: Option<AhoCorasick>,
    literal_cs_styles: Vec<(HighlightStyle, u16)>,
    literal_ci: Option<AhoCorasick>,
    literal_ci_styles: Vec<(HighlightStyle, u16)>,
    regex_set: Option<RegexSet>,
    regexes: Vec<(Regex, HighlightStyle, u16)>,
}

impl CompiledExternalRules {
    fn compile(revision: u64, rules: &[ExternalHighlightRule]) -> Self {
        let mut cs_pats = Vec::new();
        let mut cs_styles = Vec::new();
        let mut ci_pats = Vec::new();
        let mut ci_styles = Vec::new();
        let mut rx_pats = Vec::new();
        let mut rx_compiled = Vec::new();

        for rule in rules {
            let style = HighlightStyle {
                fg: rule.fg,
                bg: rule.bg,
                bold: rule.bold,
                italic: rule.italic,
                underline: rule.underline,
            };
            if style.is_empty() || rule.pattern.is_empty() {
                continue;
            }
            if rule.is_regex {
                let pat = if rule.case_insensitive {
                    format!("(?i){}", rule.pattern)
                } else {
                    rule.pattern.clone()
                };
                if let Ok(re) = RegexBuilder::new(&pat).size_limit(256 * 1024).build() {
                    rx_pats.push(pat);
                    rx_compiled.push((re, style, rule.priority));
                }
            } else if rule.case_insensitive {
                ci_pats.push(rule.pattern.as_str());
                ci_styles.push((style, rule.priority));
            } else {
                cs_pats.push(rule.pattern.as_str());
                cs_styles.push((style, rule.priority));
            }
        }

        let literal_cs = (!cs_pats.is_empty())
            .then(|| AhoCorasick::new(&cs_pats).ok())
            .flatten();
        let literal_ci = (!ci_pats.is_empty())
            .then(|| {
                AhoCorasickBuilder::new()
                    .ascii_case_insensitive(true)
                    .build(&ci_pats)
                    .ok()
            })
            .flatten();
        let regex_set = (!rx_pats.is_empty())
            .then(|| {
                RegexSetBuilder::new(&rx_pats)
                    .size_limit(512 * 1024)
                    .build()
                    .ok()
            })
            .flatten();

        Self {
            revision,
            literal_cs,
            literal_cs_styles: cs_styles,
            literal_ci,
            literal_ci_styles: ci_styles,
            regex_set,
            regexes: rx_compiled,
        }
    }

    fn is_enabled(&self) -> bool {
        self.literal_cs.is_some() || self.literal_ci.is_some() || self.regex_set.is_some()
    }
}

/// Lock-free [`RowHighlighter`] dynamically fed by active external plugins' `add_highlight_rule`
/// registrations.
pub struct ExternalRowHighlighter {
    compiled: ArcSwap<CompiledExternalRules>,
}

impl Default for ExternalRowHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl ExternalRowHighlighter {
    pub fn new() -> Self {
        Self {
            compiled: ArcSwap::from_pointee(CompiledExternalRules::default()),
        }
    }

    fn update(&self, revision: u64, rules: &[ExternalHighlightRule]) {
        self.compiled
            .store(Arc::new(CompiledExternalRules::compile(revision, rules)));
    }
}

impl RowHighlighter for ExternalRowHighlighter {
    fn revision(&self) -> u64 {
        self.compiled.load().revision
    }

    fn is_enabled(&self) -> bool {
        self.compiled.load().is_enabled()
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        let rules = self.compiled.load();
        if !rules.is_enabled() || row_text.is_empty() {
            return;
        }
        let byte_to_col = |byte_idx: usize| -> u16 {
            if let Some(map) = col_map {
                map.get(byte_idx)
                    .copied()
                    .unwrap_or_else(|| map.last().copied().unwrap_or(0).saturating_add(1))
            } else {
                u16::try_from(byte_idx).unwrap_or(u16::MAX)
            }
        };

        if let Some(ref ac) = rules.literal_cs {
            for m in ac.find_iter(row_text) {
                let (style, priority) = rules.literal_cs_styles[m.pattern().as_usize()];
                out.push(HighlightSpan::new(
                    byte_to_col(m.start()),
                    byte_to_col(m.end()),
                    style,
                    priority,
                ));
            }
        }
        if let Some(ref ac) = rules.literal_ci {
            for m in ac.find_iter(row_text) {
                let (style, priority) = rules.literal_ci_styles[m.pattern().as_usize()];
                out.push(HighlightSpan::new(
                    byte_to_col(m.start()),
                    byte_to_col(m.end()),
                    style,
                    priority,
                ));
            }
        }
        if let Some(ref rset) = rules.regex_set {
            for idx in rset.matches(row_text) {
                let (ref re, style, priority) = rules.regexes[idx];
                for m in re.find_iter(row_text) {
                    if m.start() < m.end() {
                        out.push(HighlightSpan::new(
                            byte_to_col(m.start()),
                            byte_to_col(m.end()),
                            style,
                            priority,
                        ));
                    }
                }
            }
        }
    }
}

/// [`QuickConnectProvider`] exposing quick-connect entries registered by active external plugins.
pub struct ExternalQuickConnectProvider {
    host: ExternalPluginHost,
}

impl QuickConnectProvider for ExternalQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        "pawsh.external_runtime"
    }

    fn provider_meta(&self) -> pawsh_plugin_api::ConnectionProviderMeta {
        let mut schemes: Vec<String> = self
            .host
            .quick_connect_items()
            .into_iter()
            .map(|item| item.transport_id)
            .collect();
        schemes.sort();
        schemes.dedup();
        pawsh_plugin_api::ConnectionProviderMeta {
            provider_id: self.provider_id().to_string(),
            display_name: "External".to_string(),
            short_name: "External".to_string(),
            icon_path: Some("icons/blocks.svg".to_string()),
            transport_schemes: schemes,
            primary_create_command: None,
            refresh_command: None,
            priority: 90,
            show_when_empty_in_filter: false,
        }
    }

    fn parse_direct_target(&self, _query: &str) -> Option<QuickConnectEntry> {
        None
    }

    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
        let q = query.trim().to_ascii_lowercase();
        self.host
            .quick_connect_items()
            .into_iter()
            .filter(|item| {
                q.is_empty()
                    || item.title.to_ascii_lowercase().contains(&q)
                    || item.subtitle.to_ascii_lowercase().contains(&q)
                    || item.id.to_ascii_lowercase().contains(&q)
            })
            .map(|item| QuickConnectEntry {
                id: format!("{}:{}", item.owner, item.id),
                provider_id: self.provider_id().to_string(),
                title: item.title.clone(),
                subtitle: item.subtitle.clone(),
                badge: item.badge.clone(),
                icon_path: Some("icons/blocks.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target: SessionTarget {
                    transport_id: item.transport_id,
                    label: item.title,
                    subtitle: (!item.subtitle.is_empty()).then_some(item.subtitle),
                    icon_path: Some("icons/blocks.svg".to_string()),
                    color_tag: None,
                    env_tag: None,
                    payload: item.payload,
                },
                edit_command: None,
                delete_command: None,
            })
            .collect()
    }
}

/// RAII guard owning an isolated [`I18nScopeId`] for an [`ExternalPluginHost`] instance.
///
/// Automatically purges all dynamic external-plugin translations when the final reference drops.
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

/// Thread-safe, fault-isolated host for dynamic third-party `.wasm` and `.lua` external plugins
/// with live debounced hot-reload and seamless `pawsh-plugin-api` bridging.
#[derive(Clone)]
pub struct ExternalPluginHost {
    root_dir: PathBuf,
    inner: Arc<RwLock<HostInner>>,
    highlighter: Arc<ExternalRowHighlighter>,
    watch_state: Arc<Mutex<ExternalPluginWatchState>>,
    revision_atomic: Arc<AtomicU64>,
    active_slot_count: Arc<AtomicUsize>,
    active_hooks: Arc<AtomicU64>,
    i18n_scope: Arc<RwLock<Arc<ExternalI18nScope>>>,
}

impl ExternalPluginHost {
    /// Creates an external plugin host scanning `external_dir` (e.g. `<config_dir>/plugins/external`).
    pub fn new(external_dir: PathBuf) -> Self {
        Self::with_watch_options(external_dir, ExternalWatchOptions::default())
    }

    /// Creates an external plugin host rooted at `<config_dir>/plugins/external`.
    pub fn for_config_dir(config_dir: &Path) -> Self {
        Self::new(external_plugins_dir(config_dir))
    }

    /// Creates an external plugin host wired to an explicit [`I18nRegistry`].
    pub fn with_i18n(external_dir: PathBuf, i18n: Arc<I18nRegistry>) -> Self {
        let host = Self::with_watch_options(external_dir, ExternalWatchOptions::default());
        host.attach_i18n(i18n);
        host
    }

    /// Creates an external plugin host with custom hot-reload debounce/poll tuning.
    pub fn with_watch_options(external_dir: PathBuf, options: ExternalWatchOptions) -> Self {
        let watch_state = ExternalPluginWatchState::new(external_dir.clone(), options);
        let i18n_scope = Arc::new(ExternalI18nScope::new(pawsh_core::global_i18n_arc()));
        Self {
            root_dir: external_dir,
            inner: Arc::new(RwLock::new(HostInner {
                slots: HashMap::new(),
                dir_to_id: HashMap::new(),
                revision: 0,
            })),
            highlighter: Arc::new(ExternalRowHighlighter::new()),
            watch_state: Arc::new(Mutex::new(watch_state)),
            revision_atomic: Arc::new(AtomicU64::new(0)),
            active_slot_count: Arc::new(AtomicUsize::new(0)),
            active_hooks: Arc::new(AtomicU64::new(0)),
            i18n_scope: Arc::new(RwLock::new(i18n_scope)),
        }
    }

    /// Attaches this external plugin host to `i18n` under a dedicated [`I18nScopeId`].
    ///
    /// Called automatically when [`ExternalPluginBridgePlugin`] activates inside a
    /// [`pawsh_plugin_api::PluginHost`].
    pub fn attach_i18n(&self, i18n: Arc<I18nRegistry>) {
        let mut guard = self.i18n_scope.write();
        if Arc::ptr_eq(&guard.registry, &i18n) {
            return;
        }
        *guard = Arc::new(ExternalI18nScope::new(i18n));
    }

    /// Returns the [`I18nRegistry`] currently backing external plugin `i18n_*` host APIs.
    pub fn i18n(&self) -> Arc<I18nRegistry> {
        Arc::clone(&self.i18n_scope.read().registry)
    }

    /// Lock-free count of currently active external plugins.
    #[inline]
    pub fn active_plugin_count(&self) -> usize {
        self.active_slot_count.load(Ordering::Acquire)
    }

    /// Lock-free union of [`HookFlags`] subscribed by active external plugins.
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

    pub fn revision(&self) -> u64 {
        self.revision_atomic.load(Ordering::Acquire)
    }

    /// Discovers and loads every external plugin directory currently present under [`Self::root_dir`].
    ///
    /// Faults in one plugin NEVER prevent other external plugins from loading cleanly.
    pub fn load_all(&self) -> Vec<ExternalLoadOutcome> {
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
        // Synchronize watch baseline after bulk initial load.
        let opts = ExternalWatchOptions::default();
        *self.watch_state.lock() = ExternalPluginWatchState::new(self.root_dir.clone(), opts);
        outcomes
    }

    /// Loads or reloads a single external plugin directory containing `plugin.toml` + `.wasm`/`.lua`.
    ///
    /// If manifest validation, VM execution, fuel metering, or capability enforcement fails, the
    /// plugin is recorded in [`PluginState::Faulted`] with its `fault_reason` while the host and
    /// all other plugins remain unaffected.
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
            self.record_fault(dir, &valid, err.to_string());
            return Err(err);
        }

        let i18n_scope = self.current_i18n_scope();
        // Purge any prior dynamic translations owned by this plugin before re-evaluating its
        // activate hook so reloads replace stale keys cleanly and faults leave zero residue.
        i18n_scope
            .registry
            .unregister_scoped_owner(i18n_scope.scope, &plugin_id);
        let mut bridge = PluginHostBridge::with_i18n(
            plugin_id.clone(),
            valid.capabilities,
            Arc::clone(&i18n_scope.registry),
            i18n_scope.scope,
        );

        let instantiate_outcome = catch_unwind(AssertUnwindSafe(
            || -> Result<RuntimeEngine, RuntimeError> {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                match valid.runtime {
                    ExternalRuntimeKind::Wasm => {
                        let bytes =
                            std::fs::read(&entry_path).map_err(|source| RuntimeError::Io {
                                path: entry_path.clone(),
                                source,
                            })?;
                        let module = WasmModule::decode(&bytes)?;
                        let mut inst = WasmInstance::instantiate(
                            plugin_id.clone(),
                            module,
                            valid.limits,
                            &mut bridge,
                        )?;
                        if inst.has_export("activate") {
                            let _ = inst.call_export("activate", &[], &mut bridge)?;
                        }
                        Ok(RuntimeEngine::Wasm(inst))
                    }
                    ExternalRuntimeKind::Lua => {
                        let source = std::fs::read_to_string(&entry_path).map_err(|source| {
                            RuntimeError::Io {
                                path: entry_path.clone(),
                                source,
                            }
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
                    // If this directory previously owned a different plugin ID, clean up old slot.
                    let prev_slot = if let Some(prev_id) =
                        guard.dir_to_id.insert(dir.to_path_buf(), plugin_id.clone())
                        && prev_id != plugin_id
                    {
                        guard.slots.remove(&prev_id).map(|slot| (prev_id, slot))
                    } else {
                        None
                    };
                    guard.slots.insert(
                        plugin_id.clone(),
                        ExternalPluginSlot {
                            dir: dir.to_path_buf(),
                            manifest: valid,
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
                self.record_fault(dir, &valid, err.to_string());
                Err(err)
            }
            Err(payload) => {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(plugin = %plugin_id, dir = %dir.display(), panic = %panic_msg, "external plugin panicked during activate");
                let err = RuntimeError::Panicked {
                    plugin_id: plugin_id.clone(),
                    phase: "activate",
                };
                self.record_fault(dir, &valid, format!("{err}: {panic_msg}"));
                Err(err)
            }
        }
    }

    /// Reloads a plugin directory in place (purging its previous registrations before activating
    /// the updated version).
    pub fn reload_plugin_dir(&self, dir: &Path) -> Result<PluginId, RuntimeError> {
        self.load_plugin_dir(dir)
    }

    /// Unloads an external plugin by ID, purging 100% of its commands, status segments,
    /// highlight rules, quick-connect items, dynamic translations, and hooks.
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

    /// Unloads whatever plugin was loaded from `dir`.
    pub fn unload_plugin_by_dir(&self, dir: &Path) -> Option<PluginId> {
        let id = self.inner.read().dir_to_id.get(dir).cloned()?;
        self.unload_plugin(&id).then_some(id)
    }

    /// Applies debounced filesystem watcher events to live-add, hot-reload, or unload plugins.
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

    /// Executes one debounced hot-reload poll tick at `now` and applies any detected changes live.
    pub fn poll_hot_reload(&self, now: Instant) -> Vec<ExternalLoadOutcome> {
        let events = self.watch_state.lock().poll_once(now);
        if events.is_empty() {
            return Vec::new();
        }
        self.apply_watch_events(&events)
    }

    /// Spawns a pure-std background hot-reload watcher monitoring [`Self::root_dir`].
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

    /// Spawns a pure-std background hot-reload watcher invoking `on_events` directly on the
    /// watcher thread (eliminating any extra bridge thread when forwarding into Tokio).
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
                    Some(RuntimeEngine::Wasm(inst)) => {
                        let export = handler_name.as_deref().unwrap_or("on_command");
                        if inst.has_export(export) {
                            let _ = inst.call_export(export, &[], &mut slot.bridge)?;
                        }
                        Ok(slot.bridge.take_result_json())
                    }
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

    /// Dispatches a `pawsh-plugin-api` [`HostEvent`] to every active external plugin subscribed
    /// to its matching session event name (fault-isolated per plugin).
    ///
    /// Lock-free ~1ns fast path: returns immediately before JSON serialization or locking when
    /// zero active external plugins subscribe to `event`.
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
        let payload_str = payload.to_string();

        let mut any_changed = false;
        {
            let mut guard = self.inner.write();
            let plugin_ids: Vec<PluginId> = guard.slots.keys().cloned().collect();
            for pid in plugin_ids {
                let Some(slot) = guard.slots.get_mut(&pid) else {
                    continue;
                };
                if slot.state != PluginState::Active {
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
                            for handler in &subscribed {
                                if inst.has_export(handler) {
                                    let _ = inst.call_export(handler, &[], &mut slot.bridge)?;
                                }
                            }
                            Ok(())
                        }
                        Some(RuntimeEngine::Lua(vm)) => {
                            vm.dispatch_session_event(event_name, &payload, &mut slot.bridge)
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
                    description: slot.manifest.description.clone(),
                    author: slot.manifest.author.clone(),
                    category: slot.manifest.category,
                    runtime: slot.manifest.runtime,
                    capabilities: slot.manifest.capabilities,
                    dir: slot.dir.clone(),
                    state: slot.state,
                    fault_reason: slot.fault_reason.clone(),
                    command_count: c.commands.len(),
                    status_segment_count: c.status_segments.len(),
                    highlight_rule_count: c.highlight_rules.len(),
                    quick_connect_count: c.quick_connect.len(),
                    setting_count: c.settings.len(),
                }
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Returns a cloned snapshot of contributions for a single active plugin.
    pub fn contributions_of(&self, id: &PluginId) -> Option<ExternalPluginContributions> {
        let guard = self.inner.read();
        let slot = guard.slots.get(id)?;
        (slot.state == PluginState::Active).then(|| slot.bridge.contributions().clone())
    }

    /// Collects all commands registered by active external plugins as standard [`CommandSpec`]s.
    pub fn command_specs(&self) -> Vec<CommandSpec> {
        let guard = self.inner.read();
        let mut specs = Vec::new();
        for slot in guard.slots.values() {
            if slot.state != PluginState::Active {
                continue;
            }
            specs.extend(build_command_specs(
                &slot.manifest.id,
                &slot.bridge.contributions().commands,
                &slot.bridge.contributions().keybindings,
            ));
        }
        specs.sort_by(|a, b| a.id.cmp(&b.id));
        specs
    }

    /// Synchronizes all active external plugin commands into a `pawsh-plugin-api` [`CommandRegistry`].
    pub fn sync_into_command_registry(&self, registry: &mut CommandRegistry) {
        let existing_owners: Vec<PluginId> = self.inner.read().slots.keys().cloned().collect();
        for id in &existing_owners {
            registry.unregister_plugin(id);
        }
        for spec in self.command_specs() {
            registry.register(spec);
        }
    }

    pub fn status_segments(&self) -> Vec<ExternalStatusSegment> {
        if self.active_slot_count.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let guard = self.inner.read();
        let mut out = Vec::new();
        for slot in guard.slots.values() {
            if slot.state == PluginState::Active {
                out.extend(slot.bridge.contributions().status_segments.iter().cloned());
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
            if slot.state == PluginState::Active {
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
            if slot.state == PluginState::Active {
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
            if slot.state == PluginState::Active {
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

    /// Returns a lock-free [`RowHighlighter`] updated live whenever external plugins load/reload.
    pub fn row_highlighter(&self) -> Arc<dyn RowHighlighter> {
        Arc::clone(&self.highlighter) as Arc<dyn RowHighlighter>
    }

    /// Returns a [`QuickConnectProvider`] bridging all active external plugins into Command Palette.
    pub fn quick_connect_provider(&self) -> Arc<dyn QuickConnectProvider> {
        Arc::new(ExternalQuickConnectProvider { host: self.clone() })
    }

    /// Returns a host-level [`PawshPlugin`] bridge (`"pawsh.external_runtime"`) that integrates
    /// external plugin loading, commands, quick-connect items, and session hooks directly into
    /// Core's [`pawsh_plugin_api::PluginHost`].
    pub fn as_pawsh_plugin(&self) -> Box<dyn PawshPlugin> {
        Box::new(ExternalPluginBridgePlugin { host: self.clone() })
    }

    /// Wraps a single loaded external plugin as a standard [`PawshPlugin`] for direct registration
    /// inside [`pawsh_plugin_api::PluginHost`].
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

    fn record_fault(&self, dir: &Path, manifest: &ValidatedExternalManifest, reason: String) {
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
                    state: PluginState::Faulted,
                    fault_reason: Some(reason),
                    bridge: PluginHostBridge::with_i18n(
                        manifest.id.clone(),
                        manifest.capabilities,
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
                    let contribs = slot.bridge.contributions();
                    rules.extend(contribs.highlight_rules.iter().cloned());
                    for hook in &contribs.session_hooks {
                        hook_bits |= external_event_name_to_hook_bits(&hook.event_name);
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

const ALL_EXTERNAL_SESSION_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_BELL)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_COMMAND_FINISHED);

fn external_event_name_to_hook_bits(event_name: &str) -> HookFlags {
    match event_name {
        "session_opened" => HookFlags::ON_SESSION_OPENED,
        "session_closed" => HookFlags::ON_SESSION_CLOSED,
        "session_title_changed" => HookFlags::ON_TITLE_CHANGED,
        "session_bell" => HookFlags::ON_BELL,
        "cwd_changed" => HookFlags::ON_CWD_CHANGED,
        "command_finished" => HookFlags::ON_COMMAND_FINISHED,
        "*" => ALL_EXTERNAL_SESSION_HOOKS,
        _ => HookFlags::empty(),
    }
}

fn host_event_to_hook_bit(event: &HostEvent) -> HookFlags {
    match event {
        HostEvent::SessionOpened { .. } => HookFlags::ON_SESSION_OPENED,
        HostEvent::SessionClosed { .. } => HookFlags::ON_SESSION_CLOSED,
        HostEvent::SessionTitleChanged { .. } => HookFlags::ON_TITLE_CHANGED,
        HostEvent::SessionBell { .. } => HookFlags::ON_BELL,
        HostEvent::CwdChanged { .. } => HookFlags::ON_CWD_CHANGED,
        HostEvent::CommandFinished { .. } => HookFlags::ON_COMMAND_FINISHED,
        _ => HookFlags::empty(),
    }
}

fn build_command_specs(
    owner: &PluginId,
    commands: &[ExternalCommandRegistration],
    keybindings: &[ExternalKeybindingRegistration],
) -> Vec<CommandSpec> {
    commands
        .iter()
        .map(|cmd| {
            let mut spec = CommandSpec::new(cmd.id.clone(), owner.clone(), cmd.title.clone())
                .with_description(cmd.description.clone())
                .with_category(cmd.category.clone());
            if let Some(ref icon) = cmd.icon_path {
                spec = spec.with_icon(icon.clone());
            }
            for kb in keybindings.iter().filter(|k| k.command_id == cmd.id) {
                let binding = KeybindingSpec {
                    macos: kb.macos.as_deref().map(intern_static_str),
                    other: kb.other.as_deref().map(intern_static_str),
                    context: kb.context.as_deref().map(intern_static_str),
                };
                spec = spec.with_keybinding(binding);
            }
            spec
        })
        .collect()
}

fn serialize_host_event(event: &HostEvent) -> Option<(&'static str, serde_json::Value)> {
    match event {
        HostEvent::SessionOpened { session_id, target } => Some((
            "session_opened",
            serde_json::json!({
                "event": "session_opened",
                "session_id": session_id.to_string(),
                "transport_id": target.transport_id,
                "label": target.label,
            }),
        )),
        HostEvent::SessionClosed { session_id } => Some((
            "session_closed",
            serde_json::json!({
                "event": "session_closed",
                "session_id": session_id.to_string(),
            }),
        )),
        HostEvent::SessionTitleChanged { session_id, title } => Some((
            "session_title_changed",
            serde_json::json!({
                "event": "session_title_changed",
                "session_id": session_id.to_string(),
                "title": title,
            }),
        )),
        HostEvent::SessionBell { session_id } => Some((
            "session_bell",
            serde_json::json!({
                "event": "session_bell",
                "session_id": session_id.to_string(),
            }),
        )),
        HostEvent::CwdChanged { session_id, cwd } => Some((
            "cwd_changed",
            serde_json::json!({
                "event": "cwd_changed",
                "session_id": session_id.to_string(),
                "cwd": cwd,
            }),
        )),
        HostEvent::CommandFinished {
            session_id,
            command,
            exit_code,
            duration_ms,
            cwd,
            ..
        } => Some((
            "command_finished",
            serde_json::json!({
                "event": "command_finished",
                "session_id": session_id.to_string(),
                "command": command,
                "exit_code": exit_code,
                "duration_ms": duration_ms,
                "cwd": cwd,
            }),
        )),
        _ => None,
    }
}

/// Host-level [`PawshPlugin`] bridge (`"pawsh.external_runtime"`) integrating [`ExternalPluginHost`]
/// into Core's [`pawsh_plugin_api::PluginHost`].
pub struct ExternalPluginBridgePlugin {
    host: ExternalPluginHost,
}

impl PawshPlugin for ExternalPluginBridgePlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from("pawsh.external_runtime"),
            name: "External Plugin Runtime",
            version: env!("CARGO_PKG_VERSION"),
            description: "Sandboxed pure-Rust WASM and Lua third-party plugin ecosystem with live hot reload",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: PluginCapabilities::COMMANDS
                | PluginCapabilities::KEYBINDINGS
                | PluginCapabilities::QUICK_CONNECT
                | PluginCapabilities::STATUS_BAR_UI
                | PluginCapabilities::ROW_HIGHLIGHTER
                | PluginCapabilities::SESSION_HOOKS
                | PluginCapabilities::SETTINGS_UI
                | PluginCapabilities::SERVICES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.host.attach_i18n(Arc::clone(ctx.i18n()));
        let _ = self.host.load_all();
        ctx.register_service(Arc::new(self.host.clone()))?;
        ctx.register_quick_connect(self.host.quick_connect_provider())?;
        for spec in self.host.command_specs() {
            ctx.register_command(spec)?;
        }
        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_TITLE_CHANGED
                | HookFlags::ON_BELL
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_COMMAND_FINISHED,
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let ids: Vec<PluginId> = self.host.inner.read().slots.keys().cloned().collect();
        for id in ids {
            self.host.unload_plugin(&id);
        }
        Ok(())
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        self.host.dispatch_host_event(event)
    }
}

struct SingleExternalPluginAdapter {
    host: ExternalPluginHost,
    manifest: ValidatedExternalManifest,
}

impl PawshPlugin for SingleExternalPluginAdapter {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: self.manifest.id.clone(),
            name: intern_static_str(&self.manifest.name),
            version: intern_static_str(&self.manifest.version),
            description: intern_static_str(&self.manifest.description),
            author: intern_static_str(&self.manifest.author),
            category: self.manifest.category,
            capabilities: self.manifest.capabilities,
            optional_dependencies: &[],
            enabled_by_default: self.manifest.enabled_by_default,
        }
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        if let Some(contribs) = self.host.contributions_of(&self.manifest.id) {
            if self
                .manifest
                .capabilities
                .contains(PluginCapabilities::COMMANDS)
            {
                for spec in build_command_specs(
                    &self.manifest.id,
                    &contribs.commands,
                    &contribs.keybindings,
                ) {
                    ctx.register_command(spec)?;
                }
            }
            if self
                .manifest
                .capabilities
                .contains(PluginCapabilities::SESSION_HOOKS)
                && !contribs.session_hooks.is_empty()
            {
                ctx.subscribe_hooks(
                    HookFlags::ON_SESSION_OPENED
                        | HookFlags::ON_SESSION_CLOSED
                        | HookFlags::ON_TITLE_CHANGED
                        | HookFlags::ON_BELL
                        | HookFlags::ON_CWD_CHANGED
                        | HookFlags::ON_COMMAND_FINISHED,
                )?;
            }
        }
        Ok(())
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        self.host.dispatch_host_event(event)
    }
}
