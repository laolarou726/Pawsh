//! Zero-UI domain plugin (`SshPlugin`), shared state (`SshSharedState`),
//! config persistence schema (`SshPluginConfig`), and `TransportProvider("ssh")`.

use crate::quick_connect::SshQuickConnectProvider;
use crate::{
    CLI_NO_SIDEBAR, CLI_OPEN_SIDEBAR, CMD_NEW_HOST, CMD_RECONNECT, CMD_TOGGLE_SIDEBAR, PLUGIN_ID,
};
use async_trait::async_trait;
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId, SessionTarget, SessionTransport, TransportError};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, KeybindingSpec, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, TransportProvider,
};
use pawsh_ssh::{
    ProfileId, SSH_TRANSPORT_ID, SshConfigLoader, SshProfile, SshProfileSource, SshTransport,
};
use pawsh_ui::SIDEBAR_DEFAULT_WIDTH;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// Returns the complete capability set declared by both [`SshPlugin`] and [`crate::SshUiPlugin`].
pub const fn ssh_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::TITLEBAR_UI)
        .union(PluginCapabilities::SIDEBAR_UI)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::CLI_FLAGS)
        .union(PluginCapabilities::NETWORK_IO)
        .union(PluginCapabilities::FILESYSTEM_READ)
}

/// Persisted TOML settings under `[plugins.settings."pawsh.ssh"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshPluginConfig {
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub hosts: Vec<SshProfile>,
}

impl Default for SshPluginConfig {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            hosts: Vec::new(),
        }
    }
}

impl SshPluginConfig {
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.sidebar_width = cfg.sidebar_width.clamp(210.0, 380.0);
        for host in &mut cfg.hosts {
            host.source = SshProfileSource::UserSaved;
        }
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Thread-safe state shared between [`SshPlugin`] (domain / `QuickConnectProvider`)
/// and [`crate::SshUiPlugin`] (GPUI foreground thread).
#[derive(Debug)]
pub struct SshSharedState {
    pub active: bool,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub saved_profiles: Vec<Arc<SshProfile>>,
    pub imported_profiles: Vec<Arc<SshProfile>>,
    /// Monotonically incremented whenever `saved_profiles` or `imported_profiles` mutates,
    /// enabling O(1) sidebar filter/sort cache invalidation.
    pub profiles_version: u64,
    /// Optional explicit SSH config path override (used by deterministic unit tests).
    pub ssh_config_path_override: Option<PathBuf>,
}

impl Default for SshSharedState {
    fn default() -> Self {
        Self {
            active: false,
            sidebar_open: true,
            sidebar_width: SIDEBAR_DEFAULT_WIDTH,
            saved_profiles: Vec::new(),
            imported_profiles: Vec::new(),
            profiles_version: 0,
            ssh_config_path_override: None,
        }
    }
}

impl SshSharedState {
    pub fn apply_config(&mut self, cfg: SshPluginConfig) {
        self.sidebar_open = cfg.sidebar_open;
        self.sidebar_width = cfg.sidebar_width.clamp(210.0, 380.0);
        self.saved_profiles = cfg
            .hosts
            .into_iter()
            .map(|mut p| {
                p.source = SshProfileSource::UserSaved;
                Arc::new(p)
            })
            .collect();
        self.bump_version();
    }

    pub fn to_config(&self) -> SshPluginConfig {
        SshPluginConfig {
            sidebar_open: self.sidebar_open,
            sidebar_width: self.sidebar_width,
            hosts: self.saved_profiles.iter().map(|p| (**p).clone()).collect(),
        }
    }

    /// Lazily loads `~/.ssh/config` (or `ssh_config_path_override` in tests) into `imported_profiles`.
    pub fn reload_ssh_config(&mut self) {
        let loaded = match &self.ssh_config_path_override {
            Some(path) => SshConfigLoader::load_from_path(path),
            None => SshConfigLoader::load_default(),
        };
        match loaded {
            Ok(profiles) => {
                self.imported_profiles = profiles.into_iter().map(Arc::new).collect();
                self.bump_version();
            }
            Err(err) => {
                tracing::warn!(?err, "failed to load ~/.ssh/config");
            }
        }
    }

    /// Drops cached `~/.ssh/config` entries when deactivated so disabled SSH uses zero memory.
    pub fn clear_ephemeral(&mut self) {
        self.imported_profiles.clear();
        self.imported_profiles.shrink_to_fit();
        self.bump_version();
    }

    pub fn upsert_saved_profile(&mut self, mut profile: SshProfile) {
        profile.source = SshProfileSource::UserSaved;
        let wrapped = Arc::new(profile);
        if let Some(existing) = self
            .saved_profiles
            .iter_mut()
            .find(|p| p.id == wrapped.id)
        {
            *existing = wrapped;
        } else {
            self.saved_profiles.push(wrapped);
        }
        self.bump_version();
    }

    pub fn delete_saved_profile(&mut self, id: &ProfileId) -> bool {
        let before = self.saved_profiles.len();
        self.saved_profiles.retain(|p| &p.id != id);
        if self.saved_profiles.len() != before {
            self.bump_version();
            true
        } else {
            false
        }
    }

    pub fn toggle_favorite(&mut self, id: &ProfileId) -> bool {
        if let Some(slot) = self.saved_profiles.iter_mut().find(|p| &p.id == id) {
            let mut updated = (**slot).clone();
            updated.favorite = !updated.favorite;
            *slot = Arc::new(updated);
            self.bump_version();
            true
        } else {
            false
        }
    }

    #[inline]
    fn bump_version(&mut self) {
        self.profiles_version = self.profiles_version.wrapping_add(1);
    }
}

/// [`TransportProvider`] constructing pure-Rust [`SshTransport`] instances for scheme `"ssh"`.
#[derive(Default)]
pub struct SshTransportProvider;

#[async_trait]
impl TransportProvider for SshTransportProvider {
    fn scheme(&self) -> &'static str {
        SSH_TRANSPORT_ID
    }

    fn create_transport(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Result<Box<dyn SessionTransport>, TransportError> {
        let transport = SshTransport::from_target(session_id, target)?;
        Ok(Box::new(transport))
    }
}

/// Zero-UI domain plugin implementing [`PawshPlugin`] for `"pawsh.ssh"`.
pub struct SshPlugin {
    shared: Arc<RwLock<SshSharedState>>,
}

impl SshPlugin {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<SshSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for SshPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "SSH Client",
            version: env!("CARGO_PKG_VERSION"),
            description: "Pure-Rust SSH transport, ~/.ssh/config importer, saved hosts sidebar, host editor, and host-key/auth prompts",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: ssh_capabilities(),
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_cli_flag(
            CLI_OPEN_SIDEBAR,
            false,
            "Force SSH & Sessions sidebar visible on launch",
        )?;
        ctx.register_cli_flag(
            CLI_NO_SIDEBAR,
            false,
            "Hide SSH & Sessions sidebar on launch",
        )?;
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = SshPluginConfig::from_toml_value(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.reload_ssh_config();
            st.active = true;
        }

        ctx.register_transport(Arc::new(SshTransportProvider))?;
        ctx.register_quick_connect(Arc::new(SshQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_SIDEBAR, PLUGIN_ID, "Toggle SSH Sidebar")
                .with_description("Show or hide the SSH & Sessions sidebar")
                .with_category("SSH")
                .with_icon("icons/sidebar.svg")
                .with_keybinding(KeybindingSpec::new("cmd-b", "ctrl-shift-b"))
                .with_shortcut_hints("⌘B", "^⇧B"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_NEW_HOST, PLUGIN_ID, "Add New SSH Host")
                .with_description("Create a new saved SSH host profile")
                .with_category("SSH")
                .with_icon("icons/plus.svg")
                .with_keybinding(KeybindingSpec::new("cmd-shift-h", "ctrl-shift-h"))
                .with_shortcut_hints("⌘⇧H", "^⇧H"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_RECONNECT, PLUGIN_ID, "Reconnect SSH Session")
                .with_description("Reconnect the active disconnected or failed SSH session")
                .with_category("SSH")
                .with_icon("icons/refresh-cw.svg")
                .with_keybinding(KeybindingSpec::new("cmd-shift-r", "ctrl-shift-r"))
                .with_shortcut_hints("⌘⇧R", "^⇧R"),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED,
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_ephemeral();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = SshPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{CommandId, PluginHost};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-plugin-ssh-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ssh_plugin_activate_deactivate_lifecycle_and_lazy_config_load() {
        let dir = unique_temp_dir("lifecycle");
        let ssh_cfg_path = dir.join("config");
        fs::write(
            &ssh_cfg_path,
            "Host demo-box\n    HostName 10.10.0.5\n    User dev\n    Port 2222\n",
        )
        .unwrap();

        let shared = Arc::new(RwLock::new(SshSharedState {
            ssh_config_path_override: Some(ssh_cfg_path),
            ..Default::default()
        }));

        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(SshPlugin::new(Arc::clone(&shared))))
            .unwrap();

        // Before activation: CLI flags registered, but zero ~/.ssh/config I/O happened!
        assert!(host.cli_flags().iter().any(|f| f.flag == CLI_OPEN_SIDEBAR));
        assert!(host.cli_flags().iter().any(|f| f.flag == CLI_NO_SIDEBAR));
        assert!(shared.read().imported_profiles.is_empty());
        assert!(host.transport_provider("ssh").is_none());

        // Activate plugin via host (triggers lazy ~/.ssh/config load + transport/command/QC registration)
        host.activate_plugin(&id, &Default::default(), &dir)
            .unwrap();
        assert!(host.is_active(&id));
        assert!(host.transport_provider("ssh").is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_some()
        );
        assert!(host.commands().get(&CommandId::from(CMD_NEW_HOST)).is_some());
        assert!(host.commands().get(&CommandId::from(CMD_RECONNECT)).is_some());
        assert!(
            host.hook_mask()
                .is_active(HookFlags::ON_TRANSPORT_INTERACTION)
        );

        // Config persistence roundtrip via on_config_changed
        let mut saved_cfg = SshPluginConfig {
            sidebar_open: false,
            sidebar_width: 280.0,
            hosts: vec![SshProfile::new("prod-web", "10.0.0.1", "ubuntu")],
        };
        saved_cfg.hosts[0].favorite = true;
        let raw_toml = saved_cfg.to_toml_value();
        host.notify_config_changed(&id, &raw_toml);

        {
            let st = shared.read();
            assert!(st.active);
            assert!(!st.sidebar_open);
            assert_eq!(st.sidebar_width, 280.0);
            assert_eq!(st.saved_profiles.len(), 1);
            assert!(st.saved_profiles[0].favorite);
            assert_eq!(st.imported_profiles.len(), 1);
            assert_eq!(st.imported_profiles[0].name, "demo-box");
        }

        // Transport provider builds an SshTransport for an ssh SessionTarget
        let target = shared.read().saved_profiles[0].to_session_target();
        let transport = host
            .transport_provider("ssh")
            .unwrap()
            .create_transport(SessionId::new(), &target)
            .expect("create ssh transport");
        assert_eq!(transport.target().transport_id, "ssh");

        // Deactivate purges all registrations and clears cached ~/.ssh/config profiles
        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.transport_provider("ssh").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_SIDEBAR))
                .is_none()
        );
        assert!(host.hook_mask().is_empty());
        {
            let st = shared.read();
            assert!(!st.active);
            assert!(st.imported_profiles.is_empty());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_plugin_config_roundtrips_toml_and_clamps_width() {
        let raw = r#"
sidebar_open = false
sidebar_width = 999.0

[[hosts]]
id = "prod-1"
name = "Prod API"
host = "10.0.1.50"
username = "deploy"
port = 2222
favorite = true
"#;
        let val: toml::Value = toml::from_str(raw).unwrap();
        let parsed = SshPluginConfig::from_toml_value(Some(&val));
        assert!(!parsed.sidebar_open);
        assert_eq!(parsed.sidebar_width, 380.0);
        assert_eq!(parsed.hosts.len(), 1);
        assert_eq!(parsed.hosts[0].id, ProfileId::from_slug("prod-1"));
        assert_eq!(parsed.hosts[0].port, 2222);
        assert!(parsed.hosts[0].favorite);

        let reencoded = parsed.to_toml_value();
        let roundtripped = SshPluginConfig::from_toml_value(Some(&reencoded));
        assert_eq!(roundtripped, parsed);
    }
}
