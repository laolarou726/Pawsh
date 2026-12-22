//! Zero-UI domain plugin (`MuxPlugin`) and thread-safe shared state (`MuxSharedState`)
//! for `"pawsh.mux"`.

use crate::daemon::MuxServer;
use crate::transport::{
    MuxMode, MuxPluginConfig, MuxQuickConnectProvider, PawshMuxTransportProvider,
    TmuxCcTransportProvider,
};
use crate::{CMD_ATTACH_TMUX_CC, CMD_DETACH, CMD_OPEN_PANEL, PLUGIN_ID};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult,
};
use pawsh_ui::IconName;
use std::collections::HashMap;
use std::sync::Arc;

/// Capability bits declared by both [`MuxPlugin`] and [`crate::MuxUiPlugin`].
pub const fn mux_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::KEYBINDINGS)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::SERVICES)
}

/// Live runtime telemetry for an active mux/tmux-cc session surfaced in the status bar and panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuxSessionRuntimeInfo {
    pub session_id: SessionId,
    pub mode: MuxMode,
    pub mux_session_name: String,
    pub window_count: usize,
    pub pane_count: usize,
    pub attached_clients: usize,
    pub paused: bool,
}

/// Shared state synchronized between [`MuxPlugin`], transport instances, and [`crate::MuxUiPlugin`].
#[derive(Default)]
pub struct MuxSharedState {
    pub active: bool,
    pub config: MuxPluginConfig,
    pub active_sessions: HashMap<SessionId, MuxSessionRuntimeInfo>,
    pub embedded_server: Option<Arc<MuxServer>>,
    pub revision: u64,
}

impl MuxSharedState {
    pub fn apply_config(&mut self, config: MuxPluginConfig) {
        self.config = config;
        self.bump_revision();
    }

    pub fn clear_ephemeral(&mut self) {
        self.active_sessions.clear();
        if let Some(srv) = self.embedded_server.take() {
            srv.shutdown();
        }
        self.bump_revision();
    }

    #[inline]
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Zero-UI [`PawshPlugin`] for `"pawsh.mux"`.
pub struct MuxPlugin {
    shared: Arc<RwLock<MuxSharedState>>,
}

impl MuxPlugin {
    pub fn new(shared: Arc<RwLock<MuxSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<MuxSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for MuxPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Terminal Multiplexer (tmux -CC & Pawsh Mux)",
            version: env!("CARGO_PKG_VERSION"),
            description: "iTerm2-style tmux -CC control mode integration and headless persistent pawsh-mux-server client/server engine",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: mux_capabilities(),
            optional_dependencies: &["pawsh.status_bar", "pawsh.split_panes"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = MuxPluginConfig::from_toml(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.active = true;
        }

        ctx.register_transport(Arc::new(TmuxCcTransportProvider::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.register_transport(Arc::new(PawshMuxTransportProvider::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.register_quick_connect(Arc::new(MuxQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        // Unique non-conflicting shortcut (`cmd-alt-x` / `ctrl-alt-x`) for Multiplexer Panel.
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_PANEL, PLUGIN_ID, "Open Multiplexer Control Panel")
                .with_description(
                    "Manage tmux -CC control mode and persistent Pawsh Mux daemon sessions",
                )
                .with_category("Multiplexer")
                .with_icon(IconName::LayoutGrid.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-x", "ctrl-alt-x"))
                .with_shortcut_hints("⌘⌥X", "Ctrl+Alt+X"),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_ATTACH_TMUX_CC,
                PLUGIN_ID,
                "Attach tmux -CC Control Mode",
            )
            .with_description("Attach to or create a native tmux -CC control-mode session")
            .with_category("Multiplexer")
            .with_icon(IconName::SplitHorizontal.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_DETACH, PLUGIN_ID, "Detach Active Multiplexer Session")
                .with_description(
                    "Detach cleanly from the active tmux -CC or Pawsh Mux session without killing processes",
                )
                .with_category("Multiplexer")
                .with_icon(IconName::LogOut.asset_path()),
        )?;

        ctx.subscribe_hooks(HookFlags::ON_SESSION_CLOSED | HookFlags::ON_LOCALE_CHANGED)?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.shared.write();
        st.active = false;
        st.clear_ephemeral();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = MuxPluginConfig::from_toml(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                if self
                    .shared
                    .write()
                    .active_sessions
                    .remove(session_id)
                    .is_some()
                {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::LocaleChanged(_) => {
                self.shared.write().bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SCHEME_MUX, SCHEME_TMUX_CC};
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::Path;

    #[test]
    fn mux_plugin_registers_both_transports_commands_and_purges_on_deactivate() {
        let shared = Arc::new(RwLock::new(MuxSharedState::default()));
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(MuxPlugin::new(Arc::clone(&shared))))
            .unwrap();

        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();
        assert!(host.is_active(&id));
        assert!(host.transport_provider(SCHEME_TMUX_CC).is_some());
        assert!(host.transport_provider(SCHEME_MUX).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_PANEL))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_ATTACH_TMUX_CC))
                .is_some()
        );
        assert!(host.commands().get(&CommandId::from(CMD_DETACH)).is_some());

        host.deactivate_plugin(&id).unwrap();
        assert!(host.transport_provider(SCHEME_TMUX_CC).is_none());
        assert!(host.transport_provider(SCHEME_MUX).is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_PANEL))
                .is_none()
        );
    }
}
