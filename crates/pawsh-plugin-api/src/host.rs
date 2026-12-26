use crate::commands::CommandRegistry;
use crate::events::{
    CliFlagSpec, CommandExecutionContext, CommandInterceptDecision, HostAction, HostEvent,
    TerminalLineEvent, TerminalRawChunkEvent,
};
use crate::hooks::{ActiveHookMask, HookFlags};
use crate::lifecycle::{
    DynamicTranslationSpec, PawshPlugin, PluginActivateContext, PluginDeactivateContext,
    PluginError, PluginInitContext, PluginResult,
};
use crate::manifest::{PluginDescriptor, PluginManifest, PluginState};
use crate::services::{
    ObserverInterest, ServiceRegistry, SyncContributorRegistry, TerminalOutputObserverRegistry,
};
use crate::transport::{DesktopSessionProvider, QuickConnectProvider, TransportProvider};
use pawsh_config::PluginsConfig;
use pawsh_core::{I18nRegistry, I18nScopeId, Locale, PluginId, TerminalSize, TranslationBundle};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

struct PluginSlot {
    manifest: PluginManifest,
    plugin: Box<dyn PawshPlugin>,
    state: PluginState,
    fault_reason: Option<String>,
    hooks: HookFlags,
    has_output_observer: bool,
    init_translations: Vec<TranslationBundle>,
    init_translations_registered: bool,
}

struct PendingPluginI18n {
    slot_idx: usize,
    id: PluginId,
    extra_static: Vec<TranslationBundle>,
    dynamic: Vec<DynamicTranslationSpec>,
}

/// Fault-isolated, capability-enforcing host managing all domain plugins and active registries.
///
/// Guarantees **zero runtime overhead** for disabled plugins: deactivating a plugin purges 100%
/// of its transports, quick-connect providers, commands, keybindings, services, translations,
/// and hook bits. Each host owns an isolated [`I18nScopeId`] cleaned up automatically on `Drop`
/// so multi-window plugin teardown never clobbers translations still active in sibling windows.
pub struct PluginHost {
    slots: Vec<PluginSlot>,
    index_by_id: HashMap<PluginId, usize>,
    transports: HashMap<String, (PluginId, Arc<dyn TransportProvider>)>,
    desktop_providers: HashMap<String, (PluginId, Arc<dyn DesktopSessionProvider>)>,
    quick_connect: Vec<(PluginId, Arc<dyn QuickConnectProvider>)>,
    quick_connect_cache: Vec<Arc<dyn QuickConnectProvider>>,
    commands: CommandRegistry,
    hook_mask: ActiveHookMask,
    has_hook_only_line_subscribers: bool,
    cli_flags: Vec<CliFlagSpec>,
    svg_assets: Vec<(&'static str, &'static [u8])>,
    i18n: Arc<I18nRegistry>,
    i18n_scope: I18nScopeId,
    services: Arc<ServiceRegistry>,
    output_observers: Arc<TerminalOutputObserverRegistry>,
    sync_contributors: Arc<SyncContributorRegistry>,
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.i18n.unregister_scope(self.i18n_scope);
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginHost {
    /// Creates a new isolated `PluginHost` with its own [`I18nRegistry`] (populated with Core
    /// bundles) and [`ServiceRegistry`].
    pub fn new() -> Self {
        Self::with_i18n(Arc::new(I18nRegistry::with_core_bundles(Locale::En)))
    }

    /// Creates a `PluginHost` sharing the process-wide [`pawsh_core::global_i18n`] registry.
    pub fn with_global_i18n() -> Self {
        Self::with_i18n(pawsh_core::global_i18n_arc())
    }

    /// Creates a `PluginHost` sharing an existing [`I18nRegistry`] (e.g. `pawsh_core::global_i18n_arc()`).
    pub fn with_i18n(i18n: Arc<I18nRegistry>) -> Self {
        let i18n_scope = i18n.alloc_scope();
        let services = Arc::new(ServiceRegistry::new());
        let output_observers = Arc::new(TerminalOutputObserverRegistry::new());
        let sync_contributors = Arc::new(SyncContributorRegistry::new());
        services.register_core(Arc::clone(&output_observers));
        services.register_core(Arc::clone(&sync_contributors));
        Self {
            slots: Vec::new(),
            index_by_id: HashMap::new(),
            transports: HashMap::new(),
            desktop_providers: HashMap::new(),
            quick_connect: Vec::new(),
            quick_connect_cache: Vec::new(),
            commands: CommandRegistry::new(),
            hook_mask: ActiveHookMask::new(),
            has_hook_only_line_subscribers: false,
            cli_flags: Vec::new(),
            svg_assets: Vec::new(),
            i18n,
            i18n_scope,
            services,
            output_observers,
            sync_contributors,
        }
    }

    /// Registers a plugin and invokes its one-time [`PawshPlugin::init`] hook inside fault isolation.
    pub fn register(&mut self, plugin: Box<dyn PawshPlugin>) -> PluginResult<PluginId> {
        let (id, slot_idx_for_i18n) = self.register_slot_staged(plugin)?;
        if let Some(idx) = slot_idx_for_i18n {
            let slot = &self.slots[idx];
            self.i18n.register_scoped_bundles(
                self.i18n_scope,
                &slot.manifest.id,
                &slot.init_translations,
            );
        }
        Ok(id)
    }

    /// Registers a batch of plugins inside fault isolation and commits all static `init` i18n
    /// bundles in a **single** [`I18nRegistry::batch`] transaction (1 rebuild instead of N).
    ///
    /// Duplicate IDs yield `Err(PluginError::AlreadyRegistered(_))` in the returned vector
    /// without aborting subsequent plugins in the batch.
    pub fn register_batch(
        &mut self,
        plugins: impl IntoIterator<Item = Box<dyn PawshPlugin>>,
    ) -> Vec<PluginResult<PluginId>> {
        let iter = plugins.into_iter();
        let (lower, _) = iter.size_hint();
        let mut results = Vec::with_capacity(lower);
        let mut i18n_slots = Vec::with_capacity(lower);

        for plugin in iter {
            match self.register_slot_staged(plugin) {
                Ok((id, slot_idx)) => {
                    if let Some(idx) = slot_idx {
                        i18n_slots.push(idx);
                    }
                    results.push(Ok(id));
                }
                Err(err) => results.push(Err(err)),
            }
        }

        if !i18n_slots.is_empty() {
            let scope = self.i18n_scope;
            let slots = &self.slots;
            self.i18n.batch(|tx| {
                for idx in i18n_slots {
                    let slot = &slots[idx];
                    tx.register_scoped_bundles(scope, &slot.manifest.id, &slot.init_translations);
                }
            });
        }

        results
    }

    fn register_slot_staged(
        &mut self,
        mut plugin: Box<dyn PawshPlugin>,
    ) -> PluginResult<(PluginId, Option<usize>)> {
        let manifest = plugin.manifest();
        let id = manifest.id.clone();
        if self.index_by_id.contains_key(&id) {
            return Err(PluginError::AlreadyRegistered(id));
        }

        let mut init_translations = Vec::new();
        let mut init_ctx = PluginInitContext::new(
            id.clone(),
            manifest.capabilities,
            &mut self.cli_flags,
            &mut self.svg_assets,
            &mut init_translations,
        );
        let init_outcome = catch_unwind(AssertUnwindSafe(|| {
            let _panic_scope = pawsh_core::enter_isolated_panic_scope();
            plugin.init(&mut init_ctx)
        }));

        let (state, fault_reason, has_i18n) = match init_outcome {
            Ok(Ok(())) => (PluginState::Inactive, None, !init_translations.is_empty()),
            Ok(Err(err)) => {
                init_translations.clear();
                tracing::error!(plugin = %id, %err, "plugin init failed");
                (PluginState::Faulted, Some(err.to_string()), false)
            }
            Err(payload) => {
                init_translations.clear();
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(plugin = %id, panic = %panic_msg, "plugin panicked during init");
                (
                    PluginState::Faulted,
                    Some(format!("panic during plugin init: {panic_msg}")),
                    false,
                )
            }
        };

        let idx = self.slots.len();
        self.index_by_id.insert(id.clone(), idx);
        self.slots.push(PluginSlot {
            manifest,
            plugin,
            state,
            fault_reason,
            hooks: HookFlags::empty(),
            has_output_observer: false,
            init_translations,
            init_translations_registered: has_i18n,
        });
        Ok((id, has_i18n.then_some(idx)))
    }

    /// Activates every enabled plugin in soft-dependency order (`optional_dependencies` first),
    /// batching any activation-time i18n updates and rebuilding host caches **once** at the end.
    pub fn activate_configured(&mut self, config: &PluginsConfig, config_root: &Path) {
        let started = std::time::Instant::now();
        let order = self.activation_order();
        let mut pending_i18n = Vec::new();
        let mut faulted = 0usize;
        for id in order {
            let Some(&idx) = self.index_by_id.get(&id) else {
                continue;
            };
            let default_enabled = self.slots[idx].manifest.enabled_by_default;
            if config.is_enabled(id.as_str(), default_enabled)
                && let Err(err) = self.activate_plugin_inner(
                    &id,
                    config,
                    config_root,
                    false,
                    Some(&mut pending_i18n),
                )
            {
                faulted += 1;
                tracing::warn!(plugin = %id, %err, "skipping faulted plugin during startup");
            }
        }
        self.commit_pending_i18n(pending_i18n);
        self.rebuild_caches();
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            active = self.active_count(),
            total = self.total_count(),
            faulted,
            elapsed_ms,
            "plugins activated"
        );
    }

    /// Activates a single registered plugin with capability enforcement and panic isolation.
    pub fn activate_plugin(
        &mut self,
        id: &PluginId,
        config: &PluginsConfig,
        config_root: &Path,
    ) -> PluginResult<()> {
        self.activate_plugin_inner(id, config, config_root, true, None)
    }

    fn activate_plugin_inner(
        &mut self,
        id: &PluginId,
        config: &PluginsConfig,
        config_root: &Path,
        rebuild_now: bool,
        pending_i18n: Option<&mut Vec<PendingPluginI18n>>,
    ) -> PluginResult<()> {
        let &idx = self
            .index_by_id
            .get(id)
            .ok_or_else(|| PluginError::NotFound(id.clone()))?;

        if self.slots[idx].state == PluginState::Active {
            return Ok(());
        }

        let capabilities = self.slots[idx].manifest.capabilities;
        let raw_cfg = config.raw_settings(id.as_str());
        let mut act_ctx = PluginActivateContext::new(
            id.clone(),
            capabilities,
            raw_cfg,
            config_root,
            &self.services,
            &self.i18n,
            self.i18n_scope,
        );

        let result = catch_unwind(AssertUnwindSafe(|| {
            let _panic_scope = pawsh_core::enter_isolated_panic_scope();
            self.slots[idx].plugin.activate(&mut act_ctx)
        }));

        match result {
            Ok(Ok(())) => {
                for provider in act_ctx.transports {
                    self.transports
                        .insert(provider.scheme().to_string(), (id.clone(), provider));
                }
                for desktop in act_ctx.desktop_providers {
                    self.desktop_providers
                        .insert(desktop.scheme().to_string(), (id.clone(), desktop));
                }
                for qc in act_ctx.quick_connect {
                    self.quick_connect.push((id.clone(), qc));
                }
                for cmd in act_ctx.commands {
                    self.commands.register(cmd);
                }
                for (type_id, service) in act_ctx.registered_services {
                    self.services.register_raw(type_id, id.clone(), service);
                }
                let has_observer = !act_ctx.output_observers.is_empty();
                for observer in act_ctx.output_observers {
                    self.output_observers.register(id.clone(), observer);
                }
                for contributor in act_ctx.sync_contributors {
                    self.sync_contributors.register(id.clone(), contributor);
                }

                // Skip redundant i18n rebuilds during startup when `init_translations` were
                // already registered and `activate()` contributed no additional bundles.
                let has_init_i18n = !self.slots[idx].init_translations.is_empty();
                let need_restore_init =
                    has_init_i18n && !self.slots[idx].init_translations_registered;
                let has_act_static = !act_ctx.translations.is_empty();
                let has_act_dynamic = !act_ctx.dynamic_translations.is_empty();
                if need_restore_init || has_act_static || has_act_dynamic {
                    self.slots[idx].init_translations_registered = true;
                    let item = PendingPluginI18n {
                        slot_idx: idx,
                        id: id.clone(),
                        extra_static: act_ctx.translations,
                        dynamic: act_ctx.dynamic_translations,
                    };
                    if let Some(batch) = pending_i18n {
                        batch.push(item);
                    } else {
                        self.commit_pending_i18n(vec![item]);
                    }
                }

                self.slots[idx].hooks = act_ctx.hooks;
                self.slots[idx].has_output_observer = has_observer;
                self.slots[idx].state = PluginState::Active;
                self.slots[idx].fault_reason = None;
                if rebuild_now {
                    self.rebuild_caches();
                    tracing::info!(plugin = %id, "plugin activated");
                }
                Ok(())
            }
            Ok(Err(err)) => {
                tracing::error!(plugin = %id, %err, "plugin activation failed");
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
                self.purge_plugin_contributions_inner(id, rebuild_now);
                Err(err)
            }
            Err(payload) => {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(plugin = %id, panic = %panic_msg, "plugin panicked during activate");
                let err = PluginError::Panicked {
                    plugin_id: id.clone(),
                    phase: "activate",
                };
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(format!("{err}: {panic_msg}"));
                self.purge_plugin_contributions_inner(id, rebuild_now);
                Err(err)
            }
        }
    }

    fn commit_pending_i18n(&self, pending: Vec<PendingPluginI18n>) {
        if pending.is_empty() {
            return;
        }
        let scope = self.i18n_scope;
        let slots = &self.slots;
        self.i18n.batch(|tx| {
            for item in pending {
                tx.unregister_scoped_owner(scope, &item.id);
                let init_bundles = &slots[item.slot_idx].init_translations;
                if !init_bundles.is_empty() {
                    tx.register_scoped_bundles(scope, &item.id, init_bundles);
                }
                if !item.extra_static.is_empty() {
                    tx.register_scoped_bundles(scope, &item.id, &item.extra_static);
                }
                for dyn_spec in item.dynamic {
                    if let Err(err) = tx.register_scoped_dynamic_bundle(
                        scope,
                        &item.id,
                        dyn_spec.locale,
                        &dyn_spec.namespace,
                        dyn_spec.entries,
                    ) {
                        tracing::warn!(
                            plugin = %item.id,
                            %err,
                            "ignoring invalid dynamic translation bundle during activation"
                        );
                    }
                }
            }
        });
    }

    /// Deactivates a plugin and purges 100% of its transports, commands, quick-connect providers,
    /// and hook subscriptions so disabled plugins incur zero runtime overhead.
    pub fn deactivate_plugin(&mut self, id: &PluginId) -> PluginResult<()> {
        let &idx = self
            .index_by_id
            .get(id)
            .ok_or_else(|| PluginError::NotFound(id.clone()))?;

        if self.slots[idx].state != PluginState::Active {
            self.purge_plugin_contributions(id);
            if self.slots[idx].state != PluginState::Faulted {
                self.slots[idx].state = PluginState::Inactive;
            }
            return Ok(());
        }

        let mut deact_ctx = PluginDeactivateContext {
            plugin_id: id.clone(),
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _panic_scope = pawsh_core::enter_isolated_panic_scope();
            self.slots[idx].plugin.deactivate(&mut deact_ctx)
        }));

        self.slots[idx].hooks = HookFlags::empty();
        self.purge_plugin_contributions(id);

        match result {
            Ok(Ok(())) => {
                tracing::info!(plugin = %id, "plugin deactivated");
                self.slots[idx].state = PluginState::Inactive;
                self.slots[idx].fault_reason = None;
                Ok(())
            }
            Ok(Err(err)) => {
                tracing::error!(plugin = %id, %err, "plugin deactivation failed");
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
                Err(err)
            }
            Err(payload) => {
                let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                tracing::error!(plugin = %id, panic = %panic_msg, "plugin panicked during deactivate");
                let err = PluginError::Panicked {
                    plugin_id: id.clone(),
                    phase: "deactivate",
                };
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(format!("{err}: {panic_msg}"));
                Err(err)
            }
        }
    }

    /// Deactivates every currently active plugin (entering pure Core-only mode).
    pub fn deactivate_all(&mut self) {
        let active_ids: Vec<PluginId> = self
            .slots
            .iter()
            .rev()
            .filter(|s| s.state == PluginState::Active)
            .map(|s| s.manifest.id.clone())
            .collect();
        for id in active_ids {
            let _ = self.deactivate_plugin(&id);
        }
    }

    /// Deactivates all active plugins and runs [`PawshPlugin::shutdown`] on every slot.
    pub fn shutdown_all(&mut self) {
        self.deactivate_all();
        for slot in self.slots.iter_mut().rev() {
            match catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                slot.plugin.shutdown()
            })) {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    tracing::error!(
                        plugin = %slot.manifest.id,
                        %err,
                        "plugin shutdown failed"
                    );
                }
                Err(payload) => {
                    let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                    tracing::error!(
                        plugin = %slot.manifest.id,
                        panic = %panic_msg,
                        "plugin panicked during shutdown"
                    );
                }
            }
        }
    }

    /// Forwards a config update to a specific plugin if present.
    pub fn notify_config_changed(&mut self, id: &PluginId, value: &toml::Value) {
        if let Some(&idx) = self.index_by_id.get(id)
            && let Err(payload) = catch_unwind(AssertUnwindSafe(|| {
                let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                self.slots[idx].plugin.on_config_changed(value);
            }))
        {
            let panic_msg = pawsh_core::extract_panic_payload(&*payload);
            tracing::error!(
                plugin = %id,
                panic = %panic_msg,
                "plugin panicked during on_config_changed"
            );
        }
    }

    /// Dispatches a non-hot-path [`HostEvent`] ONLY to active plugins subscribed to its [`HookFlags`].
    pub fn dispatch_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        let Some(flag) = event_hook_flag(event) else {
            return Vec::new();
        };
        if !self.hook_mask.is_active(flag) {
            return Vec::new();
        }
        let mut actions = Vec::new();
        for slot in &mut self.slots {
            if slot.state == PluginState::Active && slot.hooks.contains(flag) {
                match catch_unwind(AssertUnwindSafe(|| {
                    let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                    slot.plugin.on_host_event(event)
                })) {
                    Ok(mut emitted) => actions.append(&mut emitted),
                    Err(payload) => {
                        let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                        tracing::error!(
                            plugin = %slot.manifest.id,
                            panic = %panic_msg,
                            "plugin panicked during on_host_event"
                        );
                    }
                }
            }
        }
        actions
    }

    /// Evaluates synchronous pre-execution command guards across all active plugins subscribed
    /// to [`HookFlags::ON_COMMAND_INTERCEPT`], returning the strictest [`CommandInterceptDecision`].
    ///
    /// Zero-cost lock-free fast path when no active plugin subscribes to `ON_COMMAND_INTERCEPT`.
    pub fn evaluate_command_intercept(
        &self,
        ctx: &CommandExecutionContext,
    ) -> CommandInterceptDecision {
        if !self.hook_mask.is_active(HookFlags::ON_COMMAND_INTERCEPT) {
            return CommandInterceptDecision::Allow;
        }
        let mut combined = CommandInterceptDecision::Allow;
        for slot in &self.slots {
            if slot.state == PluginState::Active
                && slot.hooks.contains(HookFlags::ON_COMMAND_INTERCEPT)
            {
                match catch_unwind(AssertUnwindSafe(|| {
                    let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                    slot.plugin.before_command_execute(ctx)
                })) {
                    Ok(decision) => {
                        combined = combined.merge_strictest(decision);
                    }
                    Err(payload) => {
                        let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                        tracing::error!(
                            plugin = %slot.manifest.id,
                            panic = %panic_msg,
                            "plugin panicked during before_command_execute"
                        );
                    }
                }
            }
        }
        combined
    }

    /// Dispatches a bounded completed terminal line event to active [`TerminalOutputObserver`]s
    /// interested in [`ObserverInterest::LINE`], plus any active plugin explicitly subscribed to
    /// [`HookFlags::ON_LINE_OUTPUT`] *without* an output observer (avoiding cloning
    /// [`TerminalLineEvent`] and double-dispatching observer plugins).
    pub fn dispatch_line_output(&mut self, event: &TerminalLineEvent) -> Vec<HostAction> {
        let mut actions = if self.output_observers.has_interest(ObserverInterest::LINE) {
            self.output_observers.notify_line_output(event)
        } else {
            Vec::new()
        };
        if self.has_hook_only_line_subscribers {
            let host_ev = HostEvent::TerminalLineOutput(event.clone());
            for slot in &mut self.slots {
                if slot.state == PluginState::Active
                    && !slot.has_output_observer
                    && slot.hooks.contains(HookFlags::ON_LINE_OUTPUT)
                {
                    match catch_unwind(AssertUnwindSafe(|| {
                        let _panic_scope = pawsh_core::enter_isolated_panic_scope();
                        slot.plugin.on_host_event(&host_ev)
                    })) {
                        Ok(mut emitted) => actions.append(&mut emitted),
                        Err(payload) => {
                            let panic_msg = pawsh_core::extract_panic_payload(&*payload);
                            tracing::error!(
                                plugin = %slot.manifest.id,
                                panic = %panic_msg,
                                "plugin panicked during on_host_event"
                            );
                        }
                    }
                }
            }
        }
        actions
    }

    /// Returns `true` when at least one observer wants [`ObserverInterest::LINE`] or a
    /// non-observer plugin explicitly subscribes to [`HookFlags::ON_LINE_OUTPUT`].
    #[inline]
    pub fn wants_line_output(&self) -> bool {
        self.output_observers.has_interest(ObserverInterest::LINE)
            || self.has_hook_only_line_subscribers
    }

    /// Dispatches a bounded raw terminal I/O chunk to active [`TerminalOutputObserver`]s
    /// interested in the chunk's direction (`RAW_OUTPUT` / `RAW_INPUT`).
    pub fn dispatch_raw_chunk(&self, event: &TerminalRawChunkEvent) {
        self.output_observers.notify_raw_chunk(event);
    }

    /// Dispatches a bounded raw terminal input chunk to active [`TerminalOutputObserver`]s
    /// interested in [`ObserverInterest::RAW_INPUT`].
    pub fn dispatch_raw_input(&self, event: &TerminalRawChunkEvent) {
        self.output_observers.notify_raw_input(event);
    }

    /// Notifies active [`TerminalOutputObserver`]s of a session grid resize.
    pub fn dispatch_output_observer_resize(
        &self,
        session_id: pawsh_core::SessionId,
        size: TerminalSize,
    ) {
        self.output_observers
            .notify_session_resize(session_id, size);
    }

    pub fn is_active(&self, id: &PluginId) -> bool {
        self.index_by_id
            .get(id)
            .is_some_and(|&idx| self.slots[idx].state == PluginState::Active)
    }

    pub fn state_of(&self, id: &PluginId) -> Option<PluginState> {
        self.index_by_id.get(id).map(|&idx| self.slots[idx].state)
    }

    pub fn active_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.state == PluginState::Active)
            .count()
    }

    pub fn total_count(&self) -> usize {
        self.slots.len()
    }

    /// Returns ordered descriptors of all registered plugins for the Preferences -> Plugins UI.
    pub fn descriptors(&self, config: &PluginsConfig) -> Vec<PluginDescriptor> {
        self.slots
            .iter()
            .map(|slot| PluginDescriptor {
                manifest: slot.manifest.clone(),
                state: slot.state,
                enabled: config
                    .is_enabled(slot.manifest.id.as_str(), slot.manifest.enabled_by_default),
                fault_reason: slot.fault_reason.clone(),
            })
            .collect()
    }

    pub fn transport_provider(&self, scheme: &str) -> Option<Arc<dyn TransportProvider>> {
        self.transports.get(scheme).map(|(_, p)| Arc::clone(p))
    }

    pub fn desktop_provider(&self, scheme: &str) -> Option<Arc<dyn DesktopSessionProvider>> {
        self.desktop_providers
            .get(scheme)
            .map(|(_, p)| Arc::clone(p))
    }

    pub fn quick_connect_providers(&self) -> &[Arc<dyn QuickConnectProvider>] {
        &self.quick_connect_cache
    }

    pub fn commands(&self) -> &CommandRegistry {
        &self.commands
    }

    pub fn commands_mut(&mut self) -> &mut CommandRegistry {
        &mut self.commands
    }

    pub fn hook_mask(&self) -> &ActiveHookMask {
        &self.hook_mask
    }

    pub fn cli_flags(&self) -> &[CliFlagSpec] {
        &self.cli_flags
    }

    pub fn svg_assets(&self) -> &[(&'static str, &'static [u8])] {
        &self.svg_assets
    }

    /// Returns the shared lock-free [`I18nRegistry`] backing Core and all registered plugins.
    pub fn i18n(&self) -> &Arc<I18nRegistry> {
        &self.i18n
    }

    /// Returns this host's isolated [`I18nScopeId`].
    pub const fn i18n_scope(&self) -> I18nScopeId {
        self.i18n_scope
    }

    /// Returns the shared cross-plugin [`ServiceRegistry`] managed by this host.
    pub fn services(&self) -> &Arc<ServiceRegistry> {
        &self.services
    }

    /// Returns the shared [`TerminalOutputObserverRegistry`] managed by this host.
    pub fn output_observers(&self) -> &Arc<TerminalOutputObserverRegistry> {
        &self.output_observers
    }

    /// Returns the shared [`SyncContributorRegistry`] managed by this host.
    pub fn sync_contributors(&self) -> &Arc<SyncContributorRegistry> {
        &self.sync_contributors
    }

    fn purge_plugin_contributions(&mut self, id: &PluginId) {
        self.purge_plugin_contributions_inner(id, true);
    }

    fn purge_plugin_contributions_inner(&mut self, id: &PluginId, rebuild_now: bool) {
        self.transports.retain(|_, (owner, _)| owner != id);
        self.desktop_providers.retain(|_, (owner, _)| owner != id);
        self.quick_connect.retain(|(owner, _)| owner != id);
        self.commands.unregister_plugin(id);
        self.services.unregister_owner(id);
        self.output_observers.unregister_owner(id);
        self.sync_contributors.unregister_owner(id);
        self.i18n.unregister_scoped_owner(self.i18n_scope, id);
        if let Some(&idx) = self.index_by_id.get(id) {
            self.slots[idx].init_translations_registered = false;
            self.slots[idx].has_output_observer = false;
        }
        if rebuild_now {
            self.rebuild_caches();
        }
    }

    fn rebuild_caches(&mut self) {
        let mut combined_hooks = HookFlags::empty();
        let mut has_hook_only_line = false;
        for slot in &self.slots {
            if slot.state == PluginState::Active {
                combined_hooks |= slot.hooks;
                if !slot.has_output_observer && slot.hooks.contains(HookFlags::ON_LINE_OUTPUT) {
                    has_hook_only_line = true;
                }
            }
        }
        self.hook_mask.store(combined_hooks);
        self.has_hook_only_line_subscribers = has_hook_only_line;

        self.quick_connect_cache.clear();
        self.quick_connect_cache
            .extend(self.quick_connect.iter().map(|(_, p)| Arc::clone(p)));
    }

    fn activation_order(&self) -> Vec<PluginId> {
        let mut visited = HashSet::with_capacity(self.slots.len());
        let mut visiting = HashSet::with_capacity(self.slots.len());
        let mut out = Vec::with_capacity(self.slots.len());

        for slot in &self.slots {
            self.dfs_order(&slot.manifest.id, &mut visited, &mut visiting, &mut out);
        }
        out
    }

    fn dfs_order(
        &self,
        id: &PluginId,
        visited: &mut HashSet<PluginId>,
        visiting: &mut HashSet<PluginId>,
        out: &mut Vec<PluginId>,
    ) {
        if visited.contains(id) || visiting.contains(id) {
            return;
        }
        let Some(&idx) = self.index_by_id.get(id) else {
            return;
        };
        visiting.insert(id.clone());
        for &dep in self.slots[idx].manifest.optional_dependencies {
            let dep_id = PluginId::from(dep);
            if self.index_by_id.contains_key(&dep_id) {
                self.dfs_order(&dep_id, visited, visiting, out);
            }
        }
        visiting.remove(id);
        visited.insert(id.clone());
        out.push(id.clone());
    }
}

fn event_hook_flag(event: &HostEvent) -> Option<HookFlags> {
    match event {
        HostEvent::SessionOpened { .. } => Some(HookFlags::ON_SESSION_OPENED),
        HostEvent::SessionClosed { .. } => Some(HookFlags::ON_SESSION_CLOSED),
        HostEvent::SessionStateChanged { .. } => Some(HookFlags::ON_STATE_CHANGED),
        HostEvent::SessionTitleChanged { .. } => Some(HookFlags::ON_TITLE_CHANGED),
        HostEvent::SessionResized { .. } => Some(HookFlags::ON_RESIZE),
        HostEvent::SessionBell { .. } => Some(HookFlags::ON_BELL),
        HostEvent::SessionTransportEvent(_) => Some(HookFlags::ON_TRANSPORT_INTERACTION),
        HostEvent::ActiveTabChanged(_) => Some(HookFlags::ON_ACTIVE_TAB_CHANGED),
        HostEvent::ActivePaneChanged(_) => Some(HookFlags::ON_ACTIVE_PANE_CHANGED),
        HostEvent::TabOpened { .. } | HostEvent::TabClosed { .. } => {
            Some(HookFlags::ON_TAB_LIFECYCLE)
        }
        HostEvent::SessionBackgroundActivity { .. } => Some(HookFlags::ON_OUTPUT_BURST),
        HostEvent::CommandFinished { .. } => Some(HookFlags::ON_COMMAND_FINISHED),
        HostEvent::AppearanceChanged => Some(HookFlags::ON_APPEARANCE_CHANGED),
        HostEvent::TerminalConfigChanged => Some(HookFlags::ON_TERMINAL_CONFIG),
        HostEvent::LocaleChanged(_) => Some(HookFlags::ON_LOCALE_CHANGED),
        HostEvent::SystemAppearanceChanged { .. }
        | HostEvent::SystemAccentChanged { .. }
        | HostEvent::SystemHighContrastChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_APPEARANCE_CHANGED)
        }
        HostEvent::CwdChanged { .. } | HostEvent::SessionCwdUpdated(_) => {
            Some(HookFlags::ON_CWD_CHANGED)
        }
        HostEvent::CommandBlockUpdated { .. } | HostEvent::SessionRunningCommandChanged { .. } => {
            Some(HookFlags::ON_COMMAND_BLOCK)
        }
        HostEvent::ExternalFilesHover { .. } | HostEvent::ExternalFilesDropped { .. } => {
            Some(HookFlags::ON_FILE_DROP)
        }
        HostEvent::SystemWake | HostEvent::NetworkChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_POWER_NET)
        }
        HostEvent::TerminalInputActivity { .. } => Some(HookFlags::ON_INTELLISENSE),
        HostEvent::ConfigSaved { .. } => Some(HookFlags::ON_CONFIG_SAVED),
        HostEvent::TerminalProgressChanged { .. } => Some(HookFlags::ON_TERMINAL_PROGRESS),
        HostEvent::TerminalNotification { .. } => Some(HookFlags::ON_TERMINAL_NOTIFICATION),
        HostEvent::TerminalLineOutput(_) => Some(HookFlags::ON_LINE_OUTPUT),
        HostEvent::ConfigReloadedExternally { .. } | HostEvent::ThemesChangedExternally { .. } => {
            Some(HookFlags::ON_CONFIG_RELOADED)
        }
        HostEvent::PluginEnabled(_) | HostEvent::PluginDisabled(_) | HostEvent::CliFlag { .. } => {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandId, CommandSpec, KeybindingSpec};
    use crate::manifest::{PluginCapabilities, PluginCategory};
    use std::path::PathBuf;

    struct DemoPlugin {
        id: &'static str,
        caps: PluginCapabilities,
        panic_on_activate: bool,
    }

    impl PawshPlugin for DemoPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest {
                id: PluginId::from(self.id),
                name: "Demo",
                version: "0.1.0",
                description: "Test plugin",
                author: "Pawsh",
                category: PluginCategory::Utility,
                capabilities: self.caps,
                optional_dependencies: &[],
                enabled_by_default: true,
            }
        }

        #[expect(
            clippy::panic_in_result_fn,
            reason = "test fixture intentionally panics to verify plugin panic isolation"
        )]
        fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
            assert!(!self.panic_on_activate, "boom");
            ctx.register_command(
                CommandSpec::new("demo.ping", self.id, "Ping")
                    .with_keybinding(KeybindingSpec::new("cmd-p", "ctrl-shift-p")),
            )?;
            ctx.subscribe_hooks(HookFlags::ON_BELL)?;
            Ok(())
        }
    }

    #[test]
    fn activate_deactivate_purges_all_contributions_and_zeros_hook_mask() {
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(DemoPlugin {
                id: "test.demo",
                caps: PluginCapabilities::COMMANDS
                    | PluginCapabilities::KEYBINDINGS
                    | PluginCapabilities::SESSION_HOOKS,
                panic_on_activate: false,
            }))
            .unwrap();

        let cfg = PluginsConfig::default();
        host.activate_configured(&cfg, &PathBuf::from("/tmp"));
        assert!(host.is_active(&id));
        assert!(host.commands().get(&CommandId::from("demo.ping")).is_some());
        assert!(host.hook_mask().is_active(HookFlags::ON_BELL));

        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.commands().get(&CommandId::from("demo.ping")).is_none());
        assert!(host.hook_mask().is_empty());
    }

    #[test]
    fn capability_denial_and_panic_isolation_do_not_crash_host() {
        let mut host = PluginHost::new();
        // Missing KEYBINDINGS capability -> CapabilityDenied
        let denied_id = host
            .register(Box::new(DemoPlugin {
                id: "test.denied",
                caps: PluginCapabilities::COMMANDS,
                panic_on_activate: false,
            }))
            .unwrap();
        let panic_id = host
            .register(Box::new(DemoPlugin {
                id: "test.panic",
                caps: PluginCapabilities::COMMANDS | PluginCapabilities::KEYBINDINGS,
                panic_on_activate: true,
            }))
            .unwrap();

        let cfg = PluginsConfig::default();
        assert!(matches!(
            host.activate_plugin(&denied_id, &cfg, &PathBuf::from("/tmp")),
            Err(PluginError::CapabilityDenied { .. })
        ));
        assert_eq!(host.state_of(&denied_id), Some(PluginState::Faulted));

        assert!(matches!(
            host.activate_plugin(&panic_id, &cfg, &PathBuf::from("/tmp")),
            Err(PluginError::Panicked { .. })
        ));
        assert_eq!(host.state_of(&panic_id), Some(PluginState::Faulted));
        assert!(host.hook_mask().is_empty());
    }

    #[derive(Debug, PartialEq, Eq)]
    struct SampleService(u32);

    const SERVICE_BUNDLES: &[TranslationBundle] = &[
        TranslationBundle::new("sample", Locale::En, &[("title", "Sample Panel")]),
        TranslationBundle::new("sample", Locale::ZhCn, &[("title", "示例面板")]),
    ];

    struct ServiceAndI18nPlugin {
        id: &'static str,
        caps: PluginCapabilities,
        seen_events: Arc<parking_lot::Mutex<Vec<String>>>,
    }

    impl PawshPlugin for ServiceAndI18nPlugin {
        fn manifest(&self) -> PluginManifest {
            PluginManifest {
                id: PluginId::from(self.id),
                name: "Service & i18n",
                version: "0.1.0",
                description: "Tests services, translations, logger, and new hooks",
                author: "Pawsh",
                category: PluginCategory::Utility,
                capabilities: self.caps,
                optional_dependencies: &[],
                enabled_by_default: true,
            }
        }

        #[expect(
            clippy::panic_in_result_fn,
            reason = "test fixture verifies host context invariants during init callback"
        )]
        fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
            ctx.register_translations(SERVICE_BUNDLES);
            assert_eq!(ctx.logger().plugin_id(), self.id);
            Ok(())
        }

        #[expect(
            clippy::panic_in_result_fn,
            reason = "test fixture verifies host context invariants during activate callback"
        )]
        fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
            assert_eq!(ctx.logger().plugin_id(), self.id);
            ctx.register_service(Arc::new(SampleService(42)))?;
            assert!(ctx.services().get::<String>().is_some());
            if self.caps.contains(PluginCapabilities::SESSION_HOOKS) {
                ctx.subscribe_hooks(
                    HookFlags::ON_LOCALE_CHANGED
                        | HookFlags::ON_SYSTEM_POWER_NET
                        | HookFlags::ON_CWD_CHANGED,
                )?;
            }
            Ok(())
        }

        fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
            match event {
                HostEvent::LocaleChanged(loc) => {
                    self.seen_events.lock().push(format!("locale:{loc}"));
                }
                HostEvent::SystemWake => {
                    self.seen_events.lock().push("wake".to_string());
                }
                HostEvent::CwdChanged { cwd, .. } => {
                    self.seen_events.lock().push(format!("cwd:{cwd}"));
                }
                _ => {}
            }
            Vec::new()
        }
    }

    #[test]
    fn services_and_translations_auto_purge_on_deactivate_and_restore_on_reactivate() {
        let mut host = PluginHost::new();
        host.services().register_core(Arc::new("core".to_string()));
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));

        let id = host
            .register(Box::new(ServiceAndI18nPlugin {
                id: "test.service_i18n",
                caps: PluginCapabilities::SERVICES | PluginCapabilities::SESSION_HOOKS,
                seen_events: Arc::clone(&seen),
            }))
            .unwrap();

        // init_translations registered right after init
        assert_eq!(host.i18n().t("sample.title"), "Sample Panel");

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert_eq!(host.services().get::<SampleService>().unwrap().0, 42);
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("sample.title"), "示例面板");

        // Dispatch subscribed & unsubscribed new HostEvents
        host.dispatch_host_event(&HostEvent::LocaleChanged(Locale::ZhCn));
        host.dispatch_host_event(&HostEvent::SystemWake);
        host.dispatch_host_event(&HostEvent::CwdChanged {
            session_id: pawsh_core::SessionId::new(),
            cwd: "/srv/prod".to_string(),
        });
        host.dispatch_host_event(&HostEvent::SystemAppearanceChanged {
            tone: pawsh_core::ThemeTone::Light,
        });
        assert_eq!(
            *seen.lock(),
            vec![
                "locale:zh-CN".to_string(),
                "wake".to_string(),
                "cwd:/srv/prod".to_string()
            ]
        );

        // Deactivate purges plugin service & plugin translations while preserving Core
        host.deactivate_plugin(&id).unwrap();
        assert!(host.services().get::<SampleService>().is_none());
        assert_eq!(host.services().get::<String>().unwrap().as_str(), "core");
        assert_eq!(host.i18n().t("sample.title"), "sample.title");
        assert_eq!(host.i18n().t("core.action.close"), "关闭");

        // Re-activate cleanly restores both init_translations and service
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert_eq!(host.services().get::<SampleService>().unwrap().0, 42);
        assert_eq!(host.i18n().t("sample.title"), "示例面板");
    }

    #[test]
    fn registering_service_without_capability_is_denied() {
        let mut host = PluginHost::new();
        host.services().register_core(Arc::new("core".to_string()));
        let id = host
            .register(Box::new(ServiceAndI18nPlugin {
                id: "test.no_svc_cap",
                caps: PluginCapabilities::empty(),
                seen_events: Arc::new(parking_lot::Mutex::new(Vec::new())),
            }))
            .unwrap();

        let cfg = PluginsConfig::default();
        assert!(matches!(
            host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp")),
            Err(PluginError::CapabilityDenied {
                capability: "SERVICES",
                ..
            })
        ));
        assert!(host.services().get::<SampleService>().is_none());
    }

    #[test]
    fn system_accent_changed_routes_through_system_appearance_hook_flag() {
        struct AppearanceWatcher {
            seen: Arc<parking_lot::Mutex<Vec<Option<pawsh_core::RgbColor>>>>,
        }

        impl PawshPlugin for AppearanceWatcher {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.appearance_watcher"),
                    name: "Appearance Watcher",
                    version: "0.1.0",
                    description: "Verifies SystemAccentChanged hook dispatch",
                    author: "Pawsh",
                    category: PluginCategory::Appearance,
                    capabilities: PluginCapabilities::SESSION_HOOKS,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.subscribe_hooks(HookFlags::ON_SYSTEM_APPEARANCE_CHANGED)?;
                Ok(())
            }

            fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
                if let HostEvent::SystemAccentChanged { accent } = event {
                    self.seen.lock().push(*accent);
                }
                Vec::new()
            }
        }

        let mut host = PluginHost::new();
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let id = host
            .register(Box::new(AppearanceWatcher {
                seen: Arc::clone(&seen),
            }))
            .unwrap();
        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        let blue = pawsh_core::RgbColor::from_u32(0x0078D4);
        host.dispatch_host_event(&HostEvent::SystemAccentChanged { accent: Some(blue) });
        host.dispatch_host_event(&HostEvent::SystemAccentChanged { accent: None });
        assert_eq!(*seen.lock(), vec![Some(blue), None]);

        host.deactivate_plugin(&id).unwrap();
        host.dispatch_host_event(&HostEvent::SystemAccentChanged { accent: Some(blue) });
        assert_eq!(seen.lock().len(), 2);
    }

    #[test]
    fn wave1_events_command_guard_observers_and_sync_contributors_lifecycle() {
        use crate::events::{
            GuardSeverity, NotificationUrgency, SessionCwdUpdate, TerminalNotificationPayload,
            TerminalNotificationSource, TerminalProgressState, TerminalProgressUpdate,
        };
        use crate::services::{SyncContributor, SyncScopeDescriptor, TerminalOutputObserver};

        struct LineObs(Arc<parking_lot::Mutex<Vec<String>>>);
        impl TerminalOutputObserver for LineObs {
            fn on_line_output(&self, event: &TerminalLineEvent) -> Vec<HostAction> {
                self.0.lock().push(event.text.clone());
                Vec::new()
            }
        }

        struct SnippetsSync;
        impl SyncContributor for SnippetsSync {
            fn descriptor(&self) -> SyncScopeDescriptor {
                SyncScopeDescriptor {
                    scope_id: "pawsh.snippets".to_string(),
                    owner: PluginId::new("test.wave1"),
                    label: "Snippets".to_string(),
                    sensitive: false,
                    schema_version: 1,
                }
            }

            fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
                Ok(br#"{"snippets":[]}"#.to_vec())
            }
        }

        struct Wave1TestPlugin {
            log: Arc<parking_lot::Mutex<Vec<String>>>,
            obs_lines: Arc<parking_lot::Mutex<Vec<String>>>,
        }

        impl PawshPlugin for Wave1TestPlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.wave1"),
                    name: "Wave1 Test",
                    version: "0.1.0",
                    description: "Verifies Wave 1 hooks, guard, output observer, sync contributor",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::SESSION_HOOKS
                        | PluginCapabilities::CONFIG_STORAGE,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.subscribe_hooks(
                    HookFlags::ON_TERMINAL_PROGRESS
                        | HookFlags::ON_TERMINAL_NOTIFICATION
                        | HookFlags::ON_CWD_CHANGED
                        | HookFlags::ON_COMMAND_INTERCEPT
                        | HookFlags::ON_CONFIG_RELOADED,
                )?;
                ctx.register_output_observer(Arc::new(LineObs(Arc::clone(&self.obs_lines))))?;
                ctx.register_sync_contributor(Arc::new(SnippetsSync))?;
                Ok(())
            }

            fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
                match event {
                    HostEvent::TerminalProgressChanged { progress, .. } => {
                        self.log.lock().push(format!(
                            "progress:{:?}:{:?}",
                            progress.state, progress.progress
                        ));
                    }
                    HostEvent::TerminalNotification { notification, .. } => {
                        self.log
                            .lock()
                            .push(format!("notify:{}", notification.body));
                    }
                    HostEvent::SessionCwdUpdated(update) => {
                        self.log.lock().push(format!(
                            "cwd:{}:{}",
                            update.hostname.as_deref().unwrap_or("local"),
                            update.cwd
                        ));
                    }
                    HostEvent::ConfigReloadedExternally { revision } => {
                        self.log.lock().push(format!("reload:{revision}"));
                    }
                    HostEvent::ThemesChangedExternally { paths } => {
                        self.log.lock().push(format!("themes:{}", paths.len()));
                    }
                    _ => {}
                }
                Vec::new()
            }

            fn before_command_execute(
                &self,
                ctx: &CommandExecutionContext,
            ) -> CommandInterceptDecision {
                if ctx.env_tag.as_deref() == Some("prod") && ctx.command.contains("rm -rf /") {
                    CommandInterceptDecision::Confirm {
                        rule_id: "prod.rm_rf".to_string(),
                        reason: "Dangerous command in prod".to_string(),
                        matched_pattern: Some("rm -rf /".to_string()),
                        severity: GuardSeverity::Critical,
                        require_typed_confirmation: Some("prod".to_string()),
                    }
                } else {
                    CommandInterceptDecision::Allow
                }
            }
        }

        let mut host = PluginHost::new();
        let log = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let obs_lines = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let id = host
            .register(Box::new(Wave1TestPlugin {
                log: Arc::clone(&log),
                obs_lines: Arc::clone(&obs_lines),
            }))
            .unwrap();

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        // Sync contributor is discoverable via both host accessor and ServiceRegistry.
        assert_eq!(host.sync_contributors().len(), 1);
        assert_eq!(
            host.services()
                .get::<SyncContributorRegistry>()
                .unwrap()
                .list_descriptors()
                .len(),
            1
        );

        let sid = pawsh_core::SessionId::new();
        host.dispatch_host_event(&HostEvent::TerminalProgressChanged {
            session_id: sid,
            pane_id: None,
            tab_id: None,
            progress: TerminalProgressUpdate {
                state: TerminalProgressState::Normal,
                progress: Some(75),
            },
        });
        host.dispatch_host_event(&HostEvent::TerminalNotification {
            session_id: sid,
            pane_id: None,
            tab_id: None,
            window_id: Some(1),
            window_focused: false,
            pane_focused: false,
            notification: TerminalNotificationPayload {
                source: TerminalNotificationSource::Osc99,
                title: Some("Build".to_string()),
                body: "Done".to_string(),
                id: Some("n1".to_string()),
                urgency: NotificationUrgency::Normal,
            },
        });
        host.dispatch_host_event(&HostEvent::SessionCwdUpdated(
            SessionCwdUpdate::parse_osc7(sid, None, "file://prod-1/srv/api").unwrap(),
        ));
        host.dispatch_host_event(&HostEvent::ConfigReloadedExternally { revision: 3 });
        host.dispatch_host_event(&HostEvent::ThemesChangedExternally {
            paths: vec![PathBuf::from("themes/custom.toml")],
        });
        host.dispatch_line_output(&TerminalLineEvent::new_bounded(
            sid,
            None,
            1,
            "deployment ready",
            None,
            1000,
        ));

        assert_eq!(
            *log.lock(),
            vec![
                "progress:Normal:Some(75)",
                "notify:Done",
                "cwd:prod-1:/srv/api",
                "reload:3",
                "themes:1",
            ]
        );
        assert_eq!(*obs_lines.lock(), vec!["deployment ready"]);

        // Command interception guard triggers in prod, allows in dev.
        let prod_ctx = CommandExecutionContext {
            session_id: sid,
            pane_id: None,
            command: "rm -rf /var/data".to_string(),
            cwd: Some("/srv/api".to_string()),
            transport_id: "ssh".to_string(),
            session_label: "prod-1".to_string(),
            env_tag: Some("prod".to_string()),
            from_paste: false,
        };
        assert!(
            host.evaluate_command_intercept(&prod_ctx)
                .requires_confirmation()
        );

        let dev_ctx = CommandExecutionContext {
            env_tag: Some("dev".to_string()),
            ..prod_ctx.clone()
        };
        assert!(host.evaluate_command_intercept(&dev_ctx).is_allowed());

        // Deactivation purges observers, sync contributors, and hook bits completely.
        host.deactivate_plugin(&id).unwrap();
        assert!(host.output_observers().is_empty());
        assert!(host.sync_contributors().is_empty());
        assert!(host.hook_mask().is_empty());
        assert!(host.evaluate_command_intercept(&prod_ctx).is_allowed());
    }

    #[test]
    fn command_intercept_isolates_panics_and_enforces_capabilities() {
        use crate::events::GuardSeverity;
        use crate::services::{SyncContributor, SyncScopeDescriptor, TerminalOutputObserver};

        struct NoopObs;
        impl TerminalOutputObserver for NoopObs {}

        struct NoopSync;
        impl SyncContributor for NoopSync {
            fn descriptor(&self) -> SyncScopeDescriptor {
                SyncScopeDescriptor {
                    scope_id: "test.noop".to_string(),
                    owner: PluginId::new("test.no_cap"),
                    label: "Noop".to_string(),
                    sensitive: false,
                    schema_version: 1,
                }
            }

            fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
                Ok(Vec::new())
            }
        }

        struct MissingCapPlugin(bool);
        impl PawshPlugin for MissingCapPlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from(if self.0 {
                        "test.missing_obs_cap"
                    } else {
                        "test.missing_sync_cap"
                    }),
                    name: "Missing Cap",
                    version: "0.1.0",
                    description: "Checks capability enforcement",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::empty(),
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                if self.0 {
                    ctx.register_output_observer(Arc::new(NoopObs))
                } else {
                    ctx.register_sync_contributor(Arc::new(NoopSync))
                }
            }
        }

        struct PanickingGuard;
        impl PawshPlugin for PanickingGuard {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.panic_guard"),
                    name: "Panicking Guard",
                    version: "0.1.0",
                    description: "Panics during command intercept",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::SESSION_HOOKS,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.subscribe_hooks(HookFlags::ON_COMMAND_INTERCEPT)
            }

            fn before_command_execute(
                &self,
                _ctx: &CommandExecutionContext,
            ) -> CommandInterceptDecision {
                panic!("guard crashed")
            }
        }

        struct BlockingGuard;
        impl PawshPlugin for BlockingGuard {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.block_guard"),
                    name: "Blocking Guard",
                    version: "0.1.0",
                    description: "Blocks dd to disk",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::SESSION_HOOKS,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.subscribe_hooks(HookFlags::ON_COMMAND_INTERCEPT)
            }

            fn before_command_execute(
                &self,
                ctx: &CommandExecutionContext,
            ) -> CommandInterceptDecision {
                if ctx.command.contains("dd if=/dev/zero") {
                    CommandInterceptDecision::Block {
                        rule_id: "block.dd".to_string(),
                        reason: "Disk wipe blocked".to_string(),
                        severity: GuardSeverity::Critical,
                    }
                } else {
                    CommandInterceptDecision::Allow
                }
            }
        }

        let mut host = PluginHost::new();
        let cfg = PluginsConfig::default();

        let no_obs = host.register(Box::new(MissingCapPlugin(true))).unwrap();
        assert!(matches!(
            host.activate_plugin(&no_obs, &cfg, &PathBuf::from("/tmp")),
            Err(PluginError::CapabilityDenied {
                capability: "SESSION_HOOKS",
                ..
            })
        ));

        let no_sync = host.register(Box::new(MissingCapPlugin(false))).unwrap();
        assert!(matches!(
            host.activate_plugin(&no_sync, &cfg, &PathBuf::from("/tmp")),
            Err(PluginError::CapabilityDenied {
                capability: "CONFIG_STORAGE",
                ..
            })
        ));

        let p_id = host.register(Box::new(PanickingGuard)).unwrap();
        let b_id = host.register(Box::new(BlockingGuard)).unwrap();
        host.activate_plugin(&p_id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        host.activate_plugin(&b_id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        let ctx = CommandExecutionContext {
            session_id: pawsh_core::SessionId::new(),
            pane_id: None,
            command: "dd if=/dev/zero of=/dev/sda".to_string(),
            cwd: None,
            transport_id: "ssh".to_string(),
            session_label: "prod".to_string(),
            env_tag: Some("prod".to_string()),
            from_paste: false,
        };
        assert!(host.evaluate_command_intercept(&ctx).is_blocked());
    }

    #[test]
    fn register_batch_and_activate_configured_do_single_i18n_rebuild() {
        const B1: &[TranslationBundle] =
            &[TranslationBundle::new("b1", Locale::En, &[("k", "v1")])];
        const B2: &[TranslationBundle] =
            &[TranslationBundle::new("b2", Locale::En, &[("k", "v2")])];
        const B3: &[TranslationBundle] =
            &[TranslationBundle::new("b3", Locale::En, &[("k", "v3")])];

        struct I18nOnlyPlugin {
            id: &'static str,
            bundles: &'static [TranslationBundle],
        }

        impl PawshPlugin for I18nOnlyPlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from(self.id),
                    name: self.id,
                    version: "0.1.0",
                    description: "batch test",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::empty(),
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
                ctx.register_translations(self.bundles);
                Ok(())
            }

            fn activate(&mut self, _ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                Ok(())
            }
        }

        let mut host = PluginHost::new();
        let rev_before = host.i18n().revision();

        let results = host.register_batch(vec![
            Box::new(I18nOnlyPlugin {
                id: "test.b1",
                bundles: B1,
            }) as Box<dyn PawshPlugin>,
            Box::new(I18nOnlyPlugin {
                id: "test.b2",
                bundles: B2,
            }),
            Box::new(I18nOnlyPlugin {
                id: "test.b3",
                bundles: B3,
            }),
        ]);
        assert_eq!(results.len(), 3);
        assert!(results.iter().all(Result::is_ok));
        // Entire 3-plugin batch must bump i18n revision ONCE (1 rebuild, not 3).
        let rev_after_register = host.i18n().revision();
        assert_eq!(rev_after_register, rev_before + 1);
        assert_eq!(host.i18n().t("b1.k"), "v1");
        assert_eq!(host.i18n().t("b2.k"), "v2");
        assert_eq!(host.i18n().t("b3.k"), "v3");

        // Activating all 3 plugins with empty activation translations must cause ZERO i18n rebuilds.
        host.activate_configured(&PluginsConfig::default(), &PathBuf::from("/tmp"));
        assert_eq!(host.i18n().revision(), rev_after_register);
    }

    #[test]
    fn multi_window_hosts_isolate_i18n_scopes_on_deactivate_and_drop() {
        let shared_i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        let mut host_a = PluginHost::with_i18n(Arc::clone(&shared_i18n));
        let mut host_b = PluginHost::with_i18n(Arc::clone(&shared_i18n));
        host_a
            .services()
            .register_core(Arc::new("core".to_string()));
        host_b
            .services()
            .register_core(Arc::new("core".to_string()));

        let id_a = host_a
            .register(Box::new(ServiceAndI18nPlugin {
                id: "test.shared_i18n",
                caps: PluginCapabilities::SERVICES,
                seen_events: Arc::new(parking_lot::Mutex::new(Vec::new())),
            }))
            .unwrap();
        let id_b = host_b
            .register(Box::new(ServiceAndI18nPlugin {
                id: "test.shared_i18n",
                caps: PluginCapabilities::SERVICES,
                seen_events: Arc::new(parking_lot::Mutex::new(Vec::new())),
            }))
            .unwrap();

        let cfg = PluginsConfig::default();
        host_a
            .activate_plugin(&id_a, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        host_b
            .activate_plugin(&id_b, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert_eq!(shared_i18n.t("sample.title"), "Sample Panel");

        // Deactivating and dropping window B's host must NOT clobber window A's translations!
        host_b.deactivate_plugin(&id_b).unwrap();
        assert_eq!(shared_i18n.t("sample.title"), "Sample Panel");
        drop(host_b);
        assert_eq!(shared_i18n.t("sample.title"), "Sample Panel");

        // Dropping window A's host purges the remaining scoped translations cleanly.
        drop(host_a);
        assert_eq!(shared_i18n.t("sample.title"), "sample.title");
    }

    #[test]
    fn dynamic_translations_register_on_activate_and_purge_on_deactivate() {
        struct DynI18nPlugin;
        impl PawshPlugin for DynI18nPlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.dyn_i18n"),
                    name: "Dyn i18n",
                    version: "0.1.0",
                    description: "Registers dynamic translations",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::empty(),
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.register_dynamic_translations(
                    Locale::En,
                    "dynmod",
                    [("hello".to_string(), "Hello Dynamic".to_string())],
                )?;
                ctx.register_dynamic_translations(
                    Locale::ZhCn,
                    "dynmod",
                    [("hello".to_string(), "动态问候".to_string())],
                )?;
                Ok(())
            }
        }

        let mut host = PluginHost::new();
        let id = host.register(Box::new(DynI18nPlugin)).unwrap();
        host.activate_plugin(&id, &PluginsConfig::default(), &PathBuf::from("/tmp"))
            .unwrap();
        assert_eq!(host.i18n().t("dynmod.hello"), "Hello Dynamic");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("dynmod.hello"), "动态问候");

        host.deactivate_plugin(&id).unwrap();
        assert_eq!(host.i18n().t("dynmod.hello"), "dynmod.hello");
    }

    #[test]
    fn dispatch_line_output_does_not_double_dispatch_observer_plugins() {
        use crate::services::TerminalOutputObserver;

        struct CountingObs(Arc<parking_lot::Mutex<usize>>);
        impl TerminalOutputObserver for CountingObs {
            fn on_line_output(&self, _event: &TerminalLineEvent) -> Vec<HostAction> {
                *self.0.lock() += 1;
                Vec::new()
            }
        }

        struct DualPlugin {
            obs_calls: Arc<parking_lot::Mutex<usize>>,
            host_event_calls: Arc<parking_lot::Mutex<usize>>,
        }

        impl PawshPlugin for DualPlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.dual_line"),
                    name: "Dual",
                    version: "0.1.0",
                    description: "Observer + ON_LINE_OUTPUT",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::SESSION_HOOKS,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.register_output_observer(Arc::new(CountingObs(Arc::clone(&self.obs_calls))))?;
                Ok(())
            }

            fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
                if matches!(event, HostEvent::TerminalLineOutput(_)) {
                    *self.host_event_calls.lock() += 1;
                }
                Vec::new()
            }
        }

        struct HookOnlyLinePlugin(Arc<parking_lot::Mutex<usize>>);
        impl PawshPlugin for HookOnlyLinePlugin {
            fn manifest(&self) -> PluginManifest {
                PluginManifest {
                    id: PluginId::from("test.hook_only_line"),
                    name: "HookOnly",
                    version: "0.1.0",
                    description: "Subscribes ON_LINE_OUTPUT directly",
                    author: "Pawsh",
                    category: PluginCategory::Utility,
                    capabilities: PluginCapabilities::SESSION_HOOKS,
                    optional_dependencies: &[],
                    enabled_by_default: true,
                }
            }

            fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
                ctx.subscribe_hooks(HookFlags::ON_LINE_OUTPUT)?;
                Ok(())
            }

            fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
                if matches!(event, HostEvent::TerminalLineOutput(_)) {
                    *self.0.lock() += 1;
                }
                Vec::new()
            }
        }

        let mut host = PluginHost::new();
        let obs_calls = Arc::new(parking_lot::Mutex::new(0));
        let dual_host_calls = Arc::new(parking_lot::Mutex::new(0));
        let hook_only_calls = Arc::new(parking_lot::Mutex::new(0));

        let dual_id = host
            .register(Box::new(DualPlugin {
                obs_calls: Arc::clone(&obs_calls),
                host_event_calls: Arc::clone(&dual_host_calls),
            }))
            .unwrap();
        let hook_id = host
            .register(Box::new(HookOnlyLinePlugin(Arc::clone(&hook_only_calls))))
            .unwrap();

        let cfg = PluginsConfig::default();
        host.activate_plugin(&dual_id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        // Registering an output observer alone must NOT set HookFlags::ON_LINE_OUTPUT.
        assert!(!host.hook_mask().is_active(HookFlags::ON_LINE_OUTPUT));
        assert!(host.wants_line_output());

        let ev = TerminalLineEvent::new_bounded(
            pawsh_core::SessionId::new(),
            None,
            1,
            "hello line",
            None,
            42,
        );
        host.dispatch_line_output(&ev);
        assert_eq!(*obs_calls.lock(), 1);
        assert_eq!(*dual_host_calls.lock(), 0);

        // Activating a hook-only subscriber delivers HostEvent::TerminalLineOutput ONLY to it.
        host.activate_plugin(&hook_id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert!(host.hook_mask().is_active(HookFlags::ON_LINE_OUTPUT));
        host.dispatch_line_output(&ev);
        assert_eq!(*obs_calls.lock(), 2);
        assert_eq!(*dual_host_calls.lock(), 0);
        assert_eq!(*hook_only_calls.lock(), 1);
    }
}
