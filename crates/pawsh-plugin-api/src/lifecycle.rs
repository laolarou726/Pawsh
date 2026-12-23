use crate::commands::CommandSpec;
use crate::events::{
    CliFlagSpec, CommandExecutionContext, CommandInterceptDecision, HostAction, HostEvent,
};
use crate::hooks::HookFlags;
use crate::manifest::{PluginCapabilities, PluginManifest};
use crate::services::{ServiceRegistry, SyncContributor, TerminalOutputObserver};
use crate::transport::{DesktopSessionProvider, QuickConnectProvider, TransportProvider};
use pawsh_core::{I18nRegistry, I18nScopeId, Locale, PluginId, PluginLogger, TranslationBundle};
use std::any::{Any, TypeId};
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

/// Errors produced during plugin registration, capability verification, or lifecycle transitions.
#[derive(Debug, Error)]
pub enum PluginError {
    #[error("plugin '{0}' is already registered")]
    AlreadyRegistered(PluginId),
    #[error("plugin '{0}' not found")]
    NotFound(PluginId),
    #[error("plugin '{plugin_id}' attempted to use undeclared capability '{capability}'")]
    CapabilityDenied {
        plugin_id: PluginId,
        capability: &'static str,
    },
    #[error("plugin '{plugin_id}' failed during {phase}: {message}")]
    LifecycleFailed {
        plugin_id: PluginId,
        phase: &'static str,
        message: String,
    },
    #[error("plugin '{plugin_id}' panicked during {phase}")]
    Panicked {
        plugin_id: PluginId,
        phase: &'static str,
    },
}

pub type PluginResult<T> = Result<T, PluginError>;

/// Context passed once during [`PawshPlugin::init`] for static metadata (CLI flags, SVG assets,
/// and static i18n translation bundles).
pub struct PluginInitContext<'a> {
    pub plugin_id: PluginId,
    capabilities: PluginCapabilities,
    pub(crate) cli_flags: &'a mut Vec<CliFlagSpec>,
    pub(crate) svg_assets: &'a mut Vec<(&'static str, &'static [u8])>,
    pub(crate) translations: &'a mut Vec<TranslationBundle>,
}

impl<'a> PluginInitContext<'a> {
    pub(crate) fn new(
        plugin_id: PluginId,
        capabilities: PluginCapabilities,
        cli_flags: &'a mut Vec<CliFlagSpec>,
        svg_assets: &'a mut Vec<(&'static str, &'static [u8])>,
        translations: &'a mut Vec<TranslationBundle>,
    ) -> Self {
        Self {
            plugin_id,
            capabilities,
            cli_flags,
            svg_assets,
            translations,
        }
    }

    /// Declares a startup CLI flag owned by this plugin (requires `PluginCapabilities::CLI_FLAGS`).
    pub fn register_cli_flag(
        &mut self,
        flag: &'static str,
        takes_value: bool,
        help: &'static str,
    ) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::CLI_FLAGS) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "CLI_FLAGS",
            });
        }
        self.cli_flags.push(CliFlagSpec {
            flag,
            takes_value,
            help,
            owner: self.plugin_id.clone(),
        });
        Ok(())
    }

    /// Registers an embedded static SVG icon asset path (e.g. `"icons/my-plugin.svg"`).
    pub fn register_svg_asset(&mut self, asset_path: &'static str, svg_bytes: &'static [u8]) {
        self.svg_assets.push((asset_path, svg_bytes));
    }

    /// Registers one or more static i18n [`TranslationBundle`]s owned by this plugin.
    ///
    /// Registered bundles are automatically removed when the plugin deactivates and restored
    /// if the plugin is re-activated later.
    pub fn register_translations(&mut self, bundles: &'static [TranslationBundle]) {
        self.translations.extend_from_slice(bundles);
    }

    /// Returns a lightweight structured logger tagged with this plugin's ID.
    pub fn logger(&self) -> PluginLogger {
        PluginLogger::new(self.plugin_id.as_str().to_string())
    }
}

pub(crate) struct DynamicTranslationSpec {
    pub locale: Locale,
    pub namespace: String,
    pub entries: Vec<(String, String)>,
}

/// Context passed during [`PawshPlugin::activate`] for capability-checked extension registration.
///
/// Every registration is automatically tagged with `plugin_id` so deactivation purges 100% of them.
pub struct PluginActivateContext<'a> {
    pub plugin_id: PluginId,
    capabilities: PluginCapabilities,
    config: Option<&'a toml::Value>,
    config_root: &'a Path,
    services: &'a ServiceRegistry,
    i18n: &'a Arc<I18nRegistry>,
    i18n_scope: I18nScopeId,
    pub(crate) transports: Vec<Arc<dyn TransportProvider>>,
    pub(crate) desktop_providers: Vec<Arc<dyn DesktopSessionProvider>>,
    pub(crate) quick_connect: Vec<Arc<dyn QuickConnectProvider>>,
    pub(crate) commands: Vec<CommandSpec>,
    pub(crate) hooks: HookFlags,
    pub(crate) registered_services: Vec<(TypeId, Arc<dyn Any + Send + Sync>)>,
    pub(crate) output_observers: Vec<Arc<dyn TerminalOutputObserver>>,
    pub(crate) sync_contributors: Vec<Arc<dyn SyncContributor>>,
    pub(crate) translations: Vec<TranslationBundle>,
    pub(crate) dynamic_translations: Vec<DynamicTranslationSpec>,
}

impl<'a> PluginActivateContext<'a> {
    pub(crate) fn new(
        plugin_id: PluginId,
        capabilities: PluginCapabilities,
        config: Option<&'a toml::Value>,
        config_root: &'a Path,
        services: &'a ServiceRegistry,
        i18n: &'a Arc<I18nRegistry>,
        i18n_scope: I18nScopeId,
    ) -> Self {
        Self {
            plugin_id,
            capabilities,
            config,
            config_root,
            services,
            i18n,
            i18n_scope,
            transports: Vec::new(),
            desktop_providers: Vec::new(),
            quick_connect: Vec::new(),
            commands: Vec::new(),
            hooks: HookFlags::empty(),
            registered_services: Vec::new(),
            output_observers: Vec::new(),
            sync_contributors: Vec::new(),
            translations: Vec::new(),
            dynamic_translations: Vec::new(),
        }
    }

    /// Returns this plugin's persisted TOML settings value, if present.
    pub fn raw_config(&self) -> Option<&'a toml::Value> {
        self.config
    }

    /// Returns Pawsh's root configuration directory (e.g. `~/Library/Application Support/pawsh`).
    pub fn config_root(&self) -> &'a Path {
        self.config_root
    }

    /// Returns the shared cross-plugin [`ServiceRegistry`] for resolving Core or peer services.
    pub fn services(&self) -> &'a ServiceRegistry {
        self.services
    }

    /// Returns the host's [`I18nRegistry`] backing Core and plugin translations.
    pub fn i18n(&self) -> &'a Arc<I18nRegistry> {
        self.i18n
    }

    /// Returns the [`I18nScopeId`] owned by the activating [`crate::PluginHost`].
    pub const fn i18n_scope(&self) -> I18nScopeId {
        self.i18n_scope
    }

    /// Returns a lightweight structured logger tagged with this plugin's ID.
    pub fn logger(&self) -> PluginLogger {
        PluginLogger::new(self.plugin_id.as_str().to_string())
    }

    /// Publishes a typed `Arc<T>` runtime service (requires `PluginCapabilities::SERVICES`).
    ///
    /// Automatically purged from [`ServiceRegistry`] when this plugin deactivates.
    pub fn register_service<T: Send + Sync + 'static>(
        &mut self,
        service: Arc<T>,
    ) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::SERVICES) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "SERVICES",
            });
        }
        let any_arc: Arc<dyn Any + Send + Sync> = service;
        self.registered_services.push((TypeId::of::<T>(), any_arc));
        Ok(())
    }

    /// Registers static i18n [`TranslationBundle`]s during activation (auto-purged on deactivate).
    pub fn register_translations(&mut self, bundles: &'static [TranslationBundle]) {
        self.translations.extend_from_slice(bundles);
    }

    /// Registers dynamic owned i18n key/value translations during activation (auto-purged when
    /// this plugin deactivates or when its host scope drops).
    pub fn register_dynamic_translations<I>(
        &mut self,
        locale: Locale,
        namespace: impl Into<String>,
        entries: I,
    ) -> PluginResult<()>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let namespace = namespace.into();
        if namespace.chars().any(char::is_whitespace) {
            return Err(PluginError::LifecycleFailed {
                plugin_id: self.plugin_id.clone(),
                phase: "activate",
                message: format!(
                    "translation namespace contains invalid whitespace: '{namespace}'"
                ),
            });
        }
        let mut collected = Vec::new();
        for (k, v) in entries {
            if k.trim().is_empty() {
                return Err(PluginError::LifecycleFailed {
                    plugin_id: self.plugin_id.clone(),
                    phase: "activate",
                    message: "translation key must not be empty".to_string(),
                });
            }
            collected.push((k, v));
        }
        if !collected.is_empty() {
            self.dynamic_translations.push(DynamicTranslationSpec {
                locale,
                namespace,
                entries: collected,
            });
        }
        Ok(())
    }

    /// Registers a [`TransportProvider`] (requires `PluginCapabilities::TRANSPORT`).
    pub fn register_transport(&mut self, provider: Arc<dyn TransportProvider>) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::TRANSPORT) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "TRANSPORT",
            });
        }
        self.transports.push(provider);
        Ok(())
    }

    /// Registers a graphical [`DesktopSessionProvider`] (e.g. `"vnc"`, `"vncs"`, `"rdp"`;
    /// requires `PluginCapabilities::TRANSPORT`). Automatically purged on deactivation.
    pub fn register_desktop_provider(
        &mut self,
        provider: Arc<dyn DesktopSessionProvider>,
    ) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::TRANSPORT) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "TRANSPORT",
            });
        }
        self.desktop_providers.push(provider);
        Ok(())
    }

    /// Registers a [`QuickConnectProvider`] (requires `PluginCapabilities::QUICK_CONNECT`).
    pub fn register_quick_connect(
        &mut self,
        provider: Arc<dyn QuickConnectProvider>,
    ) -> PluginResult<()> {
        if !self
            .capabilities
            .contains(PluginCapabilities::QUICK_CONNECT)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "QUICK_CONNECT",
            });
        }
        self.quick_connect.push(provider);
        Ok(())
    }

    /// Registers a [`CommandSpec`] (requires `COMMANDS`, and `KEYBINDINGS` if bindings are attached).
    pub fn register_command(&mut self, mut spec: CommandSpec) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::COMMANDS) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "COMMANDS",
            });
        }
        if !spec.keybindings.is_empty()
            && !self.capabilities.contains(PluginCapabilities::KEYBINDINGS)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "KEYBINDINGS",
            });
        }
        spec.owner = self.plugin_id.clone();
        self.commands.push(spec);
        Ok(())
    }

    /// Subscribes to selected non-hot-path [`HookFlags`] (requires `PluginCapabilities::SESSION_HOOKS`).
    pub fn subscribe_hooks(&mut self, flags: HookFlags) -> PluginResult<()> {
        if !flags.is_empty()
            && !self
                .capabilities
                .contains(PluginCapabilities::SESSION_HOOKS)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "SESSION_HOOKS",
            });
        }
        self.hooks |= flags;
        Ok(())
    }

    /// Registers a non-blocking bounded [`TerminalOutputObserver`] (for `pawsh.triggers` /
    /// `pawsh.recorder`; requires `PluginCapabilities::SESSION_HOOKS`).
    ///
    /// Dispatches through the lock-free [`crate::TerminalOutputObserverRegistry`] gated by
    /// [`crate::ObserverInterest`] without forcing `HookFlags::ON_LINE_OUTPUT` host-event
    /// double-dispatch, and automatically purges the observer on deactivation.
    pub fn register_output_observer(
        &mut self,
        observer: Arc<dyn TerminalOutputObserver>,
    ) -> PluginResult<()> {
        if !self
            .capabilities
            .contains(PluginCapabilities::SESSION_HOOKS)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "SESSION_HOOKS",
            });
        }
        self.output_observers.push(observer);
        Ok(())
    }

    /// Registers a [`SyncContributor`] so `pawsh.cloud_sync` can include this plugin's data scope
    /// (e.g. snippets, triggers, vault entries) in encrypted sync cycles
    /// (requires `PluginCapabilities::CONFIG_STORAGE`).
    ///
    /// Automatically purged when this plugin deactivates.
    pub fn register_sync_contributor(
        &mut self,
        contributor: Arc<dyn SyncContributor>,
    ) -> PluginResult<()> {
        if !self
            .capabilities
            .contains(PluginCapabilities::CONFIG_STORAGE)
        {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "CONFIG_STORAGE",
            });
        }
        self.sync_contributors.push(contributor);
        Ok(())
    }
}

/// Context passed during [`PawshPlugin::deactivate`].
pub struct PluginDeactivateContext {
    pub plugin_id: PluginId,
}

/// Universal zero-UI lifecycle trait implemented by every built-in and third-party Pawsh plugin.
pub trait PawshPlugin: Send + Sync + 'static {
    /// Returns immutable plugin metadata and declared capabilities.
    fn manifest(&self) -> PluginManifest;

    /// One-time static registration (CLI flags, embedded SVG icons).
    fn init(&mut self, _ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        Ok(())
    }

    /// Called at startup (if enabled) or when toggled ON live at runtime.
    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()>;

    /// Called when toggled OFF live at runtime or prior to shutdown.
    /// The host automatically purges all registrations made by this plugin.
    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        Ok(())
    }

    /// Called when this plugin's namespaced TOML config changes.
    fn on_config_changed(&mut self, _config: &toml::Value) {}

    /// Called for non-hot-path [`HostEvent`]s matching subscribed [`HookFlags`].
    fn on_host_event(&mut self, _event: &HostEvent) -> Vec<HostAction> {
        Vec::new()
    }

    /// Optional synchronous pre-execution command guard evaluated before submitting a command
    /// to a terminal session (e.g. `pawsh.env_isolation` dangerous command guard).
    ///
    /// Invoked ONLY when this plugin is active and subscribed to
    /// [`HookFlags::ON_COMMAND_INTERCEPT`]. Defaults to [`CommandInterceptDecision::Allow`].
    fn before_command_execute(&self, _ctx: &CommandExecutionContext) -> CommandInterceptDecision {
        CommandInterceptDecision::Allow
    }

    /// Final resource teardown on application exit.
    fn shutdown(&mut self) -> PluginResult<()> {
        Ok(())
    }
}
