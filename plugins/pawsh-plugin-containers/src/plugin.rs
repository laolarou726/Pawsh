//! Zero-UI domain plugin (`ContainersPlugin`) and thread-safe shared state
//! (`ContainersSharedState`) for `pawsh.containers`.

use crate::discovery::{DiscoverySnapshot, discover_all};
use crate::model::ContainersPluginConfig;
use crate::quick_connect::ContainersQuickConnectProvider;
use crate::transport::ContainerTransportProvider;
use crate::{CMD_REFRESH, CMD_TOGGLE_SIDEBAR, PLUGIN_ID, SCHEME_DOCKER, SCHEME_K8S, SCHEME_PODMAN};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult,
};
use pawsh_ui::IconName;
use std::sync::{Arc, OnceLock};

/// Capability bits declared by both [`ContainersPlugin`] and [`crate::ContainersUiPlugin`].
pub const fn containers_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::TITLEBAR_UI)
        .union(PluginCapabilities::SIDEBAR_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::SERVICES)
}

/// Thread-safe state shared between [`ContainersPlugin`] (domain, transport & quick-connect)
/// and [`crate::ContainersUiPlugin`] (GPUI foreground thread).
pub struct ContainersSharedState {
    pub active: bool,
    pub config: ContainersPluginConfig,
    pub snapshot: DiscoverySnapshot,
    pub revision: u64,
    pub runtime_handle: Option<tokio::runtime::Handle>,
    pub fallback_runtime: OnceLock<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for ContainersSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainersSharedState")
            .field("active", &self.active)
            .field("revision", &self.revision)
            .field("docker_containers", &self.snapshot.docker_containers.len())
            .field("podman_containers", &self.snapshot.podman_containers.len())
            .field("kube_pods", &self.snapshot.kube_pods.len())
            .finish_non_exhaustive()
    }
}

impl Default for ContainersSharedState {
    fn default() -> Self {
        Self {
            active: false,
            config: ContainersPluginConfig::default(),
            snapshot: DiscoverySnapshot::default(),
            revision: 0,
            runtime_handle: None,
            fallback_runtime: OnceLock::new(),
        }
    }
}

impl ContainersSharedState {
    pub fn set_runtime_handle(&mut self, handle: tokio::runtime::Handle) {
        self.runtime_handle = Some(handle);
    }

    /// Returns a Tokio handle for non-blocking background CLI discovery.
    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(ref handle) = self.runtime_handle {
            return handle.clone();
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return handle;
        }
        let rt = self.fallback_runtime.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("pawsh-containers-io")
                .enable_all()
                .build()
                .expect("failed to build fallback Tokio runtime for pawsh-plugin-containers")
        });
        rt.handle().clone()
    }

    pub fn apply_config(&mut self, config: ContainersPluginConfig) {
        self.config = config;
        self.bump_revision();
    }

    pub fn clear_ephemeral(&mut self) {
        self.snapshot = DiscoverySnapshot::default();
        self.bump_revision();
    }

    #[inline]
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Spawns a non-blocking discovery task updating `shared` without stalling any caller.
pub fn spawn_background_discovery(
    shared: Arc<RwLock<ContainersSharedState>>,
    on_complete: Option<Box<dyn FnOnce() + Send>>,
) {
    let (handle, config) = {
        let mut st = shared.write();
        if !st.active || st.snapshot.refreshing {
            return;
        }
        st.snapshot.refreshing = true;
        st.bump_revision();
        (st.tokio_handle(), st.config.clone())
    };

    handle.spawn(async move {
        let discovered = discover_all(&config).await;
        {
            let mut st = shared.write();
            if st.active {
                st.snapshot = discovered;
                st.bump_revision();
            } else {
                st.snapshot.refreshing = false;
            }
        }
        if let Some(cb) = on_complete {
            cb();
        }
    });
}

/// Zero-UI domain plugin implementing [`PawshPlugin`] for `"pawsh.containers"`.
pub struct ContainersPlugin {
    shared: Arc<RwLock<ContainersSharedState>>,
    /// Skips spawning background discovery on `activate()` in deterministic unit tests.
    skip_auto_discovery_on_activate: bool,
}

impl ContainersPlugin {
    pub fn new(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self {
            shared,
            skip_auto_discovery_on_activate: false,
        }
    }

    /// Creates a plugin instance with automatic activation-time probing disabled (useful for tests).
    pub fn with_auto_discovery_disabled(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self {
            shared,
            skip_auto_discovery_on_activate: true,
        }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<ContainersSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for ContainersPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Containers & Kubernetes",
            version: env!("CARGO_PKG_VERSION"),
            description: "Docker, Podman, and Kubernetes container browser, interactive exec shell, and streaming logs transport",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: containers_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = ContainersPluginConfig::from_toml(ctx.raw_config());
        let async_handle = ctx
            .services()
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());

        {
            let mut st = self.shared.write();
            if let Some(handle) = async_handle {
                st.set_runtime_handle(handle);
            }
            st.apply_config(cfg);
            st.active = true;
        }

        // Register all three container transport schemes cleanly.
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_DOCKER,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_PODMAN,
            Arc::clone(&self.shared),
        )))?;
        ctx.register_transport(Arc::new(ContainerTransportProvider::new(
            SCHEME_K8S,
            Arc::clone(&self.shared),
        )))?;

        ctx.register_quick_connect(Arc::new(ContainersQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SIDEBAR, PLUGIN_ID, "Toggle Containers Sidebar")
                .with_description("Show or hide the Docker, Podman & Kubernetes containers sidebar")
                .with_category("Containers")
                .with_icon(IconName::Layers.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-d", "ctrl-alt-d"))
                .with_shortcut_hints("⌘⌥D", "Ctrl+Alt+D"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_REFRESH, PLUGIN_ID, "Refresh Containers & Pods")
                .with_description("Re-scan Docker, Podman, and Kubernetes contexts and pods")
                .with_category("Containers")
                .with_icon(IconName::RefreshCw.asset_path()),
        )?;

        ctx.subscribe_hooks(HookFlags::ON_LOCALE_CHANGED)?;

        if !self.skip_auto_discovery_on_activate {
            spawn_background_discovery(Arc::clone(&self.shared), None);
        }

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_ephemeral();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = ContainersPluginConfig::from_toml(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        if matches!(event, HostEvent::LocaleChanged(_)) {
            self.shared.write().bump_revision();
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::Path;

    #[test]
    fn containers_plugin_registers_three_transports_quick_connect_and_commands() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(ContainersPlugin::with_auto_discovery_disabled(
                Arc::clone(&shared),
            )))
            .unwrap();

        assert!(host.transport_provider(SCHEME_DOCKER).is_none());
        assert!(host.transport_provider(SCHEME_PODMAN).is_none());
        assert!(host.transport_provider(SCHEME_K8S).is_none());

        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();

        assert!(host.is_active(&id));
        assert!(host.transport_provider(SCHEME_DOCKER).is_some());
        assert!(host.transport_provider(SCHEME_PODMAN).is_some());
        assert!(host.transport_provider(SCHEME_K8S).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        let toggle_cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
            .expect("toggle_sidebar registered");
        assert_eq!(toggle_cmd.keybindings[0].macos, Some("cmd-alt-d"));
        assert_eq!(toggle_cmd.keybindings[0].other, Some("ctrl-alt-d"));
        assert!(host.commands().get(&CommandId::from(CMD_REFRESH)).is_some());

        // Deactivation purges 100% of transports, commands, and quick-connect providers.
        host.deactivate_plugin(&id).unwrap();
        assert!(host.transport_provider(SCHEME_DOCKER).is_none());
        assert!(host.transport_provider(SCHEME_PODMAN).is_none());
        assert!(host.transport_provider(SCHEME_K8S).is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_none()
        );
    }
}
