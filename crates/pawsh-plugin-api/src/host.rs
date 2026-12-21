use crate::commands::CommandRegistry;
use crate::events::{CliFlagSpec, HostAction, HostEvent};
use crate::hooks::{ActiveHookMask, HookFlags};
use crate::lifecycle::{
    PawshPlugin, PluginActivateContext, PluginDeactivateContext, PluginError, PluginInitContext,
    PluginResult,
};
use crate::manifest::{PluginDescriptor, PluginManifest, PluginState};
use crate::services::ServiceRegistry;
use crate::transport::{QuickConnectProvider, TransportProvider};
use pawsh_config::PluginsConfig;
use pawsh_core::{I18nRegistry, Locale, PluginId, TranslationBundle};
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
    init_translations: Vec<TranslationBundle>,
}

/// Fault-isolated, capability-enforcing host managing all domain plugins and active registries.
///
/// Guarantees **zero runtime overhead** for disabled plugins: deactivating a plugin purges 100%
/// of its transports, quick-connect providers, commands, keybindings, services, translations,
/// and hook bits.
pub struct PluginHost {
    slots: Vec<PluginSlot>,
    index_by_id: HashMap<PluginId, usize>,
    transports: HashMap<String, (PluginId, Arc<dyn TransportProvider>)>,
    quick_connect: Vec<(PluginId, Arc<dyn QuickConnectProvider>)>,
    quick_connect_cache: Vec<Arc<dyn QuickConnectProvider>>,
    commands: CommandRegistry,
    hook_mask: ActiveHookMask,
    cli_flags: Vec<CliFlagSpec>,
    svg_assets: Vec<(&'static str, &'static [u8])>,
    i18n: Arc<I18nRegistry>,
    services: Arc<ServiceRegistry>,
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
        Self {
            slots: Vec::new(),
            index_by_id: HashMap::new(),
            transports: HashMap::new(),
            quick_connect: Vec::new(),
            quick_connect_cache: Vec::new(),
            commands: CommandRegistry::new(),
            hook_mask: ActiveHookMask::new(),
            cli_flags: Vec::new(),
            svg_assets: Vec::new(),
            i18n,
            services: Arc::new(ServiceRegistry::new()),
        }
    }

    /// Registers a plugin and invokes its one-time [`PawshPlugin::init`] hook inside fault isolation.
    pub fn register(&mut self, mut plugin: Box<dyn PawshPlugin>) -> PluginResult<PluginId> {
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
        let init_outcome = catch_unwind(AssertUnwindSafe(|| plugin.init(&mut init_ctx)));

        let (state, fault_reason) = match init_outcome {
            Ok(Ok(())) => {
                if !init_translations.is_empty() {
                    self.i18n.register_bundles(&id, &init_translations);
                }
                (PluginState::Inactive, None)
            }
            Ok(Err(err)) => {
                init_translations.clear();
                tracing::error!(plugin = %id, %err, "plugin init failed");
                (PluginState::Faulted, Some(err.to_string()))
            }
            Err(_) => {
                init_translations.clear();
                tracing::error!(plugin = %id, "plugin panicked during init");
                (
                    PluginState::Faulted,
                    Some("panic during plugin init".to_string()),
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
            init_translations,
        });
        Ok(id)
    }

    /// Activates every enabled plugin in soft-dependency order (`optional_dependencies` first).
    pub fn activate_configured(&mut self, config: &PluginsConfig, config_root: &Path) {
        let order = self.activation_order();
        for id in order {
            let Some(&idx) = self.index_by_id.get(&id) else {
                continue;
            };
            let default_enabled = self.slots[idx].manifest.enabled_by_default;
            if config.is_enabled(id.as_str(), default_enabled)
                && let Err(err) = self.activate_plugin(&id, config, config_root)
            {
                tracing::warn!(plugin = %id, %err, "skipping faulted plugin during startup");
            }
        }
    }

    /// Activates a single registered plugin with capability enforcement and panic isolation.
    pub fn activate_plugin(
        &mut self,
        id: &PluginId,
        config: &PluginsConfig,
        config_root: &Path,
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
        );

        let result = catch_unwind(AssertUnwindSafe(|| {
            self.slots[idx].plugin.activate(&mut act_ctx)
        }));

        match result {
            Ok(Ok(())) => {
                for provider in act_ctx.transports {
                    self.transports
                        .insert(provider.scheme().to_string(), (id.clone(), provider));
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
                if !self.slots[idx].init_translations.is_empty() || !act_ctx.translations.is_empty()
                {
                    self.i18n.unregister_owner(id);
                    if !self.slots[idx].init_translations.is_empty() {
                        self.i18n
                            .register_bundles(id, &self.slots[idx].init_translations);
                    }
                    if !act_ctx.translations.is_empty() {
                        self.i18n.register_bundles(id, &act_ctx.translations);
                    }
                }
                self.slots[idx].hooks = act_ctx.hooks;
                self.slots[idx].state = PluginState::Active;
                self.slots[idx].fault_reason = None;
                self.rebuild_caches();
                Ok(())
            }
            Ok(Err(err)) => {
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
                self.purge_plugin_contributions(id);
                Err(err)
            }
            Err(_) => {
                let err = PluginError::Panicked {
                    plugin_id: id.clone(),
                    phase: "activate",
                };
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
                self.purge_plugin_contributions(id);
                Err(err)
            }
        }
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
            self.slots[idx].plugin.deactivate(&mut deact_ctx)
        }));

        self.slots[idx].hooks = HookFlags::empty();
        self.purge_plugin_contributions(id);

        match result {
            Ok(Ok(())) => {
                self.slots[idx].state = PluginState::Inactive;
                self.slots[idx].fault_reason = None;
                Ok(())
            }
            Ok(Err(err)) => {
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
                Err(err)
            }
            Err(_) => {
                let err = PluginError::Panicked {
                    plugin_id: id.clone(),
                    phase: "deactivate",
                };
                self.slots[idx].state = PluginState::Faulted;
                self.slots[idx].fault_reason = Some(err.to_string());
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
            let _ = catch_unwind(AssertUnwindSafe(|| slot.plugin.shutdown()));
        }
    }

    /// Forwards a config update to a specific plugin if present.
    pub fn notify_config_changed(&mut self, id: &PluginId, value: &toml::Value) {
        if let Some(&idx) = self.index_by_id.get(id) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                self.slots[idx].plugin.on_config_changed(value);
            }));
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
                match catch_unwind(AssertUnwindSafe(|| slot.plugin.on_host_event(event))) {
                    Ok(mut emitted) => actions.append(&mut emitted),
                    Err(_) => {
                        tracing::error!(
                            plugin = %slot.manifest.id,
                            "plugin panicked during on_host_event"
                        );
                    }
                }
            }
        }
        actions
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

    /// Returns the shared cross-plugin [`ServiceRegistry`] managed by this host.
    pub fn services(&self) -> &Arc<ServiceRegistry> {
        &self.services
    }

    fn purge_plugin_contributions(&mut self, id: &PluginId) {
        self.transports.retain(|_, (owner, _)| owner != id);
        self.quick_connect.retain(|(owner, _)| owner != id);
        self.commands.unregister_plugin(id);
        self.services.unregister_owner(id);
        self.i18n.unregister_owner(id);
        self.rebuild_caches();
    }

    fn rebuild_caches(&mut self) {
        let mut combined_hooks = HookFlags::empty();
        for slot in &self.slots {
            if slot.state == PluginState::Active {
                combined_hooks |= slot.hooks;
            }
        }
        self.hook_mask.store(combined_hooks);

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
        HostEvent::SystemAppearanceChanged { .. } | HostEvent::SystemAccentChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_APPEARANCE_CHANGED)
        }
        HostEvent::CwdChanged { .. } => Some(HookFlags::ON_CWD_CHANGED),
        HostEvent::CommandBlockUpdated { .. } => Some(HookFlags::ON_COMMAND_BLOCK),
        HostEvent::ExternalFilesHover { .. } | HostEvent::ExternalFilesDropped { .. } => {
            Some(HookFlags::ON_FILE_DROP)
        }
        HostEvent::SystemWake | HostEvent::NetworkChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_POWER_NET)
        }
        HostEvent::TerminalInputActivity { .. } => Some(HookFlags::ON_INTELLISENSE),
        HostEvent::ConfigSaved { .. } => Some(HookFlags::ON_CONFIG_SAVED),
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

        fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
            ctx.register_translations(SERVICE_BUNDLES);
            assert_eq!(ctx.logger().plugin_id(), self.id);
            Ok(())
        }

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
}
