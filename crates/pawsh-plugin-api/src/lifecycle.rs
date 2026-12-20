use crate::commands::CommandSpec;
use crate::events::{CliFlagSpec, HostAction, HostEvent};
use crate::hooks::HookFlags;
use crate::manifest::{PluginCapabilities, PluginManifest};
use crate::transport::{QuickConnectProvider, TransportProvider};
use pawsh_core::PluginId;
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

/// Context passed once during [`PawshPlugin::init`] for static metadata (CLI flags, SVG assets).
pub struct PluginInitContext<'a> {
    pub plugin_id: PluginId,
    capabilities: PluginCapabilities,
    pub(crate) cli_flags: &'a mut Vec<CliFlagSpec>,
    pub(crate) svg_assets: &'a mut Vec<(&'static str, &'static [u8])>,
}

impl<'a> PluginInitContext<'a> {
    pub(crate) fn new(
        plugin_id: PluginId,
        capabilities: PluginCapabilities,
        cli_flags: &'a mut Vec<CliFlagSpec>,
        svg_assets: &'a mut Vec<(&'static str, &'static [u8])>,
    ) -> Self {
        Self {
            plugin_id,
            capabilities,
            cli_flags,
            svg_assets,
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
}

/// Context passed during [`PawshPlugin::activate`] for capability-checked extension registration.
///
/// Every registration is automatically tagged with `plugin_id` so deactivation purges 100% of them.
pub struct PluginActivateContext<'a> {
    pub plugin_id: PluginId,
    capabilities: PluginCapabilities,
    config: Option<&'a toml::Value>,
    config_root: &'a Path,
    pub(crate) transports: Vec<Arc<dyn TransportProvider>>,
    pub(crate) quick_connect: Vec<Arc<dyn QuickConnectProvider>>,
    pub(crate) commands: Vec<CommandSpec>,
    pub(crate) hooks: HookFlags,
}

impl<'a> PluginActivateContext<'a> {
    pub(crate) fn new(
        plugin_id: PluginId,
        capabilities: PluginCapabilities,
        config: Option<&'a toml::Value>,
        config_root: &'a Path,
    ) -> Self {
        Self {
            plugin_id,
            capabilities,
            config,
            config_root,
            transports: Vec::new(),
            quick_connect: Vec::new(),
            commands: Vec::new(),
            hooks: HookFlags::empty(),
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

    /// Registers a [`TransportProvider`] (requires `PluginCapabilities::TRANSPORT`).
    pub fn register_transport(
        &mut self,
        provider: Arc<dyn TransportProvider>,
    ) -> PluginResult<()> {
        if !self.capabilities.contains(PluginCapabilities::TRANSPORT) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.plugin_id.clone(),
                capability: "TRANSPORT",
            });
        }
        self.transports.push(provider);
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

    /// Final resource teardown on application exit.
    fn shutdown(&mut self) -> PluginResult<()> {
        Ok(())
    }
}
